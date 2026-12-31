//! The compressed source whose bytes are fetched through another source
//! rather than pulled from a file, and the window a fetched pallet is decoded
//! out of.

use std::future::Future;
use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use tokio_util::sync::CancellationToken;

use pgdt_core::internal::DecodeCounter;
use pgdt_core::{Error, Result};

use crate::parallelism::{RowWork, WorkerMemory};
use crate::partition::Partitioning;
use crate::source::holdings::{Holdings, Sealed};
use crate::source::pool::PooledBuffer;
use crate::source::{BuiltOver, ByteRangeSource, Extent, OwnedSource, ParcelHold, Recommendation};

use super::charge::{StreamCharge, StreamCost};
use super::parcels::{Claim, DecodedParcel, HeldParcel, InHand, ParcelCache, ParcelKey};
use super::{Codec, CompressionIndex, LivePallet, Parcels, codec_over, piece_of, short_read};
use crate::source::positioned::Positioned;

/// A `ByteRangeSource` decoding a compressed dump the bytes of which have to
/// be **fetched** rather than pulled, whatever its codec
/// (`docs/design/decisions.md`, "D14" and "D18").
///
/// **The difference from [`CompressedFileSource`](crate::CompressedFileSource)
/// starts at the transport**, and what follows from it — the worker count,
/// the wait policy, the decoder's charge, the state a failed read leaves — is
/// stated where each lives. There a decode reads a file as it goes; here
/// nothing can `await` inside a decode, so this source fetches a parcel's
/// compressed extent first — the codec states it before the fetch — wraps it
/// in a `Window` and decodes out of that, a decoder standing between a
/// pallet's parcels handed the next parcel's window as it goes on. The
/// plaintext side is the local source's: the same `ParcelCache`, the same zero-copy slice (`docs/design/decisions.md`, "D322",
/// "D323").
///
/// **Two arms, and the budget picks between them.**
///
/// - Where the stated budget holds what one reader of whole parcels costs, a read
///   is served as the local source's is: decode the parcel into a pooled slot, retain it, slice
///   the answer out of it.
/// - Where it does not, the pallet is read **in pieces** through a live handle
///   — skipped forward to the first wanted byte, filling the caller's buffer
///   and comparing each parcel's check as the decode leaves it — so what is
///   held is one parcel's compressed window and the decoder, never the
///   plaintext. This source keeps the window and the handle together across
///   reads so that a pallet a scan sits inside is decoded once (D15,
///   `HeldPallet`).
///
/// **Leaving a pallet checks the parcel its decode is in**, the pallet's own
/// checks with its last, and a run's end leaves the pallet its last read
/// stopped inside ([`ByteRangeSource::complete_reads`]). Reading a few
/// kilobytes out of a large parcel therefore pays a decode of the rest of it.
pub struct FetchedCompressedSource {
    /// The compressed bytes' transport: every fetch this source makes goes
    /// through it, so a cancellation, an identity precondition or a network
    /// failure arrives here in the words that source already uses.
    source: Arc<dyn ByteRangeSource>,
    /// The file's pallets and parcels and how to decode one. It holds no
    /// source, which is what lets this type exist (D14).
    pub(super) codec: Arc<dyn Codec>,
    /// The pallet the piecewise arm is reading — its live handle and the
    /// window of the parcel it is in — or `None` where that arm has not run, its last read
    /// failed inside the file but on the check of the pallet it displaced, a parcel-arm read has run since, `complete_reads` has left it,
    /// or a piecewise read has it ([`HeldPallet`]). Behind a `Mutex` because
    /// the handle goes forward only and one position cannot serve two readers,
    /// which is why that arm advises a single partition
    /// ([`partition_advice`](super::charge::partition_advice)).
    held: Mutex<Option<HeldPallet>>,
    /// How many pallet decodes the piecewise arm has begun. Absent without
    /// `introspect`, which is the build that asserts a pallet a scan sits
    /// inside is decoded once (`pgdt_core::internal::DecodeCounter`).
    decodes: DecodeCounter,
    /// What a reader of this file is charged and which arm its reads take,
    /// which [`CompressedFileSource`](crate::CompressedFileSource) holds the
    /// same value of: only the decoder charge inside it is this source's own
    /// ([`StreamCharge`]), and the decode budget it is priced against is its
    /// owner's.
    ///
    /// **This source never takes a wait** (`BufferPool::obtain_now`), and the
    /// reason is where its chunk buffer is obtained rather than what the loop promises. A source with a
    /// synchronous read takes its buffer off the runtime's tasks — on a
    /// reader's own thread, a kept thread or a blocking-pool thread — so a
    /// `WaitPolicy::MayWait` holder blocks that thread while a sibling
    /// releases. Here the fetch has to `await`, so the buffer is obtained on
    /// the runtime's own task — and `BufferPool::obtain` waits on a `Condvar`,
    /// which on a `current_thread` runtime — `pgdt parse`, `info` and
    /// `query`'s own, the library imposing no flavour
    /// (`docs/design/decisions.md`, "D12") — would block the very thread the
    /// releasing sibling needs. A wait that should not have been permitted is
    /// a hang with nothing to measure (`WaitPolicy::NeverWait`), so it is
    /// refused here rather than granted and hoped for. The cost is the
    /// direction that constant is already safe in: the pool allocates past
    /// its budget rather than blocking, which is memory instead of a
    /// deadlock. Making the wait available again means obtaining the buffer
    /// inside the decode's closure, a rearrangement no reading has yet asked
    /// for.
    pub(super) charge: StreamCharge,
    /// The owner it is built over, which holds the budget it draws from
    /// (`docs/design/decisions.md`, "D327", "D332").
    holdings: Holdings,
}

