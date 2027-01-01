//! The first pass over a compressed file with no complete index, whatever its
//! codec: a source reading the file forward from its start — or from the last
//! checkpoint an interrupted pass saved — building the index as it goes, and
//! handing over to the indexed source once it reaches the end.
//!
//! **The shell is codec-neutral; the decodes are the codec's**
//! ([`PassCodec`]), driven for every codec by one pass ([`Pass`]). What is
//! here: the read handed to the indexed source once there is one and to the
//! pass until then, the owner both are built over, the one download a
//! fetched file's frontier and tasks read (`download.rs`), the provider
//! (`windows.rs`) serving both the windows it placed, from the store's file
//! (`window/store.rs`), and a resumed index's, and the kept thread a local
//! file's async reads run on; what they all share, and a read's way through it,
//! is `shared.rs`'s, a fetched one's `fetching.rs`'s, and a stretch of decoding
//! either feeds `stretch.rs`'s. Which decode serves a read is the pass's
//! (`pass.rs`); where a checkpoint lies, what it carries and what runs ahead
//! of the frontier are the codec's adapter's (`codec.rs`).
//!
//! **One forward pass, then the indexed source.** The extent is open until the
//! frontier meets the file's end, in a read or decoding ahead of its readers
//! (`ahead.rs`), who read what it filed until then; at the end the complete
//! index, its windows in the pass's store, opens the source a later run opens
//! from its cache ([`CompressedFileSource`](super::CompressedFileSource),
//! [`FetchedCompressedSource`](crate::FetchedCompressedSource)), and every
//! read, partitioning and worker recommendation is that source's from then on
//! — so a cold `query`'s replay planned once the pass has ended reads pallets,
//! and one planned before is one reader's, but over a pass running ahead for
//! another run, which is cut at the pallets filed (`docs/design/decisions.md`, "D19").
//!
//! **No window is resident**: each is compressed as it is placed into the file of
//! whoever will save the index, or one the run alone holds, as `open`'s caller
//! says (`docs/design/decisions.md`, "D115") — where the pass's budget affords
//! it, and else the checkpoint is withdrawn, whatever the codec ("D319").
//!
//! **Announced where its first read begins, an entry's once read past a
//! spacing, and where it completes**, on the
//! status channel as the `.xz` walk is: the source says whether its
//! decode runs in parallel ahead of its scan, the arrangement reading only its
//! advice (`docs/design/decisions.md`, "D64").

use std::future::Future;
use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, TryLockError};

use bytes::Bytes;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use pgdt_core::Result;

use crate::cores;
use crate::kept::Kept;
use crate::ledger::RunFloor;
use crate::parallelism::{RowWork, WorkerMemory};
use crate::partition::Partitioning;
use crate::source::holdings::{Holdings, Sealed};
use crate::source::{BlockingRead, BuiltOver, ByteRangeSource, Extent, ParcelHold, Recommendation};

use crate::source::positioned::Positioned;

mod ahead;
pub(super) mod codec;
#[cfg(any(feature = "http", test))]
mod download;
#[cfg(any(feature = "http", test))]
mod fetching;
mod filing;
mod named;
pub(super) mod pass;
mod shared;
mod sizing;
mod stretch;
mod windows;

use self::codec::PassCodec;
#[cfg(any(feature = "http", test))]
pub(crate) use self::download::Download;
use self::filing::Ahead;
pub(crate) use self::filing::parcel_slot;
pub(crate) use self::named::Named;
use self::pass::Pass;
pub(crate) use self::shared::{Feed, Started};
use self::shared::{Shared, delegated, locked};
pub(crate) use self::sizing::Sizing;
use self::stretch::{Doing, Job};
pub(crate) use self::windows::PassWindows;

/// A compressed file read by its first pass ([`open`](crate::open)'s source
/// for one neither a cache nor its own structure indexes), building its index as a forward decode
/// reaches each checkpoint.
///
/// **One forward pass at the frontier**, behind a lock and taken one read
/// at a time, so the checkpoints are placed in file order whoever reads,
/// whichever of the caller's threads decoded the reaches it takes; a read
/// behind it is the pass's to serve ([`Pass::route`]) as far as the
/// frontier stands, and the frontier's past it ([`Leg`]).
///
/// **A local file's reads have one body**, run on the calling thread by the
/// synchronous read it hands a reader with a thread of its own, and on the
/// pass's kept thread by its async read ([`Shared::read_pulled`];
/// `docs/design/decisions.md`, "D126", "D280").
///
/// **Built over its dump's owner** ([`Feed::owner`]), whose decode budget it
/// answers its reads out of, as the indexed source it hands over to does: a run
/// registers with the owner once, and nothing is replayed on that source
/// (`docs/design/decisions.md`, "D327", "D332"). A file's
/// index as far as the pass has got is filed with the dump, and the indexed
/// source's in its place at the hand-over ("D330"), an entry's then alone.
pub(crate) struct FirstPass<C: PassCodec> {
    shared: Arc<Shared<C>>,
}

