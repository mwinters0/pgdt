//! The compressed source over a stream pulled through its positioned read, as
//! a local file is: a parcel decoded into a slot where the budget holds what a
//! reader doing so costs, piecewise past it.

use std::future::Future;
use std::ops::Range;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use bytes::Bytes;

use pgdt_core::{EntryName, Error, Result};

use crate::cores;
use crate::parallelism::{RowWork, WorkerMemory};
use crate::partition::Partitioning;
use crate::source::holdings::{Holdings, OpenedDump, Sealed};
use crate::source::pool::BufferPool;
use crate::source::{
    BlockingRead, BuiltOver, ByteRangeSource, Extent, ParcelHold, Recommendation, read_within,
};

use super::charge::{StreamCharge, StreamCost};
use super::deflate::{DeflateCodec, is_bgzf, walk_file};
use super::parcels::{Claim, DecodedParcel, ParcelCache, ParcelKey};
use super::xz::XzCodec;
use super::zstd::{Table, ZstdCodec, read_table};
use super::{
    Codec, CompressionIndex, Format, LivePallet, RECOGNITION_BYTES, Skippable, codec_over,
    piece_of, short_read,
};
use crate::source::local::DumpFile;
use crate::source::positioned::Positioned;

/// A `ByteRangeSource` decoding a compressed local stream on the fly, a file or
/// an archive's entry, whatever
/// its codec (`docs/design/decisions.md`, "D14", "D15").
///
/// **One stream, positioned reads only.** Nothing here holds a cursor: every
/// decode reads its compressed bytes through `Positioned`, a file's `pread`,
/// so the stream is shared by everything and disturbs nothing, and what stores
/// it is the stream's own. A decode pulls from it, which is where this source and
/// [`FetchedCompressedSource`](crate::FetchedCompressedSource) part, whose
/// bytes have to be fetched into a window first
/// (`docs/design/decisions.md`, "D15").
///
/// **Two arms, and the budget picks between them**, as the fetched source's do:
///
/// - Where the stated budget holds what one reader of whole parcels costs, the
///   retention list with it (`StreamCharge::affordable`), a read decodes the
///   parcels it lands in into slots of its owner's `ParcelCache` and slices the
///   answer out of them, a pallet of several parcels decoded a parcel at a
///   time by a decoder kept standing between them (`Standing`). The codec
///   names a parcel from its index alone, so no lock is held across a
///   decode; what this arm does take is that `ParcelCache`'s retention
///   list, the pools' and the standing decoders' list.
/// - Where it does not, the pallet is read **in pieces** through one live
///   handle, kept across reads so a forward scan continues rather than
///   restarting (`LivePallet`).
///
/// A parcel's decode compares its check before it returns, and the piecewise
/// arm compares the parcel its decode is in when it leaves the pallet, or as
/// the run ends for the pallet a read left it inside
/// ([`ByteRangeSource::complete_reads`]).
pub struct CompressedFileSource {
    /// The compressed bytes every decode shares, a file's naming its path
    /// where a read of it fails.
    stream: Arc<dyn Positioned>,
    /// The file's pallets and parcels and how to decode one — everything a decode needs
    /// but the file's bytes, a gzip pallet's window read through the provider
    /// its index carries. It holds no source.
    pub(super) codec: Arc<dyn Codec>,
    /// The live piecewise decode, or `None` where no read has taken that arm
    /// yet, its last decode failed or `complete_reads` has left it. Behind a
    /// `Mutex` because a handle goes forward only and one position cannot
    /// serve two readers — which is why that arm advises a single partition
    /// ([`partition_advice`](super::charge::partition_advice)).
    live: Arc<Mutex<Option<LivePallet>>>,
    /// What a reader of this file is charged and which arm its reads take,
    /// under the decode budget its owner holds, whose pools, parcels and
    /// standing decoders its reads draw from.
    /// [`FetchedCompressedSource`](crate::FetchedCompressedSource) holds the
    /// same value ([`StreamCharge`]).
    pub(super) charge: StreamCharge,
    /// The owner it is built over, which holds that budget
    /// (`docs/design/decisions.md`, "D327", "D332").
    holdings: Holdings,
}

