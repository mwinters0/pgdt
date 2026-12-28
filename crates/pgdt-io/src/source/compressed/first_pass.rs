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
//! file's async reads run on. Which decode serves a read is the pass's
//! (`pass.rs`); where a checkpoint lies, what it carries and what runs ahead
//! of the frontier are the codec's adapter's (`codec.rs`).
//!
//! **One partition until the end, then the indexed source.** The extent is
//! open until a read meets the file's end, so nothing cuts the file and one
//! forward pass serves the scan; at the end the complete index, its windows
//! in the pass's store, opens the source a later run opens from its
//! cache ([`CompressedFileSource`],
//! [`FetchedCompressedSource`](crate::FetchedCompressedSource)), and every
//! read, partitioning and worker recommendation is that source's from then on
//! — so a cold `query`'s replay planned once the pass has ended reads pallets,
//! one planned before with one reader (`docs/design/decisions.md`, "D19").
//!
//! **No window is resident**: each is compressed as it is placed into the file of
//! whoever will save the index, or one the run alone holds, as `open`'s caller
//! says (`docs/design/decisions.md`, "D115") — where the pass's budget affords
//! it, and else the checkpoint is withdrawn, whatever the codec ("D319").
//!
//! **Announced where its first read begins, an entry's once read past a
//! spacing, and where it completes**, on the
//! status channel as the `.xz` walk is: the source says why its scan is one
//! reader and whether its decode runs ahead of it, the arrangement reading
//! only its advice (`docs/design/decisions.md`, "D64").

use std::future::Future;
use std::ops::Range;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};

use bytes::Bytes;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

#[cfg(any(feature = "http", test))]
use pgdt_core::Error;
use pgdt_core::Result;

use crate::cores;
use crate::kept::Kept;
use crate::ledger::RunFloor;
use crate::parallelism::{WorkerMemory, worker_count};
use crate::partition::Partitioning;
use crate::source::holdings::{Holdings, OpenedDump, PassUnderway, Sealed};
use crate::source::pool::{BufferPool, PooledBuffer};
use crate::source::{BlockingRead, BuiltOver, ByteRangeSource, Extent, ParcelHold, Recommendation};

use super::parcels::DecodeBudget;
use super::{CompressedFileSource, short_read};
#[cfg(any(feature = "http", test))]
use super::{FetchedCompressedSource, INPUT_CHUNK};
use crate::source::local::DumpFile;
use crate::source::positioned::Positioned;

pub(super) mod codec;
#[cfg(any(feature = "http", test))]
mod download;
mod named;
pub(super) mod pass;
mod sizing;
mod windows;

use self::codec::{Lift, PassCodec, Reads};
#[cfg(any(feature = "http", test))]
pub(crate) use self::download::Download;
pub(crate) use self::named::Named;
use self::pass::{Pass, Route, Served};
pub(crate) use self::sizing::Sizing;
pub(crate) use self::windows::PassWindows;

/// A compressed file read by its first pass ([`open`](crate::open)'s source
/// for one neither a cache nor its own structure indexes), building its index as a forward decode
/// reaches each checkpoint.
///
/// **One forward pass at the frontier**, behind a lock and taken one read
/// at a time, so the checkpoints are placed in file order whoever reads,
/// whichever of the caller's threads decoded the chunks it takes; a read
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

/// What a [`FirstPass`] holds, shared with the synchronous read it hands out
/// and reached through it, its fields private to the pass.
pub(crate) struct Shared<C: PassCodec> {
    feed: Feed,
    /// What the pass calls what it reads.
    named: Named,
    /// The codec's decodes and the index as far as they have got, locked for
    /// a pulled read whole, its hand-over included, a fetched read's decode
    /// steps and hand-over, a floor heard, the decode behind left as a run's reads
    /// complete, or a snapshot, never across an `await`.
    inner: Arc<Mutex<Pass<C>>>,
    /// Serialises a fetched feed's reads: the frontier goes forward only, and
    /// the feed releases `inner` while it waits for bytes.
    #[cfg(any(feature = "http", test))]
    turn: tokio::sync::Mutex<()>,
    /// The decode budget its owner holds, whose chunk pool a read is answered
    /// in; its parcels and decoders are the indexed source's to use.
    budget: Arc<DecodeBudget>,
    /// The owner it is built over, which the indexed source is built over too.
    holdings: Holdings,
    /// Its place among the passes running over that owner, which share what the
    /// runs registered afford tasks ahead, given up as it hands over.
    abreast: Mutex<Option<PassUnderway>>,
    /// The indexed source, once the pass has reached the end.
    done: OnceLock<Arc<dyn ByteRangeSource>>,
    /// What the pass holds and how far it runs ahead.
    sizing: Sizing,
    /// The started line, said by the first read [`Named::says`] allows, once
    /// the run making it is registered.
    started: Mutex<Option<Started>>,
    /// The one download a fetched feed's frontier and tasks read.
    #[cfg(any(feature = "http", test))]
    download: Option<Arc<Download>>,
    /// Told each time a task ahead lands, for a fetched read awaiting one.
    landed: Arc<Notify>,
    /// The thread a pulled pass's every async read runs on.
    kept: Kept,
    /// Every thread a pulled read's job has run on.
    #[cfg(test)]
    served_on: Mutex<std::collections::HashSet<std::thread::ThreadId>>,
}