impl FetchedCompressedSource {
    /// Read `source` as compressed from an index a previous build of the
    /// *same* object produced, **without building it again**
    /// (`docs/design/decisions.md`, "D18").
    ///
    /// `stored_size` is the compressed object's own length, which the caller
    /// has from its [`Origin`](crate::Origin) probe; the codec checks the
    /// index against it, and a seek table for internal consistency, reading
    /// **no bytes**.
    /// An index that does not describe this object is the error
    /// [`open`](crate::open) turns into
    /// [`Recognized::Mismatch`](crate::Recognized::Mismatch) rather than a
    /// rebuild.
    ///
    /// It is built over the owner `source` was, one dump having one.
    pub fn with_index(
        source: &OwnedSource,
        stored_size: u64,
        index: CompressionIndex,
    ) -> Result<Self> {
        Self::handed_over(source, stored_size, index, |_| ())
    }

    /// [`Self::with_index`], `built` told of the codec made of the index before the
    /// dump holds it: what a first pass filed is that codec's by the time a source
    /// reads by it.
    pub(super) fn handed_over(
        source: &OwnedSource,
        stored_size: u64,
        index: CompressionIndex,
        built: impl FnOnce(&Arc<dyn Codec>),
    ) -> Result<Self> {
        let codec = codec_over(index, stored_size)?;
        built(&codec);
        Ok(Self::assembled(Arc::clone(source.source()), codec, source.holdings()))
    }

    /// The one place a constructor's pieces are put together: a reader is
    /// charged the codec's largest parcel, the slot it decodes into, with this
    /// source's own decoder charge ([`StreamCharge`]);
    /// and its index filed as the dump's own file's (`docs/design/decisions.md`,
    /// "D330").
    fn assembled(
        source: Arc<dyn ByteRangeSource>,
        codec: Arc<dyn Codec>,
        holdings: &Holdings,
    ) -> Self {
        // What one decode here retains besides the plaintext: the decoder over
        // a source that **lends** — a [`Window`] is read through `slice_at`,
        // so no compressed input chunk is built — plus the widest window a
        // parcel of this file makes us fetch, which a share leaving
        // checkpoints out does not widen (`docs/design/decisions.md`, "D323").
        //
        // **The window is charged rather than booked as unpooled.** Its length
        // is known before the fetch, and a term that can be priced and is not
        // is the falsification of [`MEMORY_UNPOOLED_BOUND`] rather than an
        // instance of it (`docs/design/decisions.md`, "D15").
        let parcels = codec.parcels();
        let decoder = codec.lending_footprint();
        let decode_bytes = decoder.saturating_add(parcels.widest_compressed());
        let charge = StreamCharge::over(
            holdings.decoding(),
            StreamCost::of(parcels.slot(), decode_bytes, decoder),
        );
        let (held, decodes) = (Mutex::new(None), DecodeCounter::default());
        holdings.dump().file_index(None, Arc::clone(&codec));
        Self { source, codec, held, decodes, charge, holdings: holdings.clone() }
    }