impl<C: PassCodec> std::ops::Deref for FirstPass<C> {
    type Target = Shared<C>;

    fn deref(&self) -> &Shared<C> {
        &self.shared
    }
}

impl<C: PassCodec> FirstPass<C> {
    /// The pass over `pass`, a codec's decodes `placed` from where `started`
    /// says, what it reads called `named`. `end` is where the stream ends,
    /// which `pass` was told too: `None` where nothing states it, as only a
    /// pulled stream's may be.
    ///
    /// **A file's index is the dump's from here on, as far as the pass has
    /// got; an entry's only once the pass has read it whole**, one dropped
    /// inside it keeping nothing of it (`docs/design/decisions.md`, "D333").
    pub(crate) fn over(
        named: Named,
        feed: Feed,
        end: Option<u64>,
        pass: Pass<C>,
        sizing: Sizing,
        started: Started,
    ) -> FirstPass<C> {
        #[cfg(any(feature = "http", test))]
        let (download, sizing) = match &feed {
            Feed::Pulled { .. } => (None, sizing),
            Feed::Fetched(raw) => {
                let stored_size = end.expect("a fetched object's length is its probe's");
                let download = Download::new(Arc::clone(raw.source()), sizing.piece, stored_size);
                (Some(Arc::new(download)), sizing.fetching())
            }
        };
        let holdings = feed.owner();
        let ahead = Ahead::new(pass.parcel_spacing());
        let inner = Arc::new(Mutex::new(pass));
        if named.stream().is_none() {
            let indexing = Arc::clone(&inner);
            holdings.dump().file_pass(move || locked(&indexing).compression_index());
        }
        let starts = match &feed {
            Feed::Pulled { .. } => Shared::start_kept,
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(_) => Shared::start_fetching,
        };
        let shared = Shared {
            feed,
            named,
            inner,
            #[cfg(any(feature = "http", test))]
            turn: tokio::sync::Mutex::new(()),
            budget: holdings.decoding(),
            abreast: Mutex::new(Some(holdings.pass_begun())),
            holdings,
            done: OnceLock::new(),
            ends: OnceLock::new(),
            sizing,
            stored: end,
            started: Mutex::new(Some(started)),
            #[cfg(any(feature = "http", test))]
            download,
            landed: Arc::new(Notify::new()),
            ahead,
            starts,
            kept: Kept::new(C::KEPT),
            #[cfg(test)]
            served_on: Mutex::default(),
        };
        FirstPass { shared: Arc::new(shared) }
    }

    /// Up to `len` bytes at `offset`, short only at the file's end: a local
    /// file's on the pass's kept thread, a fetched one's stepped between the
    /// runtime and a blocking thread.
    async fn read_up_to(&self, offset: u64, len: usize, strict: bool) -> Result<Bytes> {
        if let Some(done) = self.done.get() {
            return delegated(done, offset, len, strict).await;
        }
        match &self.feed {
            Feed::Pulled { stream, .. } => {
                let (shared, stream) = (Arc::clone(&self.shared), Arc::clone(stream));
                let runtime = tokio::runtime::Handle::current();
                self.kept
                    .run(move || shared.read_pulled(&stream, offset, len, strict, Some(&runtime)))
                    .await?
            }
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(raw) => self.shared.read_fetched(raw.source(), offset, len, strict).await,
        }
    }

    /// Leave the decode behind the frontier where it owes a check, decoding
    /// it to where that check is compared.
    ///
    /// Deficiency register: `deficiency: KD138` — run with no tasks, so on a
    /// fetched gzip pass its lift sets the download's room to two pieces, whatever
    /// a read's lift last set, at every `complete_reads`, which a pass's or a
    /// replay's finish calls, and a preamble-only read's, until the next read or
    /// parcel filed ahead: a task handed out under the wider room is refused
    /// the pieces past two and hands back nothing, the frontier decoding those
    /// bytes itself. **(c) unowned**; promoted by a reading of a fetched pass
    /// at a stated `--jobs` falling short of a local one's.
    async fn leave_behind(&self) -> Result<()> {
        match &self.feed {
            Feed::Pulled { stream, .. } => {
                let (shared, stream) = (Arc::clone(&self.shared), Arc::clone(stream));
                let runtime = tokio::runtime::Handle::current();
                self.kept
                    .run(move || {
                        let mut pass = shared.lock();
                        pass.lift(&shared.lift(0, None, &runtime));
                        shared.pull(&mut pass, &stream, &mut Doing::of(Job::Leave, None))
                    })
                    .await?
            }
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(raw) => self.leave_fetched(raw.source()).await,
        }
    }
}