impl CompressedFileSource {
    /// Open `path` as a compressed file of whichever format its first bytes
    /// name, building its index before this call returns — for `.xz`, walking
    /// its stream footers, for BGZF, its members' headers, and for a zstd file
    /// in the seekable format, reading its seek table.
    ///
    /// A file whose first bytes name no format this build reads is refused,
    /// [`Error::SourceNotReadable`], and so is any other gzip or zstd one,
    /// and any lz4 one, whose index only a first pass builds — which
    /// [`open`](crate::open) runs — so it opens here only through
    /// [`CompressedFileSource::with_index`]: a gzip one that is not BGZF and
    /// one opening with a BGZF member whose chain then breaks, and a zstd one
    /// not in the seekable format and one whose seek table does not hold,
    /// each refused by its own reason.
    /// Recognition that falls back to the plain source, and checks an index a
    /// cache hands in, is [`open`](crate::open).
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let file = DumpFile::open(path.as_ref())?;
        let mut leading = [0u8; RECOGNITION_BYTES];
        let read = Positioned::read_at(&file, 0, &mut leading)?;
        let leading = &leading[..read];
        let stored_size = file.metadata()?.len();
        let (_, behind) = Skippable::read_behind(leading, stored_size, |at, head| {
            Positioned::read_at(&file, at, head)
        })?;
        let named = file.path().display().to_string();
        let refuse =
            |why: &str| Error::SourceNotReadable { origin: named.clone(), why: why.to_string() };
        match Format::recognize(leading, &behind) {
            None => Err(refuse("its first bytes name no compressed format this build reads")),
            Some(Format::Xz) => Self::walked_xz(file),
            Some(Format::Gzip) if is_bgzf(leading) => {
                Self::walked_bgzf(file, &named)?.ok_or_else(|| {
                    refuse(
                        "it opens with a BGZF member and its chain of members does not hold — \
                         damaged, cut short, or a later member not BGZF's — so its index is \
                         built by a first pass over it, which `pgdt_io::open` runs: this source \
                         opens one only over a complete index (`CompressedFileSource::with_index`)",
                    )
                })
            }
            Some(Format::Gzip) => Err(refuse(
                "it is gzip-compressed and not BGZF, and such a file's index is built by a first \
                 pass over it, which `pgdt_io::open` runs: this source opens one only over a \
                 complete index (`CompressedFileSource::with_index`)",
            )),
            Some(Format::Lz4) => Err(refuse(
                "it is lz4-compressed, and such a file's index is built by a first pass over it, \
                 which `pgdt_io::open` runs: this source opens one only over a complete index \
                 (`CompressedFileSource::with_index`)",
            )),
            Some(Format::Zstd) => match Self::read_seekable(file, &named)? {
                Ok(source) => Ok(source),
                Err(Table::Broken) => Err(refuse(
                    "it ends in zstd's seekable-format footer and its seek table does not hold, \
                     so its index is built by a first pass over it, which `pgdt_io::open` runs: \
                     this source opens one only over a complete index \
                     (`CompressedFileSource::with_index`)",
                )),
                Err(_) => Err(refuse(
                    "it is zstd-compressed and not in the seekable format, and such a file's \
                     index is built by a first pass over it, which `pgdt_io::open` runs: this \
                     source opens one only over a complete index \
                     (`CompressedFileSource::with_index`)",
                )),
            },
        }
    }

    /// Open the `.xz` file at `path`, walking its stream footers for its
    /// table: what [`open`](crate::open) does where the origin's probe has
    /// already recognised it.
    pub(crate) fn xz(path: &Path) -> Result<Self> {
        Self::walked_xz(DumpFile::open(path)?)
    }

    fn walked_xz(file: DumpFile) -> Result<Self> {
        let stored_size = file.metadata()?.len();
        let codec = Arc::new(XzCodec::walk(&file, stored_size)?);
        Ok(Self::over(file, codec))
    }

    /// Open the BGZF file at `path`, walking its members' headers for its
    /// index and naming it `named` as it says so: `None` where the chain
    /// breaks, the file then being a first pass's to read
    /// ([`open`](crate::open)).
    pub(crate) fn bgzf(path: &Path, named: &str) -> Result<Option<Self>> {
        Self::walked_bgzf(DumpFile::open(path)?, named)
    }

    fn walked_bgzf(file: DumpFile, named: &str) -> Result<Option<Self>> {
        let stored_size = file.metadata()?.len();
        let Some(index) = walk_file(named, &file, stored_size)? else {
            return Ok(None);
        };
        let codec = Arc::new(DeflateCodec::over(index, stored_size)?);
        Ok(Some(Self::over(file, codec)))
    }

    /// Open the local zstd file at `path` from its seek table, naming it
    /// `named` as it says so: `None` where the file is not in the seekable
    /// format or its table does not hold, the file then being a first pass's
    /// to read ([`open`](crate::open); `docs/design/decisions.md`, "D291").
    pub(crate) fn seekable_zstd(path: &Path, named: &str) -> Result<Option<Self>> {
        Ok(Self::read_seekable(DumpFile::open(path)?, named)?.ok())
    }

    /// The source over `file`'s seek table, or what was found in its place.
    fn read_seekable(file: DumpFile, named: &str) -> Result<std::result::Result<Self, Table>> {
        let stored_size = file.metadata()?.len();
        let index = match read_table(named, &file, stored_size)? {
            Table::Read(index) => index,
            other => return Ok(Err(other)),
        };
        let codec = Arc::new(ZstdCodec::over(index, stored_size)?);
        Ok(Ok(Self::over(file, codec)))
    }

    /// Open `path` from an index a previous build of the *same* file
    /// produced, **without building it again**
    /// (`docs/design/decisions.md`, "D18").
    ///
    /// The codec validates the index against the file's own length before
    /// trusting it, and a seek table for internal consistency, reading **no
    /// bytes** — so an
    /// index that does not describe this file costs nothing to reject, and a
    /// pallet's own check is what catches one that survives validation. A
    /// rejected index is the error [`open`](crate::open) turns into
    /// [`Recognized::Mismatch`](crate::Recognized::Mismatch) rather than a
    /// rebuild.
    ///
    /// It is built over an owner made for it alone.
    pub fn with_index(path: impl AsRef<Path>, index: CompressionIndex) -> Result<Self> {
        let file = DumpFile::open(path.as_ref())?;
        let holdings = Holdings::of(OpenedDump::of(Arc::new(file.clone())));
        let stored_size = file.metadata()?.len();
        Self::with_index_in(Arc::new(file), stored_size, index, None, &holdings)
    }

    /// [`CompressedFileSource::with_index`] over `stream`, already open and
    /// `stored_size` bytes long, built over `holdings`: the indexed source a
    /// first pass hands over to, reading the pass's stream over the pass's
    /// owner, its index filed with the dump as that of the entry `named`, or as
    /// the file's own (`docs/design/decisions.md`, "D330").
    pub(crate) fn with_index_in(
        stream: Arc<dyn Positioned>,
        stored_size: u64,
        index: CompressionIndex,
        named: Option<Arc<EntryName>>,
        holdings: &Holdings,
    ) -> Result<Self> {
        Self::handed_over(stream, stored_size, index, named, holdings, |_| ())
    }

    /// [`Self::with_index_in`], `built` told of the codec made of the index
    /// before the dump holds it: what a first pass filed is that codec's by the
    /// time another source of the stream reads by it.
    pub(super) fn handed_over(
        stream: Arc<dyn Positioned>,
        stored_size: u64,
        index: CompressionIndex,
        named: Option<Arc<EntryName>>,
        holdings: &Holdings,
        built: impl FnOnce(&Arc<dyn Codec>),
    ) -> Result<Self> {
        let codec = codec_over(index, stored_size)?;
        built(&codec);
        holdings.dump().file_index(named, Arc::clone(&codec));
        Ok(Self::decoding_by(stream, codec, holdings))
    }

    /// A file read as a dump of its own by `codec`, through
    /// [`Self::decoding_by`], which every constructor comes to: a reader is
    /// charged the codec's largest parcel
    /// ([`StreamCharge`]), the slot it decodes into, whatever its pallets'
    /// width (`docs/design/decisions.md`, "D322").
    ///
    /// **The decoder charge includes the compressed input chunk because this
    /// source does not lend**: a file holds nothing, so every decode here
    /// builds that buffer, where
    /// [`FetchedCompressedSource`](crate::FetchedCompressedSource) reads out of
    /// bytes it already has and charges the lending footprint plus the window
    /// instead.
    ///
    /// **Nothing bills the index.** One built inside
    /// [`CompressedFileSource::open`], or read from a cache before
    /// [`Self::with_index`] is handed it, is resident before any run
    /// registers; one a first pass hands over grew during a run's own
    /// reads, under the budget it registered with the pass, its checkpoints billed by
    /// none of the pass's terms.
    // Deficiency register: `deficiency: KD26` — this index and the parcel
    // table read off it (`Parcels`) are the only terms in the memory account
    // that grow with the *file* rather than with the worker count, but a
    // directory archive's compressed `toc.dat` held decoded and the list of the
    // parcels a first pass filed (`OpenParcels`), one index an
    // archive's compressed entry among them (D333), and a source whose index is not small beside
    // [`MEMORY_UNPOOLED_BOUND`] therefore holds bytes no charge names.
    // **(c) unowned**; closing it means a per-source term, which
    // [`WorkerMemory`] does not have. Billing an index built before the run
    // buys accuracy and no protection, the build having already happened; a
    // first pass's grows while the run reads.
    fn over(file: DumpFile, codec: Arc<dyn Codec>) -> Self {
        let holdings = Holdings::of(OpenedDump::of(Arc::new(file.clone())));
        holdings.dump().file_index(None, Arc::clone(&codec));
        Self::decoding_by(Arc::new(file), codec, &holdings)
    }

    /// [`CompressedFileSource::over`] by a `codec` its dump holds already,
    /// drawing from the decode budget of `holdings`, the owner it is built over
    /// (`docs/design/decisions.md`, "D327", "D332"): its reads take their
    /// buffers off the runtime's tasks, so each may wait where a loop permits
    /// it. Sources of one stream handed one `codec` share its parcels.
    pub(in crate::source) fn decoding_by(
        stream: Arc<dyn Positioned>,
        codec: Arc<dyn Codec>,
        holdings: &Holdings,
    ) -> Self {
        let charge = StreamCharge::over(holdings.decoding(), StreamCost::pulled(&*codec));
        let live = Arc::new(Mutex::new(None));
        Self { stream, codec, live, charge, holdings: holdings.clone() }
    }

    /// How long the stream's plaintext is, as its index says.
    pub(in crate::source) fn plaintext_size(&self) -> u64 {
        self.codec.plaintext_size()
    }

    /// The read both [`ByteRangeSource::read_range`] and
    /// [`ByteRangeSource::blocking_read`] make.
    fn file_read(&self) -> FileRead {
        FileRead {
            stream: Arc::clone(&self.stream),
            codec: Arc::clone(&self.codec),
            live: Arc::clone(&self.live),
            charge: self.charge.clone(),
            hold: None,
        }
    }

    /// Parcel `index`, from the read's own hold where it keeps one
    /// ([`ParcelHold`]), and otherwise claimed, once whatever it held is let go.
    fn parcel(index: usize, read: &FileRead, cache: &ParcelCache) -> Result<Arc<DecodedParcel>> {
        let Some(hold) = &read.hold else { return Self::claimed(index, read, cache) };
        let key = ParcelKey { stream: (&read.codec).into(), parcel: index };
        if let Some(held) = hold.take_up(|held: &HeldParcel| held.key.is(&key)) {
            return Ok(Arc::clone(&held.parcel));
        }
        let parcel = Self::claimed(index, read, cache)?;
        hold.keep(HeldParcel { key, parcel: Arc::clone(&parcel) });
        Ok(parcel)
    }

    /// Parcel `index`, from the retention list, from another reader's decode
    /// of it, or freshly decoded into a slot of the parcel pool
    /// ([`ParcelCache::claim`]): a pallet of one parcel decoded whole, and a
    /// parcel of a pallet of several by the decoder standing nearest before
    /// it, or one begun at the pallet's start ([`Standing::take`]).
    ///
    /// **A wait here blocks the thread**, which is the blocking one every read
    /// runs on: a `spawn_blocking`'s for
    /// [`CompressedFileSource::read_range`](ByteRangeSource::read_range), the
    /// caller's own for [`ByteRangeSource::blocking_read`].
    fn claimed(index: usize, read: &FileRead, cache: &ParcelCache) -> Result<Arc<DecodedParcel>> {
        let decoding = loop {
            match cache.claim(&read.codec, index) {
                Claim::Hit(parcel) => return Ok(parcel),
                Claim::Wait(flight) => {
                    if let Some(parcel) = flight.wait() {
                        return Ok(parcel);
                    }
                }
                Claim::Decode(decoding) => break decoding,
            }
        };
        let (codec, stream) = (&*read.codec, &*read.stream);
        let parcels = codec.parcels();
        let plaintext = parcels.plaintext(index).ok_or_else(short_read)?;
        let len = usize::try_from(plaintext.end - plaintext.start).map_err(|_| short_read())?;
        let (pallet, nth) = parcels.place(index);
        // A slot is the file's largest parcel, so `len` is never above it.
        let mut slot = cache.slot(parcels.slot().ok_or_else(short_read)?);
        // A decode that fails drops its slot, which `Drop` releases to the
        // pool as the plain source's failed read does, and its claim, which
        // leaves whoever was waiting on it to claim the parcel again.
        let out = &mut slot.as_mut()[..len];
        let mut hand = read.charge.budget.standing.take(&read.codec, pallet, nth);
        match parcels.in_pallet(pallet) {
            1 => codec.decode(pallet, stream, out)?,
            _ => hand.decoder(stream)?.read_parcel(stream, nth, out)?,
        }
        hand.stand();
        #[cfg(feature = "introspect")]
        slot.wrote(len, pgdt_core::internal::Wrote::Decode);
        Ok(decoding.land(DecodedParcel { slot, len }))
    }

    /// A read served by decoding the parcels it lands in.
    ///
    /// A read inside one parcel is a **slice of that parcel**
    /// ([`DecodedParcel::slice`]), so the common case copies nothing; one that
    /// straddles a boundary is assembled into a chunk-pool buffer
    /// ([`DecodedParcel::copy_piece`]), one covering parcel held at a time.
    fn read_by_parcels(
        offset: u64,
        len: usize,
        read: &FileRead,
        cache: &ParcelCache,
    ) -> Result<Bytes> {
        let end = offset.checked_add(len as u64).ok_or_else(short_read)?;
        let parcels = read.codec.parcels();
        let covering = parcels.within(offset..end);
        if covering.is_empty() {
            return Err(short_read());
        }
        let base =
            |index| parcels.plaintext(index).map(|parcel| parcel.start).ok_or_else(short_read);
        if covering.len() == 1 {
            let index = covering.start;
            let parcel = Self::parcel(index, read, cache)?;
            // `within` answers the parcel *covering* the start.
            return parcel.slice(base(index)?, offset, len);
        }
        let mut out = read.charge.budget.pool.obtain(len);
        let mut covered = 0usize;
        for index in covering {
            let parcel = Self::parcel(index, read, cache)?;
            covered += parcel.copy_piece(base(index)?, offset, end, out.as_mut());
        }
        if covered != len {
            return Err(short_read());
        }
        #[cfg(feature = "introspect")]
        out.wrote(len, pgdt_core::internal::Wrote::Copy);
        Ok(Bytes::from_owner(out).slice(..len))
    }

    /// A read served **without holding a decoded parcel**: the covering
    /// pallets are read in pieces through one live handle, which holds the
    /// decoder and whatever input it builds and never the plaintext.
    ///
    /// It is what a file whose largest parcel does not fit the stated budget is
    /// read through ([`StreamCharge::affordable`]), where decoding a parcel whole
    /// would allocate more than the caller allowed — up to the whole file, on
    /// a file of one parcel — and it is the same mechanism
    /// [`FetchedCompressedSource::read_in_pieces`](crate::FetchedCompressedSource::read_in_pieces)
    /// drives, with a pulled stream in place of a fetched window
    /// (`docs/design/decisions.md`, "D15").
    ///
    /// **The handle is kept across reads**, which is what makes a forward scan
    /// cost one decode of the file rather than one per read ([`LivePallet`]).
    /// The mutex is therefore held across the decode, and one position cannot
    /// serve two readers — the single partition
    /// [`partition_advice`](super::charge::partition_advice)'s other arm
    /// advises.
    fn read_in_pieces(
        offset: u64,
        len: usize,
        codec: &dyn Codec,
        stream: &dyn Positioned,
        live: &Mutex<Option<LivePallet>>,
        chunks: &Arc<BufferPool>,
    ) -> Result<Bytes> {
        let end = offset.checked_add(len as u64).ok_or_else(short_read)?;
        let covering = codec.pallets_in(offset..end);
        if covering.is_empty() {
            return Err(short_read());
        }
        let mut out = chunks.obtain(len);
        let mut live = live.lock().unwrap_or_else(|e| e.into_inner());
        let mut covered = 0usize;
        for index in covering {
            let pallet = codec.plaintext(index).ok_or_else(short_read)?;
            let Some((at, from, n)) = piece_of(pallet, offset, end) else {
                continue;
            };
            // A failed decode leaves no state the next read can reason about,
            // so the handle is dropped rather than completed, there being
            // nothing to verify against.
            let filled = match LivePallet::serve(
                &mut live,
                codec,
                index,
                stream,
                from,
                &mut out.as_mut()[at..at + n],
            ) {
                Ok(filled) => filled,
                Err(e) => {
                    *live = None;
                    return Err(e);
                }
            };
            covered += filled;
        }
        drop(live);
        if covered != len {
            return Err(short_read());
        }
        #[cfg(feature = "introspect")]
        out.wrote(len, pgdt_core::internal::Wrote::Decode);
        Ok(Bytes::from_owner(out).slice(..len))
    }
}