impl<C: PassCodec> std::ops::Deref for FirstPass<C> {
    type Target = Shared<C>;

    fn deref(&self) -> &Shared<C> {
        &self.shared
    }
}

/// Where a pass started, for its started line.
#[derive(Clone, Copy)]
pub(crate) enum Started {
    Fresh,
    Resumed { checkpoint: usize, plaintext: u64 },
}

/// Where the compressed bytes come from: a stream, such as a local file, pulled
/// through its positioned read on the thread the decode runs on, or a
/// transport fetched through between decode steps
/// (`docs/design/decisions.md`, "D15"), which only the remote source and the
/// tests construct, so `http` or a test build carries it.
pub(crate) enum Feed {
    Pulled {
        stream: Arc<dyn Positioned>,
        /// The owner of the dump the stream is of, which the pass is built over.
        owner: Holdings,
    },
    #[cfg(any(feature = "http", test))]
    Fetched(crate::source::OwnedSource),
}

impl Feed {
    /// The local file at `path`, a dump of its own under an owner made for it
    /// alone.
    pub(crate) fn file(path: &Path) -> Result<Feed> {
        let file = DumpFile::open(path)?;
        let owner = Holdings::of(OpenedDump::of(Arc::new(file.clone())));
        Ok(Feed::Pulled { stream: Arc::new(file), owner })
    }

    /// The owner a pass over it is built over: the dump's, or the transport's,
    /// one dump having one.
    fn owner(&self) -> Holdings {
        match self {
            Feed::Pulled { owner, .. } => owner.clone(),
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(raw) => raw.holdings().clone(),
        }
    }
}

impl<C: PassCodec> FirstPass<C> {
    /// The pass over `pass`, a codec's decodes `placed` from where `started`
    /// says, what it reads called `named`. `end` is where the stream ends,
    /// which `pass` was told too: `None` where nothing states it, as only a
    /// pulled stream's may be.
    ///
    /// **A file's index is the dump's from here on, as far as the pass has
    /// got; an entry's only once the pass has read it whole**, a read stopped
    /// inside one keeping nothing of it (`docs/design/decisions.md`, "D333").
    pub(crate) fn over(
        named: Named,
        feed: Feed,
        end: Option<u64>,
        pass: Pass<C>,
        sizing: Sizing,
        started: Started,
    ) -> FirstPass<C> {
        #[cfg(any(feature = "http", test))]
        let download = match &feed {
            Feed::Pulled { .. } => None,
            Feed::Fetched(raw) => {
                let stored_size = end.expect("a fetched object's length is its probe's");
                Some(Arc::new(Download::new(Arc::clone(raw.source()), sizing.piece, stored_size)))
            }
        };
        #[cfg(not(any(feature = "http", test)))]
        let _ = end;
        let holdings = feed.owner();
        let inner = Arc::new(Mutex::new(pass));
        if named.stream().is_none() {
            let indexing = Arc::clone(&inner);
            holdings.dump().file_pass(move || locked(&indexing).compression_index());
        }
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
            sizing,
            started: Mutex::new(Some(started)),
            #[cfg(any(feature = "http", test))]
            download,
            landed: Arc::new(Notify::new()),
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
            Feed::Fetched(raw) => {
                self.read_fetched(Arc::clone(raw.source()), offset, len, strict).await
            }
        }
    }

    /// Leave the decode behind the frontier where it owes a check, decoding
    /// it to where that check is compared.
    ///
    /// Deficiency register: `deficiency: KD138` — run with no tasks, so on a
    /// fetched gzip pass its lift sets the download's room to two pieces, whatever
    /// a read's lift last set, at every `complete_reads`, which a pass's or a
    /// replay's finish calls, and a preamble-only read's, until the next read: a task handed out under the wider room is refused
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
                        shared.pull(&mut pass, &stream, Job::Leave, None, 0, Some(&runtime))
                    })
                    .await?
                    .map(|_| ())
            }
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(raw) => {
                let _turn = self.turn.lock().await;
                self.run_fetched(Arc::clone(raw.source()), Job::Leave, 0).await.map(|_| ())
            }
        }
    }
}