/// A pulled stream's first pass, read on the calling thread
/// ([`ByteRangeSource::blocking_read`]).
struct PassRead<C: PassCodec> {
    shared: Arc<Shared<C>>,
    stream: Arc<dyn Positioned>,
    /// The runtime a lift of a gzip pass's tasks is handed: the one the read
    /// was asked for on, if any. The tasks run on the first lift's with any
    /// (`deflate/first_pass/ahead.rs`).
    runtime: Option<tokio::runtime::Handle>,
}

impl<C: PassCodec> BlockingRead for PassRead<C> {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        self.shared.read_pulled(&self.stream, offset, len, true, self.runtime.as_ref())
    }

    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        self.shared.read_pulled(&self.stream, offset, len, false, self.runtime.as_ref())
    }

    /// The indexed source's, once the pass has handed over to it: a parcel the
    /// pass filed is kept while unread and answers a piece's read whole.
    fn holding(self: Arc<Self>, hold: &Arc<ParcelHold>) -> Arc<dyn BlockingRead> {
        match self.shared.done.get().and_then(|done| done.blocking_read()) {
            Some(read) => read.holding(hold),
            None => self,
        }
    }
}

impl<C: PassCodec> Drop for FirstPass<C> {
    /// A decode running ahead ends with the parcel it is in.
    fn drop(&mut self) {
        self.shared.ahead.end();
    }
}

impl<C: PassCodec> Sealed for FirstPass<C> {}

/// The budget it draws from is held by the owner it was built over.
impl<C: PassCodec> BuiltOver for FirstPass<C> {
    fn owner(&self) -> &Holdings {
        &self.holdings
    }
}