/// What this source's read keeps in its reader's [`ParcelHold`].
struct HeldParcel {
    key: ParcelKey,
    parcel: Arc<DecodedParcel>,
}

/// A read decoding the parcels it lands in, on the calling thread: the one body
/// of this source's reads (`docs/design/decisions.md`, "D280"), taking the arm
/// the budget picks as the read starts.
#[derive(Clone)]
struct FileRead {
    stream: Arc<dyn Positioned>,
    codec: Arc<dyn Codec>,
    live: Arc<Mutex<Option<LivePallet>>>,
    charge: StreamCharge,
    /// Where its one reader has the parcel it is in held between its reads.
    hold: Option<Arc<ParcelHold>>,
}

impl BlockingRead for FileRead {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        // A zero-length read covers no parcels, so it is answered here rather
        // than left to look like a read past the end.
        if len == 0 {
            return Ok(Bytes::new());
        }
        let (codec, stream, chunks) = (&*self.codec, &*self.stream, &self.charge.budget.pool);
        match self.charge.parcel_path() {
            Some(cache) => CompressedFileSource::read_by_parcels(offset, len, self, cache),
            None => {
                // The budget now affords no parcel, so neither does its reader's.
                if let Some(hold) = &self.hold {
                    hold.let_go();
                }
                CompressedFileSource::read_in_pieces(offset, len, codec, stream, &self.live, chunks)
            }
        }
    }

    /// Within the plaintext the index states.
    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        read_within(self, self.codec.plaintext_size(), offset, len)
    }

    fn holding(self: Arc<Self>, hold: &Arc<ParcelHold>) -> Arc<dyn BlockingRead> {
        Arc::new(Self { hold: Some(Arc::clone(hold)), ..Self::clone(&self) })
    }
}