impl<C: PassCodec> Shared<C> {
    /// Up to `len` bytes at `offset` of a pulled stream, all of them where
    /// `strict`, on the calling thread: the indexed source's once the pass has
    /// handed over, the pass's until then, handing over where the frontier
    /// meets the end. Tasks run ahead of the frontier on `runtime` where there
    /// is one.
    ///
    /// **The pass's lock is the read's turn**, held from its route to its
    /// hand-over, so the frontier goes forward one read at a time whichever
    /// thread each runs on, and no read finds the frontier gone before the
    /// indexed source is there to answer it.
    fn read_pulled(
        &self,
        stream: &Arc<dyn Positioned>,
        offset: u64,
        len: usize,
        strict: bool,
        runtime: Option<&tokio::runtime::Handle>,
    ) -> Result<Bytes> {
        if len == 0 {
            return Ok(Bytes::new());
        }
        if let Some(done) = self.done.get() {
            return delegated_here(done, offset, len, strict);
        }
        let job = Job::Read { offset, len };
        // Taken before the lock: a wait for a slot holds no other read up.
        let out = job.obtain(&self.budget.pool);
        let mut pass = self.lock();
        if let Some(done) = self.done.get() {
            // The buffer too: the indexed source takes its own from the pool
            // this one is charged to, which is a wait on itself where it is
            // held (`docs/design/decisions.md`, "D5").
            drop((pass, out));
            return delegated_here(done, offset, len, strict);
        }
        let tasks = runtime.map_or(0, |_| self.ahead_tasks());
        self.announce(tasks, offset.saturating_add(len as u64));
        let (out, filled, ended) = self.pull(&mut pass, stream, job, out, tasks, runtime)?;
        if ended {
            self.hand_over(&pass)?;
        }
        drop(pass);
        answered(out.expect("a read is answered in a buffer"), filled, len, strict)
    }

    /// `job` over the locked `pass`, its decode pulling its compressed bytes
    /// from `stream`, `tasks` let run ahead of the frontier on `runtime` where
    /// there is one, each on a blocking task of its own: what it filled — the
    /// buffer, how many bytes, and whether the frontier met the file's end. A
    /// frontier waiting for a task ahead waits where it stands, so this
    /// returns only once served.
    fn pull(
        &self,
        pass: &mut Pass<C>,
        stream: &Arc<dyn Positioned>,
        job: Job,
        mut out: Option<PooledBuffer>,
        tasks: usize,
        runtime: Option<&tokio::runtime::Handle>,
    ) -> Result<(Option<PooledBuffer>, usize, bool)> {
        #[cfg(test)]
        self.served_on
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(std::thread::current().id());
        if let Some(runtime) = runtime {
            pass.lift(&Lift {
                reads: Reads::Pulled(Arc::clone(stream)),
                runtime: runtime.clone(),
                tasks,
                landed: Arc::clone(&self.landed),
            });
        }
        let Some(mut leg) = job.route(pass)? else {
            return Ok((None, 0, false));
        };
        let mut filled = 0usize;
        loop {
            let buffer = job.buffer(&mut out, leg);
            let mut parcel = |at| stream.parcel_begins(at);
            let served = pass.serve(leg.route, job.offset(), buffer, &mut filled, &mut parcel)?;
            #[cfg(feature = "introspect")]
            heard_filled(&mut out, filled, &served);
            match served {
                Served::Full => match job.onward(leg) {
                    Some(next) => leg = next,
                    None => return Ok((out, filled, false)),
                },
                Served::Ended => return Ok((out, filled, matches!(leg.route, Route::Frontier))),
                Served::Needs(at) => pass.refill(leg.route, &**stream, at)?,
                Served::Waits => unreachable!("a pulled frontier waits where it stands"),
            }
        }
    }