    /// The compressed bytes `extent`, fetched and wrapped in the window a
    /// decode reads through: a pallet's whole extent, or a parcel's from where
    /// its decode stands.
    ///
    /// The window refuses every byte outside that range, so a mis-sized fetch
    /// is an error rather than a byte served silently from somewhere else.
    async fn window(&self, extent: Range<u64>) -> Result<Window> {
        let len =
            usize::try_from(extent.end.saturating_sub(extent.start)).map_err(|_| short_read())?;
        let bytes = match len {
            0 => Bytes::new(),
            _ => self.source.read_range(extent.start, len).await?,
        };
        Ok(Window::new(extent.start, self.codec.compressed_size(), bytes))
    }

    /// Parcel `index`, from the reader's own `hold` where it keeps one, and
    /// otherwise claimed, once whatever it held is let go.
    async fn parcel(
        &self,
        index: usize,
        cache: &Arc<ParcelCache>,
        hold: Option<&ParcelHold>,
    ) -> Result<Arc<DecodedParcel>> {
        let Some(hold) = hold else { return self.claimed(index, cache).await };
        let key = ParcelKey { stream: (&self.codec).into(), parcel: index };
        if let Some(parcel) = HeldParcel::in_hold(hold, &key) {
            return Ok(parcel);
        }
        let parcel = self.claimed(index, cache).await?;
        hold.keep(HeldParcel { key, parcel: Arc::clone(&parcel) });
        Ok(parcel)
    }

    /// Parcel `index`, from the retention list, from another reader's fetch
    /// and decode of it, or fetched and decoded into a slot of the parcel pool
    /// ([`ParcelCache::claim`]): a pallet of one parcel decoded whole out of
    /// its window, and a parcel of a pallet of several by a standing decoder
    /// ([`FetchedCompressedSource::by_standing`]).
    ///
    /// **A future dropped while it holds the claim gives the parcel up**: the
    /// claim's `Drop` brings its flight down empty, so a reader waiting on it
    /// claims again, and a decode already handed to `spawn_blocking` runs on
    /// to a result nobody retains.
    ///
    /// Deficiency register: `deficiency: KD254` — that decode keeps its
    /// [`InHand`] until it ends, so a reader cancelled and reading again
    /// meanwhile holds two decodes where it is charged one, and the second
    /// one taken drops a decoder another reader left standing
    /// (`Standing`'s trim to the readers less those in hand). No test cancels a
    /// read mid-decode. **(c) unowned**; promoted by a front end that cancels and
    /// re-issues reads of a fetched file, or a reading over its bill.
    async fn claimed(&self, index: usize, cache: &Arc<ParcelCache>) -> Result<Arc<DecodedParcel>> {
        let decoding = loop {
            match cache.claim(&self.codec, index) {
                Claim::Hit(parcel) => return Ok(parcel),
                Claim::Wait(flight) => {
                    if let Some(parcel) = flight.landed().await {
                        return Ok(parcel);
                    }
                }
                Claim::Decode(decoding) => break decoding,
            }
        };
        let parcels = self.codec.parcels();
        let plaintext = parcels.plaintext(index).ok_or_else(short_read)?;
        let len = usize::try_from(plaintext.end - plaintext.start).map_err(|_| short_read())?;
        let (pallet, nth) = parcels.place(index);
        // Before the fetch, the window it decodes out of being part of the
        // decode a reader is charged.
        let hand = self.charge.budget.standing.take(&self.codec, pallet, nth);
        // A slot is the file's largest parcel, so `len` is never above it.
        let widest = parcels.slot().ok_or_else(short_read)?;
        let slot = match parcels.in_pallet(pallet) {
            1 => {
                let window = self.window(self.codec.compressed(pallet).ok_or_else(short_read)?);
                let window = window.await?;
                let slot = cache.slot(widest);
                let codec = Arc::clone(&self.codec);
                tokio::task::spawn_blocking(move || -> Result<PooledBuffer> {
                    let mut slot = slot;
                    #[cfg(feature = "introspect")]
                    slot.begins();
                    codec.decode(pallet, &window, &mut slot.as_mut()[..len])?;
                    // The decode is over: its window freed, then out of hand.
                    drop((window, hand));
                    #[cfg(feature = "introspect")]
                    slot.wrote(len, pgdt_core::internal::Wrote::Decode);
                    Ok(slot)
                })
                .await
                .map_err(Error::join)??
            }
            _ => self.by_standing(hand, (nth, index - nth), cache.slot(widest), len).await?,
        };
        Ok(decoding.land(DecodedParcel { slot, len }))
    }