impl<C: PassCodec> ByteRangeSource for FirstPass<C> {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            if len == 0 {
                return Ok(Bytes::new());
            }
            self.read_up_to(offset, len, true).await
        })
    }

    /// The read a scan to an open end makes: short only at the file's end,
    /// which the pass learns by reaching it.
    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            if len == 0 {
                return Ok(Bytes::new());
            }
            self.read_up_to(offset, len, false).await
        })
    }

    /// The indexed source's, once a fetched file's pass has handed over to it: a
    /// parcel the pass filed is kept while unread, and then until the fold is past
    /// it, nothing being held for it.
    #[cfg(any(feature = "http", test))]
    fn read_holding<'a>(
        &'a self,
        offset: u64,
        len: usize,
        strict: bool,
        hold: &'a ParcelHold,
    ) -> Option<Pin<Box<dyn Future<Output = Result<Bytes>> + Send + 'a>>> {
        match &self.feed {
            Feed::Pulled { .. } => None,
            Feed::Fetched(_) => {
                let done = self.done.get();
                let held = done.and_then(|done| done.read_holding(offset, len, strict, hold));
                Some(held.unwrap_or_else(|| match strict {
                    true => self.read_range(offset, len),
                    false => self.read_at_most(offset, len),
                }))
            }
        }
    }

    /// **A local file's from the first read**, the frontier's job on the
    /// calling thread, or the pass's kept one where it decodes ahead, until the
    /// pass reaches the end and the indexed source's
    /// read from then on, its open-end read beside the exact one; tasks ahead
    /// run on the runtime of the first read that lifted any.
    /// **A fetched file declines**, before the end and after it, as the
    /// fetched source does (`docs/design/decisions.md`, "D126", "D280").
    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        match &self.feed {
            Feed::Pulled { stream, .. } => Some(Arc::new(PassRead {
                shared: Arc::clone(&self.shared),
                stream: Arc::clone(stream),
                runtime: tokio::runtime::Handle::try_current().ok(),
            })),
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(_) => None,
        }
    }

    /// Open at the frontier until the pass reaches the end, or where it stood
    /// once it has failed, the indexed source's exact extent from the end on. A zstd frame stating its content
    /// size answers no sooner: nothing short of the pass says no frame
    /// follows it.
    ///
    /// **Nobody waits here for a parcel being filed**, a scan asking after each
    /// chunk: the frontier is past the last filed, which is what is answered.
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move {
            if let Some(done) = self.done.get() {
                return done.extent().await;
            }
            Ok(match self.inner.try_lock() {
                Ok(pass) => pass.extent(),
                Err(TryLockError::Poisoned(pass)) => pass.into_inner().extent(),
                Err(TryLockError::WouldBlock) => {
                    Extent::Open { at_least: self.ahead.parcels.end() }
                }
            })
        })
    }

    /// **The codec's pass hears it, and the indexed source never does**: once
    /// the pass has ended, every decode is charged its widest at open.
    fn hint_floor(&self, floor: Option<RunFloor>) {
        self.lock().bound(floor);
    }

    /// The transport's, which the indexed source reads through too: a local
    /// file's pass and its indexed source keep none.
    fn hint_cancellation(&self, cancel: CancellationToken) {
        match &self.feed {
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(raw) => raw.hint_cancellation(cancel),
            Feed::Pulled { .. } => drop(cancel),
        }
    }

    /// The indexed source's, once the pass has handed over to it, and before that
    /// what the parcels it files ahead of its readers are kept by: heard under the
    /// name they have then, which the hand-over changes with where the fold
    /// stands.
    fn hint_folded(&self, through: Option<u64>) {
        match self.done.get() {
            Some(done) => {
                self.shared.ahead.in_hand.folded(through);
                done.hint_folded(through)
            }
            None => self.shared.folded(through),
        }
    }

    /// The parcels filed ahead of its readers where the pass runs so, and one
    /// partition where it does not ([`Shared::open_partitions`]).
    fn partitions(&self, range: Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        match self.done.get() {
            Some(done) => {
                self.shared.ahead.in_hand.begins(range.start);
                done.partitions(range, chunk, budget)
            }
            None => self.shared.open_partitions(range, chunk),
        }
    }

    fn parcel_decode_bytes(&self, chunk: usize) -> Option<u64> {
        self.done.get().and_then(|done| done.parcel_decode_bytes(chunk))
    }

    /// **Of a local file whose rows are gathered or checked, a ceiling at the
    /// workers its length can feed**, whatever its codec, up to the cores this
    /// process was given ([`Recommendation::sharing`]): a reader is seated as the
    /// pass has a parcel ready for it, so one held at its decode seats the few it
    /// feeds (`docs/design/decisions.md`, "D2"). A stream whose length nothing
    /// states is taken to feed them all.
    ///
    /// Of one whose rows are only passed, those cores as a count, no more of them
    /// than the physical cores its affinity allows, capped at the file's
    /// count of reaches: every worker past the frontier runs one ahead of it.
    /// A fetched one, one, as the fetched source answers: its tasks run, and its
    /// decode goes ahead of its readers, only under a stated count, all of them
    /// reading the one download its frontier reads.
    /// The indexed source's, once the pass has handed over to it.
    fn default_workers(&self, work: RowWork) -> Recommendation {
        if let Some(done) = self.done.get() {
            return done.default_workers(work);
        }
        match &self.feed {
            Feed::Pulled { .. } => {
                let count = cores::passing(self.sizing.reaches);
                match work {
                    RowWork::Recorded => {
                        Recommendation::sharing(self.stored.unwrap_or(u64::MAX), count)
                    }
                    RowWork::Passed | RowWork::Replayed => Recommendation::Workers(count),
                }
            }
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(_) => Recommendation::Workers(1),
        }
    }

    /// What the pass and the workers beside it hold while the stream is open
    /// ([`Shared::open_memory`]), and from the hand-over on what the indexed
    /// source says.
    fn default_worker_memory(&self, chunk: usize, work: RowWork) -> Option<WorkerMemory> {
        if let Some(done) = self.done.get() {
            return done.default_worker_memory(chunk, work);
        }
        Some(self.open_memory(chunk, work))
    }

    /// Leave the decode behind the frontier, comparing the check of a closed
    /// pallet it sits inside, and then the indexed source's, once there is one.
    ///
    /// Deficiency register: `deficiency: KD230` — over a local file it sends
    /// the leaving to the kept thread whether or not the pass has handed over,
    /// and `hand_over` retired that thread, so the first call after the end
    /// starts another, idle in the blocking pool until the pass drops. **(c)
    /// unowned**; promoted by a blocking pool short of threads after a first
    /// pass's end.
    /// Nothing else: a pass stopped short of the end has not reached the
    /// checks its writer left there, and reaching them would mean decoding the
    /// rest of the file.
    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async move {
            self.leave_behind().await?;
            match self.done.get() {
                Some(done) => done.complete_reads().await,
                None => Ok(()),
            }
        })
    }
}

#[cfg(test)]
mod tests;