    /// How many tasks may run ahead of the frontier: its share, among the
    /// passes running over its owner, of the workers the runs registered with
    /// it afford together at a task's charge, but the one the frontier is; none
    /// where none is registered, and no more than there are chunks past the
    /// first.
    pub(crate) fn ahead_tasks(&self) -> usize {
        let together = self.holdings.together();
        let task = WorkerMemory::per_worker(self.charges().1);
        let ahead = self.sizing.chunks - 1;
        let afforded = worker_count(together, task) / self.holdings.passes().max(1);
        afforded.saturating_sub(1).min(usize::try_from(ahead).unwrap_or(usize::MAX))
    }

    /// What the pass holds besides its tasks, and what a task ahead holds: a
    /// fetched file's download adds its pieces to each
    /// ([`Sizing::download_bytes`]), a local file's nothing.
    fn charges(&self) -> (u64, u64) {
        #[cfg(any(feature = "http", test))]
        let download = if self.download.is_some() { self.sizing.download_bytes } else { 0 };
        #[cfg(not(any(feature = "http", test)))]
        let download = 0;
        (self.sizing.pass_bytes + download, self.sizing.task_bytes + download)
    }

    /// Say the pass has started, once, at the first read, `to` where that ends,
    /// that is to say it ([`Named::says`]): the codec, where it resumes from if it does, and
    /// whether its decode runs ahead on `tasks` more workers than the frontier
    /// or serially (`docs/design/decisions.md`, "D64").
    fn announce(&self, tasks: usize, to: u64) {
        if !self.named.says(to) {
            return;
        }
        let Some(started) = self.started.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return;
        };
        let (source, codec, workers) = (self.named.source(), C::CODEC, tasks + 1);
        match (started, tasks) {
            (Started::Fresh, 0) => tracing::info!(
                %source,
                %codec,
                "first pass started, reading serially while it builds the index",
            ),
            (Started::Fresh, _) => tracing::info!(
                %source,
                %codec,
                workers,
                "first pass started, inflating in parallel while it builds the index, its scan \
                 one reader",
            ),
            (Started::Resumed { checkpoint, plaintext }, 0) => tracing::info!(
                %source,
                %codec,
                checkpoint,
                plaintext,
                "first pass started, resuming from a saved checkpoint and reading serially \
                 while it builds the index",
            ),
            (Started::Resumed { checkpoint, plaintext }, _) => tracing::info!(
                %source,
                %codec,
                checkpoint,
                plaintext,
                workers,
                "first pass started, resuming from a saved checkpoint and inflating in \
                 parallel while it builds the index, its scan one reader",
            ),
        }
    }

    /// The codec's pass, locked.
    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, Pass<C>> {
        locked(&self.inner)
    }

    /// A fetched feed's read of up to `len` bytes at `offset`, one read at a
    /// time, handing over where it meets the end.
    #[cfg(any(feature = "http", test))]
    async fn read_fetched(
        &self,
        raw: Arc<dyn ByteRangeSource>,
        offset: u64,
        len: usize,
        strict: bool,
    ) -> Result<Bytes> {
        let turn = self.turn.lock().await;
        if let Some(done) = self.done.get() {
            drop(turn);
            return delegated(done, offset, len, strict).await;
        }
        let tasks = self.ahead_tasks();
        self.announce(tasks, offset.saturating_add(len as u64));
        let (out, filled, ended) = self.run_fetched(raw, Job::Read { offset, len }, tasks).await?;
        let out = out.expect("a read is answered in a buffer");
        if ended {
            self.hand_over(&self.lock())?;
        }
        drop(turn);
        answered(out, filled, len, strict)
    }

    /// `job`, its decode fed bytes fetched through the transport, back on
    /// the runtime for each fetch and each wait for a task ahead: the
    /// frontier's out of the download its tasks read, a read behind it
    /// straight from the transport, the download holding nothing it has
    /// passed.
    #[cfg(any(feature = "http", test))]
    async fn run_fetched(
        &self,
        raw: Arc<dyn ByteRangeSource>,
        job: Job,
        tasks: usize,
    ) -> Result<(Option<PooledBuffer>, usize, bool)> {
        let download = Arc::clone(self.download.as_ref().expect("a fetched feed has its download"));
        let lift = Arc::new(Lift {
            reads: Reads::Fetched(Arc::clone(&download)),
            runtime: tokio::runtime::Handle::current(),
            tasks,
            landed: Arc::clone(&self.landed),
        });
        let mut state: Option<(Option<PooledBuffer>, usize, Leg)> = None;
        let mut supply: Option<(u64, Bytes)> = None;
        loop {
            let (inner, pool) = (Arc::clone(&self.inner), Arc::clone(&self.budget.pool));
            let given = supply.take();
            let carried = state.take();
            let lift = Arc::clone(&lift);
            let stepped = tokio::task::spawn_blocking(move || {
                let mut pass = locked(&inner);
                pass.lift(&lift);
                let (mut out, mut filled, leg) = match carried {
                    Some(carried) => carried,
                    None => {
                        let out = job.obtain(&pool);
                        match job.route(&mut *pass)? {
                            Some(leg) => (out, 0, leg),
                            None => return Ok(None),
                        }
                    }
                };
                if let Some((at, bytes)) = given {
                    pass.supply(leg.route, at, &bytes);
                }
                let buffer = job.buffer(&mut out, leg);
                let served =
                    pass.serve(leg.route, job.offset(), buffer, &mut filled, &mut |_| ())?;
                // The last step's thread, which may not be the first's.
                #[cfg(feature = "introspect")]
                heard_filled(&mut out, filled, &served);
                Ok::<_, Error>(Some((out, filled, leg, served)))
            })
            .await
            .map_err(Error::join)??;
            let Some((out, filled, leg, served)) = stepped else {
                return Ok((None, 0, false));
            };
            match served {
                Served::Full => match job.onward(leg) {
                    Some(next) => state = Some((out, filled, next)),
                    None => return Ok((out, filled, false)),
                },
                Served::Ended => return Ok((out, filled, matches!(leg.route, Route::Frontier))),
                Served::Needs(at) => {
                    let bytes = match leg.route {
                        Route::Frontier => download.read_frontier(at).await?,
                        Route::Behind => {
                            let left = download.stored_size().saturating_sub(at);
                            let want = INPUT_CHUNK.min(left) as usize;
                            raw.read_range(at, want).await?
                        }
                    };
                    supply = Some((at, bytes));
                    state = Some((out, filled, leg));
                }
                Served::Waits => {
                    self.landed.notified().await;
                    state = Some((out, filled, leg));
                }
            }
        }
    }

    /// The pass has reached the end, `pass` holding its complete index: the
    /// indexed source over it, its windows still read out of the pass's store,
    /// which every read, partitioning and index answer is from now on, saying
    /// what the index holds.
    ///
    /// **Built over the pass's owner**, whose budget it draws from as the pass
    /// did, sized for the runs registered, their parks, the read size and the wait as they stand,
    /// so nothing is replayed on it; a cancellation is the transport's, which
    /// the pass told already.
    ///
    /// **A pulled stream's indexed source reads the stream the pass read**, a
    /// local file's descriptor and never its path again, so a file replaced by
    /// rename during the pass is read as the file the pass opened, and the dump's identity, which a run's watch
    /// asks (`pgdt_dump::cache::SourceWatch`), is that of the bytes read.
    fn hand_over(&self, pass: &Pass<C>) -> Result<()> {
        self.kept.retire();
        #[cfg(any(feature = "http", test))]
        if let Some(download) = &self.download {
            download.clear();
        }
        let (index, end) = pass.complete().expect("the frontier reached the end");
        let done: Arc<dyn ByteRangeSource> = match &self.feed {
            Feed::Pulled { stream, .. } => {
                stream.passed();
                Arc::new(CompressedFileSource::with_index_in(
                    Arc::clone(stream),
                    stream.size()?.unwrap_or(end),
                    index,
                    self.named.stream().cloned(),
                    &self.holdings,
                )?)
            }
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(raw) => Arc::new(FetchedCompressedSource::with_index(raw, end, index)?),
        };
        // Where it said it had started, as every file's has by now.
        if self.started.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
            pass.say_complete(self.named.source());
        }
        let _ = self.done.set(done);
        self.abreast.lock().unwrap_or_else(|e| e.into_inner()).take();
        Ok(())
    }

    /// The kept thread a local file's async reads run on.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> &Kept {
        &self.kept
    }

    /// Told each time a task ahead lands.
    #[cfg(test)]
    pub(crate) fn landed(&self) -> &Notify {
        &self.landed
    }

    /// Every thread a pulled read's job has run on.
    #[cfg(test)]
    pub(crate) fn served_on(&self) -> std::collections::HashSet<std::thread::ThreadId> {
        self.served_on.lock().unwrap().clone()
    }
}