    /// Parcel `nth` of the pallet `hand` was taken for, whose first is the
    /// file's parcel `first`, decoded into `slot`, `len` long, checked before
    /// this returns: by the decoder in `hand`, or by one begun at the pallet's
    /// start, each parcel before it passed out of a window of its own; the
    /// decoder then stands at the next (`Standing`).
    ///
    /// **One parcel's window at a time**, fetched from where the decode stands
    /// to the parcel's end and dropped before the next is fetched, which is
    /// the window [`StreamCharge`] charges whatever the pallet's width
    /// (`docs/design/decisions.md`, "D323"). A decode that fails drops its
    /// decoder, and its slot, which `Drop` releases to the pool.
    async fn by_standing(
        &self,
        mut hand: InHand,
        (nth, first): (usize, usize),
        slot: PooledBuffer,
        len: usize,
    ) -> Result<PooledBuffer> {
        let parcels = self.codec.parcels();
        let mut slot = Some(slot);
        loop {
            let at = hand.read().map_or(0, |read| read.parcel());
            if at > nth {
                return Err(short_read());
            }
            let extent = parcels.compressed(first + at).ok_or_else(short_read)?;
            let from = match hand.read() {
                Some(read) => read.compressed_position().ok_or_else(short_read)?,
                None => extent.start,
            };
            let window = self.window(from.min(extent.end)..extent.end).await?;
            let filling = if at == nth { slot.take() } else { None };
            let (decoding, filled) = tokio::task::spawn_blocking(move || {
                let read = hand.decoder(&window)?;
                let Some(mut slot) = filling else {
                    read.skip_parcel(&window)?;
                    return Ok((hand, None));
                };
                #[cfg(feature = "introspect")]
                slot.begins();
                read.read_parcel(&window, nth, &mut slot.as_mut()[..len])?;
                #[cfg(feature = "introspect")]
                slot.wrote(len, pgdt_core::internal::Wrote::Decode);
                Ok::<_, Error>((hand, Some(slot)))
            })
            .await
            .map_err(Error::join)??;
            if let Some(slot) = filled {
                decoding.stand();
                return Ok(slot);
            }
            hand = decoding;
        }
    }

    /// A read served by decoding the parcels it lands in — the local source's
    /// loop over fetched windows, its own only because the fetch awaits; the
    /// slice and the piece copy are [`DecodedParcel`]'s.
    async fn read_by_parcels(
        &self,
        offset: u64,
        len: usize,
        cache: &Arc<ParcelCache>,
        hold: Option<&ParcelHold>,
    ) -> Result<Bytes> {
        let end = offset.checked_add(len as u64).ok_or_else(short_read)?;
        let parcels = self.codec.parcels();
        let covering = parcels.within(offset..end);
        if covering.is_empty() {
            return Err(short_read());
        }
        let base =
            |index| parcels.plaintext(index).map(|parcel| parcel.start).ok_or_else(short_read);
        if covering.len() == 1 {
            let index = covering.start;
            let parcel = self.parcel(index, cache, hold).await?;
            // `within` answers the parcel *covering* the start.
            return parcel.slice(base(index)?, offset, len);
        }
        let mut out = self.charge.budget.pool.obtain_now(len);
        let mut covered = 0usize;
        for index in covering {
            let parcel = self.parcel(index, cache, hold).await?;
            covered += parcel.copy_piece(base(index)?, offset, end, out.as_mut());
        }
        if covered != len {
            return Err(short_read());
        }
        #[cfg(feature = "introspect")]
        out.wrote(len, pgdt_core::internal::Wrote::Copy);
        Ok(Bytes::from_owner(out).slice(..len))
    }