impl Sealed for CompressedFileSource {}

/// The budget it draws from is held by the owner it was built over.
impl BuiltOver for CompressedFileSource {
    fn owner(&self) -> &Holdings {
        &self.holdings
    }
}

impl ByteRangeSource for CompressedFileSource {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        let read = self.file_read();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || read.read_range(offset, len))
                .await
                .map_err(Error::join)?
        })
    }

    /// The decode on the caller's thread, either arm, as the async read makes
    /// it on a blocking task's.
    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        Some(Arc::new(self.file_read()))
    }

    /// The plaintext length, from the index built at open or handed in — no further
    /// decode, no I/O, and no lock, and exact, the index being complete.
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move { Ok(Extent::Exact(self.codec.plaintext_size())) })
    }

    fn partitions(&self, range: Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        self.charge.partitions(&self.codec, range, chunk, budget)
    }

    fn parcel_decode_bytes(&self, chunk: usize) -> Option<u64> {
        self.charge.parcel_decode_bytes(chunk)
    }

    /// **The cores this process was given** (`cores::reading`), so a
    /// container told `--cpus=3.5` recommends three.
    ///
    /// **Decode demonstrably scales**
    /// (`parallel-scan-throughput`; `docs/design/decisions.md`, "D2"). What
    /// the caller's budget affords still binds afterwards
    /// (`worker_count`).
    ///
    /// **Capped at this file's own pallet count**, a piece ending
    /// at a pallet boundary — and capped *here*, where the count is
    /// recommended, because the recommendation is multiplied into a budget
    /// request ([`ByteRangeSource::default_worker_memory`]) and printed beside
    /// it ([`Arrangement::resolve`](crate::Arrangement::resolve)).
    fn default_workers(&self, _work: RowWork) -> Recommendation {
        Recommendation::Workers(cores::reading(self.codec.pallet_count()))
    }

    /// **What readers of this file hold**: `StreamCharge::parcel_worker_memory`
    /// — the per-reader charge plus the parcel pool's retention list, the shape
    /// `worker_count` and `Parallelism::fit` both solve
    /// against to hand back a count. `None` where there is no parcel path to
    /// buy — a file with no parcels, or one whose largest parcel is not a length
    /// on this target — since the piecewise arm has no second worker to
    /// give at any budget.
    ///
    /// **It is charged at the chunk the caller will read by**, which is what
    /// `StreamCharge::affordable` compares a budget against once the loop has
    /// announced it.
    fn default_worker_memory(&self, chunk: usize, work: RowWork) -> Option<WorkerMemory> {
        self.charge.parcel_worker_memory(chunk, work)
    }

    /// Told the parcels its reads draw from.
    fn hint_folded(&self, through: Option<u64>) {
        self.charge.budget.parcels.folded(&self.codec, through);
    }

    /// Leave the live piecewise pallet, if a read left one seated, checking
    /// what was read of it (`LivePallet::leave`). The parcel arm compares a parcel's before a
    /// read returns, so this is the only pallet whose bytes can have gone out
    /// unverified — seated by the piecewise arm, and still seated where
    /// another run's larger budget moved later reads to the parcel arm. The
    /// decoders standing between parcels owe nothing, every parcel they
    /// decoded having been checked, and stay for the readers they stand for.
    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async move {
            let (stream, codec) = (Arc::clone(&self.stream), Arc::clone(&self.codec));
            let live = Arc::clone(&self.live);
            tokio::task::spawn_blocking(move || {
                let leaving = live.lock().unwrap_or_else(|e| e.into_inner()).take();
                leaving.map_or(Ok(()), |leaving| leaving.leave(codec.parcels(), &*stream))
            })
            .await
            .map_err(Error::join)?
        })
    }
}

#[cfg(test)]
pub(super) mod tests;