/// `pass`, locked.
fn locked<C: PassCodec>(pass: &Mutex<Pass<C>>) -> std::sync::MutexGuard<'_, Pass<C>> {
    pass.lock().unwrap_or_else(|e| e.into_inner())
}

/// A read's buffer filled to `filled` where `served` answers it, which an
/// instrumented binary hears as a decode on the thread serving it
/// (`pgdt_core::instrument`'s placement).
#[cfg(feature = "introspect")]
fn heard_filled(out: &mut Option<PooledBuffer>, filled: usize, served: &Served) {
    if matches!(served, Served::Full | Served::Ended)
        && let Some(out) = out.as_mut()
    {
        out.wrote(filled, pgdt_core::internal::Wrote::Decode);
    }
}

/// What a run over the pass does: answer a read, or leave the decode behind
/// the frontier.
#[derive(Clone, Copy)]
enum Job {
    Read { offset: u64, len: usize },
    Leave,
}

impl Job {
    /// The buffer a read is answered in.
    fn obtain(self, pool: &Arc<BufferPool>) -> Option<PooledBuffer> {
        match self {
            Job::Read { len, .. } => Some(pool.obtain(len)),
            Job::Leave => None,
        }
    }

    /// The decode the job is routed to first, and how much of it that decode
    /// serves, or none where there is nothing to do.
    fn route<C: PassCodec>(self, pass: &mut Pass<C>) -> Result<Option<Leg>> {
        Ok(match self {
            Job::Read { offset, len } => {
                let route = pass.route(offset)?;
                let until = match route {
                    Route::Frontier => len,
                    Route::Behind => {
                        let behind = pass.frontier_position()?.saturating_sub(offset);
                        len.min(usize::try_from(behind).unwrap_or(usize::MAX))
                    }
                };
                Some(Leg { route, until })
            }
            Job::Leave => pass.leave().then_some(Leg { route: Route::Behind, until: 0 }),
        })
    }