    /// A read served **without holding a whole decoded pallet**: each covering
    /// parcel's piece is read into the caller's buffer by a decode skipped
    /// forward to the first wanted byte, and the pallet each but the last
    /// touched is left.
    ///
    /// It is the local source's mechanism over fetched windows instead of a
    /// file, the asymmetry D15 names between the providers. What it holds is
    /// one parcel's compressed window, the decoder and one chunk buffer —
    /// never the pallet's plaintext, which is the point.
    ///
    /// **The window and the handle are kept between reads together**
    /// ([`HeldPallet`]), as the local twin keeps its handle ([`LivePallet`]): a
    /// forward scan inside one pallet fetches *and* decodes that pallet once
    /// rather than once per read (`docs/design/decisions.md`, "D15"), a
    /// parcel's window at a time ("D323").
    pub(super) async fn read_in_pieces(&self, offset: u64, len: usize) -> Result<Bytes> {
        let end = offset.checked_add(len as u64).ok_or_else(short_read)?;
        let parcels = self.codec.parcels();
        let covering = parcels.within(offset..end);
        if covering.is_empty() {
            return Err(short_read());
        }
        let mut out = self.charge.budget.pool.obtain_now(len);
        // Taken for this read's duration, so a concurrent read finds an empty
        // slot and begins a pallet of its own rather than sharing this
        // position — which is what pins the arm to one partition
        // ([`partition_advice`](super::charge::partition_advice), `KD35`).
        let mut held = self.take_held();
        let mut covered = 0usize;
        for index in covering {
            let parcel = parcels.plaintext(index).ok_or_else(short_read)?;
            let Some((at, from, n)) = piece_of(parcel, offset, end) else {
                continue;
            };
            let seated = self.seat(&mut held, index, from).await?;
            let (returned, seated, filled) = tokio::task::spawn_blocking(
                move || -> Result<(PooledBuffer, HeldPallet, usize)> {
                    let (mut out, mut seated) = (out, seated);
                    // Each parcel's piece heard as its own write, so the chunk
                    // names the last of them.
                    #[cfg(feature = "introspect")]
                    out.begins();
                    let filled = seated.fill(from, &mut out.as_mut()[at..at + n])?;
                    #[cfg(feature = "introspect")]
                    out.wrote(at + filled, pgdt_core::internal::Wrote::Decode);
                    Ok((out, seated, filled))
                },
            )
            .await
            .map_err(Error::join)??;
            out = returned;
            held = Some(seated);
            covered += filled;
        }
        if covered != len {
            return Err(short_read());
        }
        // Past every way out of this read's own, so a read failing here retains
        // nothing — `held` is dropped on the way out instead, rather than leaving state a later
        // read would have to reason about. The local arm clears its live handle
        // on a decode error and leaves it seated on a short read, that handle
        // being a position a later read may continue from where a window is not.
        //
        // A concurrent read that began a pallet of its own may have put it back
        // since, and whichever is displaced here is left rather than dropped:
        // its bytes are already out, and leaving it is the only place their
        // check is left to be compared. Where that check fails, this read
        // fails with its own pallet kept.
        let displaced =
            std::mem::replace(&mut *self.held.lock().unwrap_or_else(|e| e.into_inner()), held);
        self.leave(displaced).await?;
        Ok(Bytes::from_owner(out).slice(..len))
    }

    /// A decode in parcel `index`, at or before plaintext offset `from`, with
    /// that parcel's window beside it: `held` where it can reach `from`, or a
    /// decode begun at the start of `index`'s pallet, `held` left first; each
    /// parcel between passed out of a window of its own, checked and dropped.
    ///
    /// **One parcel's window at a time**, fetched from where the decode stands
    /// to the parcel's end, the one before it dropped before it is fetched,
    /// which is the window [`StreamCharge`] charges whatever the pallet's width
    /// (`docs/design/decisions.md`, "D323").
    async fn seat(
        &self,
        held: &mut Option<HeldPallet>,
        index: usize,
        from: u64,
    ) -> Result<HeldPallet> {
        let parcels = self.codec.parcels();
        let (pallet, nth) = parcels.place(index);
        let first = index - nth;
        let mut seated = match held.take_if(|kept| kept.seats(pallet, from)) {
            Some(kept) => kept,
            None => {
                // Leaving the outgoing pallet goes **before** the next window
                // is fetched: holding both across a boundary would be one
                // window more than this arm holds (D15). The check is a
                // decode, so it goes off the runtime like every other one.
                self.leave(held.take()).await?;
                let window = self.parcel_window(first, None).await?;
                self.decodes.begun();
                let codec = Arc::clone(&self.codec);
                // A handle is begun off the runtime's own task: it builds the
                // decoder's state, which is the thread every other decode
                // call already runs on.
                tokio::task::spawn_blocking(move || -> Result<HeldPallet> {
                    let live = LivePallet::begin(&*codec, pallet, &window)?;
                    Ok(HeldPallet { window, parcel: first, first, live })
                })
                .await
                .map_err(Error::join)??
            }
        };
        loop {
            let at = seated.in_parcel();
            if at > index {
                return Err(short_read());
            }
            if seated.parcel != at {
                let standing = seated.live.compressed_position();
                // The window left is dropped before the next is fetched, so
                // one is held at a time.
                seated.window = Window::new(0, self.codec.compressed_size(), Bytes::new());
                seated.window = self.parcel_window(at, standing).await?;
                seated.parcel = at;
            }
            if at == index {
                return Ok(seated);
            }
            seated = tokio::task::spawn_blocking(move || -> Result<HeldPallet> {
                seated.live.skip_parcel(&seated.window)?;
                Ok(seated)
            })
            .await
            .map_err(Error::join)??;
        }
    }

    /// Parcel `index`'s window, fetched from `standing`, where a decode in it
    /// stands, or from its extent's start, to its extent's end.
    async fn parcel_window(&self, index: usize, standing: Option<u64>) -> Result<Window> {
        let extent = self.codec.parcels().compressed(index).ok_or_else(short_read)?;
        let from = standing.unwrap_or(extent.start).min(extent.end);
        self.window(from..extent.end).await
    }

    /// A read by the arm the budget picks, its reader's parcel held in `hold`
    /// where it keeps one.
    async fn read(&self, offset: u64, len: usize, hold: Option<&ParcelHold>) -> Result<Bytes> {
        // A zero-length read covers no parcels, so it is answered here
        // rather than left to look like a read past the end.
        if len == 0 {
            return Ok(Bytes::new());
        }
        match self.charge.parcel_path().cloned() {
            Some(cache) => {
                // This arm holds a parcel's plaintext beside the window it
                // decodes from, so a pallet the piecewise arm left behind
                // would be one window more than `decode_bytes` counts —
                // and another run's larger budget is what reaches here with
                // one retained (`docs/design/decisions.md`, "D15"). It is
                // left on the way out, its bytes having gone out before
                // their check; the local arm leaves its live
                // handle seated in the same case ([`LivePallet`]), holding
                // no window beside it, for the run's end to complete.
                self.leave(self.take_held()).await?;
                self.read_by_parcels(offset, len, &cache, hold).await
            }
            None => {
                // The budget now affords no parcel, so neither does its reader's.
                if let Some(hold) = hold {
                    hold.let_go();
                }
                self.read_in_pieces(offset, len).await
            }
        }
    }

    /// The retained pallet, taken out of its slot.
    fn take_held(&self) -> Option<HeldPallet> {
        self.held.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Leave `held`, if there is a pallet, checking what was read of it — a
    /// decode, so off the runtime like every other one ([`HeldPallet::leave`]).
    async fn leave(&self, held: Option<HeldPallet>) -> Result<()> {
        let Some(leaving) = held else {
            return Ok(());
        };
        let codec = Arc::clone(&self.codec);
        tokio::task::spawn_blocking(move || leaving.leave(codec.parcels()))
            .await
            .map_err(Error::join)?
    }

    /// How many pallet decodes this source's piecewise arm has begun.
    ///
    /// **An instrument, never a figure** (`CLAUDE.md`): a build carrying
    /// `introspect` is never timed, and what this exists for is a test that
    /// asserts a pallet a forward scan sits inside is decoded once rather than
    /// once per read (`docs/design/decisions.md`, "D15").
    #[cfg(feature = "introspect")]
    pub fn pallet_decodes_begun(&self) -> u64 {
        self.decodes.count()
    }
}

/// Compressed bytes already fetched, addressed in the file's own coordinates:
/// the [`Positioned`] read a fetched pallet, or parcel, is decoded out of.
///
/// **Its coordinates are the file's**: it is told the whole compressed file's
/// size and reports that, so nothing renumbers. **It refuses what it does not
/// hold**: a read whose bytes are not in the window is an error naming both
/// ranges, never a short return — which would mean end of file to the codec
/// and report a fetch arithmetic mistake as a damaged file. A decode is fed no
/// further than its end ([`Positioned::held_end`]), so a parcel's window runs
/// to exactly where its parcel's decode stops (`Parcels::compressed`).
pub(super) struct Window {
    base: u64,
    file_size: u64,
    bytes: Bytes,
}

impl Window {
    /// A window holding `bytes`, the compressed file's bytes from `base`, in
    /// a file of `file_size` bytes.
    fn new(base: u64, file_size: u64, bytes: Bytes) -> Self {
        Self { base, file_size, bytes }
    }