    /// The leg serving the rest of a read once `leg` has filled its part:
    /// the frontier's, where the decode behind it stopped where it stands.
    fn onward(self, leg: Leg) -> Option<Leg> {
        match self {
            Job::Read { len, .. } if leg.until < len => {
                Some(Leg { route: Route::Frontier, until: len })
            }
            _ => None,
        }
    }

    fn offset(self) -> u64 {
        match self {
            Job::Read { offset, .. } => offset,
            Job::Leave => 0,
        }
    }

    /// Where the job's plaintext goes: the read's buffer as far as `leg`
    /// serves it, or nowhere.
    fn buffer(self, out: &mut Option<PooledBuffer>, leg: Leg) -> &mut [u8] {
        match (self, out) {
            (Job::Read { .. }, Some(out)) => &mut out.as_mut()[..leg.until],
            _ => &mut [],
        }
    }
}

/// The decode serving a read, and how far into the read it serves.
///
/// **A read begun behind the frontier and running past it is the decode
/// behind's to where the frontier stands, and the frontier's from there**, so
/// each byte past the frontier is decoded once, where the index is built, and
/// a read meeting the file's end hands over.
#[derive(Clone, Copy)]
struct Leg {
    route: Route,
    /// The read's bytes this leg fills to: the read's length, or where the
    /// frontier stands.
    until: usize,
}

/// `len` bytes at `offset` from the indexed source, strictly or up to its end.
async fn delegated(
    done: &Arc<dyn ByteRangeSource>,
    offset: u64,
    len: usize,
    strict: bool,
) -> Result<Bytes> {
    if strict { done.read_range(offset, len).await } else { done.read_at_most(offset, len).await }
}

/// A read's answer, `filled` of `len` bytes in `out`: short refused where it
/// is `strict`, as only the file's end makes it.
fn answered(out: PooledBuffer, filled: usize, len: usize, strict: bool) -> Result<Bytes> {
    if strict && filled < len {
        return Err(short_read());
    }
    Ok(Bytes::from_owner(out).slice(..filled))
}