    /// The file-absolute range this window holds, its end saturating so a
    /// read it cannot answer still reaches the refusal.
    fn range(&self) -> Range<u64> {
        self.base..self.base.saturating_add(self.bytes.len() as u64)
    }
}

impl Positioned for Window {
    /// Where the fetched bytes end: a parcel's window holds its parcel and no
    /// more, which is where a decode reading out of it stops.
    fn held_end(&self) -> Option<u64> {
        Some(self.range().end)
    }

    /// The bytes at `offset` where the window holds every one the file would
    /// give: clipped to the file's end, a range the file has nothing of is
    /// `Ok(0)` as a real source's is, and one the window does not hold is
    /// refused.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let asked_end = offset.saturating_add(buf.len() as u64);
        let end = asked_end.min(self.file_size);
        let n = end.saturating_sub(offset);
        if n == 0 {
            return Ok(0);
        }
        let held = self.range();
        if offset < held.start || end > held.end {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "a read of {offset}..{asked_end} falls outside the fetched window, which \
                     holds {}..{} of a {}-byte file",
                    held.start, held.end, self.file_size
                ),
            ));
        }
        let lo = (offset - held.start) as usize;
        let n = n as usize;
        buf[..n].copy_from_slice(&self.bytes[lo..lo + n]);
        Ok(n)
    }

    fn size(&self) -> std::io::Result<Option<u64>> {
        Ok(Some(self.file_size))
    }

    /// The bytes themselves, wherever the window holds the whole range and
    /// the file has every one of them; declined otherwise, which costs a copy
    /// where a short answer would mean end of file.
    fn slice_at(&self, offset: u64, len: usize) -> Option<&[u8]> {
        let end = offset.checked_add(len as u64)?;
        let held = self.range();
        if end > self.file_size || offset < held.start || end > held.end {
            return None;
        }
        let lo = (offset - held.start) as usize;
        Some(&self.bytes[lo..lo + len])
    }
}

/// The pallet the fetched piecewise arm is reading: the live handle decoding
/// it, and the compressed window of the parcel it was fetched for.
///
/// **It is [`LivePallet`] with its source carried beside it.** The local arm's
/// source is the file, held by the source itself and handed to each call;
/// here the source is one parcel's fetched extent, so the window travels with
/// the handle and the pair is what a read keeps
/// (`docs/design/decisions.md`, "D15").
///
/// **One parcel's window at a time**, from where the decode stood to the
/// parcel's end, replaced as the decode goes on into the next parcel, so what
/// this arm holds is the parcel's extent its source's [`StreamCharge`]
/// charges, whatever the pallet's width (`docs/design/decisions.md`, "D323").
struct HeldPallet {
    /// The compressed bytes of parcel `parcel`, as fetched.
    window: Window,
    /// Which of the file's parcels `window` holds.
    parcel: usize,
    /// The file's number of the pallet's first parcel.
    first: usize,
    /// The handle decoding out of it.
    live: LivePallet,
}

impl HeldPallet {
    /// Which of the file's parcels the decode is in.
    fn in_parcel(&self) -> usize {
        self.first + self.live.parcel()
    }

    /// Whether this handle can serve `from` out of pallet `pallet`.
    fn seats(&self, pallet: usize, from: u64) -> bool {
        self.live.seats(pallet, from)
    }

    /// Skip to `from` and fill `out` out of the window, which holds the parcel
    /// `out` lies in.
    fn fill(&mut self, from: u64, out: &mut [u8]) -> Result<usize> {
        self.live.fill(&self.window, from, out)
    }

    /// Leave the pallet out of the window, checking what was read of it — the
    /// call that verifies bytes this reader never held whole, and the reason
    /// it is not a knob — by the local arm's rule ([`LivePallet::leave`]).
    ///
    /// **A parcel the window was not fetched for owes nothing**, nothing of
    /// it read, and is never fetched to be checked
    /// (`docs/design/decisions.md`, "D323").
    fn leave(self, parcels: &Parcels) -> Result<()> {
        let HeldPallet { window, parcel, first, live } = self;
        if first + live.parcel() != parcel {
            return Ok(());
        }
        live.leave(parcels, &window)
    }
}

impl std::fmt::Debug for FetchedCompressedSource {
    /// The transport behind it is `dyn`, so what is printable is this file's
    /// shape and what it may hold.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FetchedCompressedSource")
            .field("codec", &self.codec.name())
            .field("pallets", &self.codec.pallet_count())
            .field("decode_bytes", &self.charge.cost.decode_bytes)
            .finish_non_exhaustive()
    }
}

impl Sealed for FetchedCompressedSource {}

/// The budget it draws from is held by the owner it was built over.
impl BuiltOver for FetchedCompressedSource {
    fn owner(&self) -> &Holdings {
        &self.holdings
    }
}

impl ByteRangeSource for FetchedCompressedSource {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(self.read(offset, len, None))
    }

    /// Within the plaintext the index states, where it is not `strict`.
    fn read_holding<'a>(
        &'a self,
        offset: u64,
        len: usize,
        strict: bool,
        hold: &'a ParcelHold,
    ) -> Option<Pin<Box<dyn Future<Output = Result<Bytes>> + Send + 'a>>> {
        let left = self.codec.plaintext_size().saturating_sub(offset);
        let len = if strict { len } else { (len as u64).min(left) as usize };
        Some(Box::pin(self.read(offset, len, Some(hold))))
    }

    /// The plaintext length, from the index — no decode, no fetch, and
    /// exact, the index being complete.
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move { Ok(Extent::Exact(self.codec.plaintext_size())) })
    }

    /// Announced to the transport rather than kept here: what a cancellation
    /// interrupts is the fetch, and a decode between two fetches is bounded by
    /// one parcel.
    fn hint_cancellation(&self, cancel: CancellationToken) {
        self.source.hint_cancellation(cancel);
    }

    /// `partition_advice`, as the local
    /// source's is: the cut points are a property of the file rather than of
    /// the transport, and reading them off the arm a run would take is what
    /// keeps `pgdt_query`'s `compressed_parcel_path_declined` honest here.
    fn partitions(&self, range: Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        self.charge.partitions(&self.codec, range, chunk, budget)
    }

    fn parcel_decode_bytes(&self, chunk: usize) -> Option<u64> {
        self.charge.parcel_decode_bytes(chunk)
    }

    /// **One**, where the local twin recommends `min(cores, pallet_count)` over
    /// the same bytes
    /// ([`CompressedFileSource::default_workers`](crate::CompressedFileSource::default_workers))
    /// — as a fetched gzip first pass's differs from a local one's, and the
    /// file's pallet count says what may be *cut*, not what a
    /// network should be asked for at once.
    ///
    /// **The reason is not that the network is untuned**, though it is
    /// (`docs/design/decisions.md`, "D2"): it is that the two errors are not
    /// symmetric. Recommending too few costs throughput on a link, and the
    /// caller types `--jobs` to take it back. Recommending too many opens
    /// `min(cores, pallet_count)` concurrent connections to a *third party's*
    /// server for a command that carries no flag saying so. So a later reading
    /// showing the link underused does not raise this number — it argues for
    /// raising `--jobs`, which is the caller's to type.
    fn default_workers(&self, _work: RowWork) -> Recommendation {
        Recommendation::Workers(1)
    }

    /// What a reader of *this file* holds, which the transport does not change
    /// — the same shape the local source answers, with the compressed window
    /// folded into the per-worker term. It is a recommendation about memory
    /// rather than about concurrency, so D2's one worker for a fetched source
    /// does not reach it, nor the plain remote source's silence, which has no
    /// pallet structure to charge for.
    fn default_worker_memory(&self, chunk: usize, work: RowWork) -> Option<WorkerMemory> {
        self.charge.parcel_worker_memory(chunk, work)
    }

    /// Told the parcels its reads draw from, as the local source's are.
    fn hint_folded(&self, through: Option<u64>) {
        self.charge.budget.parcels.folded(&self.codec, through);
    }

    /// Leave the retained pallet, if a piecewise read left one, checking what
    /// was read of it out of the window held beside it — so no fetch
    /// ([`ByteRangeSource::complete_reads`], as the local twin does).
    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async move { self.leave(self.take_held()).await })
    }
}

#[cfg(test)]
mod tests;