/// `len` bytes at `offset` from the indexed source, strictly or up to its end,
/// on the calling thread.
fn delegated_here(
    done: &Arc<dyn ByteRangeSource>,
    offset: u64,
    len: usize,
    strict: bool,
) -> Result<Bytes> {
    let read =
        done.blocking_read().expect("a local file's indexed source reads on the caller's thread");
    if strict { read.read_range(offset, len) } else { read.read_at_most(offset, len) }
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

    /// The indexed source's, once the pass has handed over to it: the pass itself
    /// keeps no parcel, and no piece is cut of its file before.
    fn holding(self: Arc<Self>, hold: &Arc<ParcelHold>) -> Arc<dyn BlockingRead> {
        match self.shared.done.get().and_then(|done| done.blocking_read()) {
            Some(read) => read.holding(hold),
            None => self,
        }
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

    /// **A local file's from the first read**, the frontier's job on the
    /// calling thread until the pass reaches the end and the indexed source's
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

    /// Open at the frontier until the pass reaches the end, or at nothing
    /// once it has failed, the indexed source's exact extent from the end on. A zstd frame stating its content
    /// size answers no sooner: nothing short of the pass says no frame
    /// follows it.
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move {
            if let Some(done) = self.done.get() {
                return done.extent().await;
            }
            Ok(self.lock().extent())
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

    /// The indexed source's, once the pass has handed over to it: no fold cuts
    /// the file before.
    fn hint_folded(&self, through: Option<u64>) {
        self.done.get().into_iter().for_each(|done| done.hint_folded(through));
    }

    /// One partition until the end: nothing cuts a file whose extent is open.
    ///
    /// Deficiency register: `deficiency: KD157` — its cost is a forward
    /// decode and the skip scratch ([`Sizing::reader_bytes`]), where a pass
    /// read behind its frontier, as a cold query's replay reads it, holds two
    /// decodes and the scratch ([`Sizing::pass_bytes`]), so a budget between
    /// the two is not told it is below one reader's floor. **(c) unowned**;
    /// promoted by a reading of a cold `.gz`, `.lz4` or `.zst` query's resident under
    /// a tight `--memory`.
    fn partitions(&self, range: Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        match self.done.get() {
            Some(done) => done.partitions(range, chunk, budget),
            None => Partitioning::single(self.sizing.reader_bytes),
        }
    }

    fn parcel_decode_bytes(&self, chunk: usize) -> Option<u64> {
        self.done.get().and_then(|done| done.parcel_decode_bytes(chunk))
    }

    /// On a local file, the cores this process was given, no more of them
    /// than the physical cores its affinity allows, capped at the file's
    /// chunk count: the scan is one partition whatever this says, and every
    /// worker past the frontier runs a chunk ahead of it. A fetched one, one,
    /// as the fetched source answers: its tasks run only under a stated
    /// count, each reading the one download its frontier reads
    /// (`docs/design/decisions.md`, "D2"). The indexed source's, once the
    /// pass has handed over to it.
    fn default_workers(&self) -> Recommendation {
        if let Some(done) = self.done.get() {
            return done.default_workers();
        }
        match &self.feed {
            Feed::Pulled { .. } => Recommendation::Workers(cores::passing(self.sizing.chunks)),
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(_) => Recommendation::Workers(1),
        }
    }

    /// The whole pass — its decodes and the skip scratch, its windows being
    /// on disk — a worker on a file of one chunk. On a file of more than one,
    /// where a task can run at all, every worker the larger of that and a
    /// task's charge, what one holds running and waiting for the frontier,
    /// the pass's own inside the first's. A fetched file's download adds its
    /// pieces to every worker ([`Sizing::download_bytes`]). The frontier's
    /// decode alone is the one no floor shrinks ([`Sizing::decoder_bytes`];
    /// `docs/design/decisions.md`, "D288").
    ///
    /// Deficiency register: `deficiency: KD235` — a file of one chunk, as
    /// every zstd and lz4 file is, bills each worker a stated count names the
    /// whole pass though one serial pass runs and nothing decodes beside it:
    /// at `N` workers, `N - 1` passes nothing holds, and after the hand-over a
    /// reader holds one decode of the two its worker was billed. At a `long`
    /// frame's window the over-bill decides how many readers an allowance
    /// admits. **(b) owned by P51**.
    fn default_worker_memory(&self, chunk: usize) -> Option<WorkerMemory> {
        if let Some(done) = self.done.get() {
            return done.default_worker_memory(chunk);
        }
        let (pass, task) = self.charges();
        let ahead = self.sizing.chunks > 1;
        let per_worker = if ahead { pass.max(task) } else { pass };
        Some(WorkerMemory::per_worker(per_worker).decoding(self.sizing.decoder_bytes))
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
