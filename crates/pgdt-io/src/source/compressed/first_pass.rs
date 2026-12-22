//! The first pass over a compressed file with no complete index, whatever its
//! codec: a source reading the file forward from its start — or from the last
//! checkpoint an interrupted pass saved — building the index as it goes, and
//! handing over to the indexed source once it reaches the end.
//!
//! **The shell is codec-neutral; the decodes are the codec's**
//! ([`CodecPass`]). What every codec's pass shares is here: the read handed
//! to the indexed source once there is one and to the pass until then, the
//! hints replayed on the indexed source at the hand-over, the one download a
//! fetched file's frontier and tasks read (`download.rs`), the provider
//! reading the windows it stored (`window/store.rs`) beside a resumed index's
//! (`windows.rs`), and the kept thread a local file's async
//! reads run on. What a codec's pass decides — where a checkpoint lies, what
//! it carries, which decode serves a read and what runs ahead of the frontier
//! — is its adapter's.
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
//! **Announced where its first read begins and where it completes**, on the
//! status channel as the `.xz` walk is: the source says why its scan is one
//! reader and whether its decode runs ahead of it, the arrangement reading
//! only its advice (`docs/design/decisions.md`, "D64").

use std::future::Future;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use bytes::Bytes;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use pgdt_core::{Error, Result};

use crate::cores::physical_cores;
use crate::kept::Kept;
use crate::ledger::RunFloor;
use crate::parallelism::{WorkerMemory, worker_count};
use crate::partition::Partitioning;
use crate::source::pool::{BufferPool, POOL_DEPTH, PooledBuffer};
use crate::source::runs::Runs;
use crate::source::{
    BlockingRead, ByteRangeSource, Extent, ReadingRun, Recommendation, RemoteIdentity, WaitPolicy,
};

#[cfg(any(feature = "http", test))]
use super::FetchedCompressedSource;
use super::{CompressedFileSource, CompressionIndex, DumpFile, short_read};

mod codec_pass;
#[cfg(any(feature = "http", test))]
mod download;
pub(super) mod serial;
mod windows;

pub(crate) use self::codec_pass::{CodecPass, Lift, Reads, Route, Served, Sizing};
#[cfg(any(feature = "http", test))]
pub(crate) use self::download::Download;
pub(crate) use self::windows::PassWindows;

/// A compressed file read by its first pass ([`open`](crate::open)'s source
/// for one neither a cache nor its own structure indexes), building its index as a forward decode
/// reaches each checkpoint.
///
/// **One forward pass at the frontier**, behind a lock and taken one read
/// at a time, so the checkpoints are placed in file order whoever reads,
/// whichever of the caller's threads decoded the chunks it takes; a read
/// behind it is the codec's to serve ([`CodecPass::route`]) as far as the
/// frontier stands, and the frontier's past it ([`Leg`]).
///
/// **A local file's reads have one body**, run on the calling thread by the
/// synchronous read it hands a reader with a thread of its own, and on the
/// pass's kept thread by its async read ([`Shared::read_pulled`];
/// `docs/design/decisions.md`, "D126", "D280").
pub(crate) struct FirstPass<P: CodecPass> {
    shared: Arc<Shared<P>>,
}

/// What a [`FirstPass`] holds, shared with the synchronous read it hands out
/// and reached through it, its fields private to the pass.
pub(crate) struct Shared<P: CodecPass> {
    feed: Feed,
    /// What the pass's status lines name the file by: its origin as a message
    /// to the user names it.
    named: String,
    /// The compressed file's length, as the open's probe found it.
    stored_size: u64,
    /// The codec's decodes and the index as far as they have got, locked for
    /// a pulled read whole, its hand-over included, a fetched read's decode
    /// steps and hand-over, a floor heard, the decode behind left as a run's reads
    /// complete, or a snapshot, never across an `await`.
    inner: Arc<Mutex<P>>,
    /// Serialises a fetched feed's reads: the frontier goes forward only, and
    /// the feed releases `inner` while it waits for bytes.
    #[cfg(any(feature = "http", test))]
    turn: tokio::sync::Mutex<()>,
    /// The plaintext buffers a read is answered in.
    pool: Arc<BufferPool>,
    /// The indexed source, once the pass has reached the end.
    done: OnceLock<Arc<dyn ByteRangeSource>>,
    /// What callers announced, replayed on the indexed source when it is
    /// built.
    hints: Mutex<Hints>,
    /// What the pass holds and how far it runs ahead.
    sizing: Sizing,
    /// The started line, said by the first read, once the run making it is
    /// registered.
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

impl<P: CodecPass> std::ops::Deref for FirstPass<P> {
    type Target = Shared<P>;

    fn deref(&self) -> &Shared<P> {
        &self.shared
    }
}

/// Where a pass started, for its started line.
#[derive(Clone, Copy)]
pub(crate) enum Started {
    Fresh,
    Resumed { checkpoint: usize, plaintext: u64 },
}

/// Where the compressed bytes come from: a local file, pulled on the thread
/// the decode runs on, or a transport fetched through between
/// decode steps (`docs/design/decisions.md`, "D15"), which only the remote
/// source and the tests construct, so `http` or a test build carries it.
pub(crate) enum Feed {
    File(Arc<DumpFile>),
    #[cfg(any(feature = "http", test))]
    Fetched(Arc<dyn ByteRangeSource>),
}

impl Feed {
    /// The local file at `path`.
    pub(crate) fn file(path: &Path) -> Result<Feed> {
        Ok(Feed::File(Arc::new(DumpFile::open(path)?)))
    }
}

impl<P: CodecPass> FirstPass<P> {
    /// The pass over `pass`, a codec's decodes `placed` from where `started`
    /// says, its status lines naming the file `named` — its origin as a
    /// message to the user names it, a `String` because naming
    /// `source::origin` here closes a module cycle through the openers.
    pub(crate) fn over(
        named: String,
        feed: Feed,
        stored_size: u64,
        pass: P,
        sizing: Sizing,
        started: Started,
    ) -> FirstPass<P> {
        #[cfg(any(feature = "http", test))]
        let download = match &feed {
            Feed::File(_) => None,
            Feed::Fetched(raw) => {
                Some(Arc::new(Download::new(Arc::clone(raw), sizing.piece, stored_size)))
            }
        };
        let shared = Shared {
            feed,
            named,
            stored_size,
            inner: Arc::new(Mutex::new(pass)),
            #[cfg(any(feature = "http", test))]
            turn: tokio::sync::Mutex::new(()),
            pool: BufferPool::chunks(),
            done: OnceLock::new(),
            hints: Mutex::new(Hints::default()),
            sizing,
            started: Mutex::new(Some(started)),
            #[cfg(any(feature = "http", test))]
            download,
            landed: Arc::new(Notify::new()),
            kept: Kept::new(P::KEPT),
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
            Feed::File(file) => {
                let (shared, file) = (Arc::clone(&self.shared), Arc::clone(file));
                let runtime = tokio::runtime::Handle::current();
                self.kept
                    .run(move || shared.read_pulled(&file, offset, len, strict, Some(&runtime)))
                    .await?
            }
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(raw) => self.read_fetched(Arc::clone(raw), offset, len, strict).await,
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
            Feed::File(file) => {
                let (shared, file) = (Arc::clone(&self.shared), Arc::clone(file));
                let runtime = tokio::runtime::Handle::current();
                self.kept
                    .run(move || {
                        let mut pass = shared.lock();
                        shared.pull(&mut pass, &file, Job::Leave, None, 0, Some(&runtime))
                    })
                    .await?
                    .map(|_| ())
            }
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(raw) => {
                let _turn = self.turn.lock().await;
                self.run_fetched(Arc::clone(raw), Job::Leave, 0).await.map(|_| ())
            }
        }
    }
}

impl<P: CodecPass> Shared<P> {
    /// Up to `len` bytes at `offset` of a local file, all of them where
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
        file: &Arc<DumpFile>,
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
        let out = job.obtain(&self.pool);
        let mut pass = self.lock();
        if let Some(done) = self.done.get() {
            drop(pass);
            return delegated_here(done, offset, len, strict);
        }
        let tasks = runtime.map_or(0, |_| self.ahead_tasks());
        self.announce(tasks);
        let (out, filled, ended) = self.pull(&mut pass, file, job, out, tasks, runtime)?;
        if ended {
            self.hand_over(&pass)?;
        }
        drop(pass);
        answered(out.expect("a read is answered in a buffer"), filled, len, strict)
    }

    /// `job` over the locked `pass`, its decode pulling its compressed bytes
    /// from `file`, `tasks` let run ahead of the frontier on `runtime` where
    /// there is one, each on a blocking task of its own: what it filled — the
    /// buffer, how many bytes, and whether the frontier met the file's end. A
    /// frontier waiting for a task ahead waits where it stands, so this
    /// returns only once served.
    fn pull(
        &self,
        pass: &mut P,
        file: &Arc<DumpFile>,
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
                reads: Reads::File(Arc::clone(file)),
                stored_size: self.stored_size,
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
            let served =
                pass.serve(leg.route, job.offset(), buffer, &mut filled, self.stored_size)?;
            #[cfg(feature = "introspect")]
            heard_filled(&mut out, filled, &served);
            match served {
                Served::Full => match job.onward(leg) {
                    Some(next) => leg = next,
                    None => return Ok((out, filled, false)),
                },
                Served::Ended => return Ok((out, filled, matches!(leg.route, Route::Frontier))),
                Served::Needs(at) => {
                    pass.refill_from_file(leg.route, file, at, self.stored_size)?
                }
                Served::Waits => unreachable!("a pulled frontier waits where it stands"),
            }
        }
    }

    /// How many tasks may run ahead of the frontier: every worker the runs
    /// reading together afford at a task's charge but the one the frontier
    /// is, none where none is registered, and no more than there are chunks
    /// past the first.
    pub(crate) fn ahead_tasks(&self) -> usize {
        let together = self.hints.lock().unwrap_or_else(|e| e.into_inner()).runs.together();
        let task = WorkerMemory::per_worker(self.charges().1);
        let ahead = self.sizing.chunks - 1;
        let afforded = worker_count(together, task).saturating_sub(1);
        afforded.min(usize::try_from(ahead).unwrap_or(usize::MAX))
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

    /// Say the pass has started, once, at its first read: the codec, where it
    /// resumes from if it does, and whether its decode runs ahead on `tasks`
    /// more workers than the frontier or serially (`docs/design/decisions.md`,
    /// "D64").
    fn announce(&self, tasks: usize) {
        let Some(started) = self.started.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return;
        };
        let (source, codec, workers) = (&self.named, P::CODEC, tasks + 1);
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
    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, P> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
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
        self.announce(tasks);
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
        let stored_size = self.stored_size;
        let download = Arc::clone(self.download.as_ref().expect("a fetched feed has its download"));
        let lift = Arc::new(Lift {
            reads: Reads::Fetched(Arc::clone(&download)),
            stored_size,
            runtime: tokio::runtime::Handle::current(),
            tasks,
            landed: Arc::clone(&self.landed),
        });
        let mut state: Option<(Option<PooledBuffer>, usize, Leg)> = None;
        let mut supply: Option<(u64, Bytes)> = None;
        loop {
            let (inner, pool) = (Arc::clone(&self.inner), Arc::clone(&self.pool));
            let given = supply.take();
            let carried = state.take();
            let lift = Arc::clone(&lift);
            let stepped = tokio::task::spawn_blocking(move || {
                let mut pass = inner.lock().unwrap_or_else(|e| e.into_inner());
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
                let served = pass.serve(
                    leg.route,
                    job.offset(),
                    job.buffer(&mut out, leg),
                    &mut filled,
                    stored_size,
                )?;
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
                            let want = P::INPUT_CHUNK.min(stored_size.saturating_sub(at)) as usize;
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
    /// which every read, partitioning and index answer is from now on — the
    /// identity answers staying the feed's — with what callers announced
    /// replayed on it, saying what the index holds.
    ///
    /// Deficiency register: `deficiency: KD250` — a local file is opened again
    /// here by its path, where the watch goes on asking the pass's descriptor
    /// (`pgdt_dump::cache::SourceWatch`). So one replaced by rename during the
    /// pass is read from here on as the new file through the old one's index:
    /// refused as damaged where a check or a length disagrees, and never as a
    /// source that changed. Handing over the pass's own open file closes it.
    /// **(c) unowned**; promoted by the next change to this hand-over, or a user
    /// replacing a dump under a running query.
    fn hand_over(&self, pass: &P) -> Result<()> {
        self.kept.retire();
        #[cfg(any(feature = "http", test))]
        if let Some(download) = &self.download {
            download.clear();
        }
        let index = pass.complete().expect("the frontier reached the end");
        let done: Arc<dyn ByteRangeSource> = match &self.feed {
            Feed::File(file) => Arc::new(CompressedFileSource::with_index(file.path(), index)?),
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(raw) => Arc::new(FetchedCompressedSource::with_index(
                Arc::clone(raw),
                self.stored_size,
                index,
            )?),
        };
        pass.say_complete(&self.named);
        let hints = self.hints.lock().unwrap_or_else(|e| e.into_inner());
        hints.replay(&*done);
        // Set under the hints' lock, so a hint arriving now is replayed or
        // forwarded, never neither.
        let _ = self.done.set(done);
        Ok(())
    }

    /// The raw transport, for what this source answers by it.
    fn fetched(&self) -> Option<&Arc<dyn ByteRangeSource>> {
        match &self.feed {
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(raw) => Some(raw),
            Feed::File(_) => None,
        }
    }

    /// Record a hint and forward it where it goes now: to the indexed source
    /// once there is one.
    fn hint(&self, record: impl FnOnce(&mut Hints), forward: impl FnOnce(&dyn ByteRangeSource)) {
        let mut hints = self.hints.lock().unwrap_or_else(|e| e.into_inner());
        record(&mut hints);
        if let Some(done) = self.done.get() {
            forward(&**done);
        }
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
    fn route(self, pass: &mut impl CodecPass) -> Result<Option<Leg>> {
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

/// A local file's first pass, read on the calling thread
/// ([`ByteRangeSource::blocking_read`]).
struct PassRead<P: CodecPass> {
    shared: Arc<Shared<P>>,
    file: Arc<DumpFile>,
    /// The runtime a lift of a gzip pass's tasks is handed: the one the read
    /// was asked for on, if any. The tasks run on the first lift's with any
    /// (`deflate/first_pass/ahead.rs`).
    runtime: Option<tokio::runtime::Handle>,
}

impl<P: CodecPass> BlockingRead for PassRead<P> {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        self.shared.read_pulled(&self.file, offset, len, true, self.runtime.as_ref())
    }

    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        self.shared.read_pulled(&self.file, offset, len, false, self.runtime.as_ref())
    }
}

/// What callers have announced, replayed on the indexed source when the pass
/// hands over to it.
#[derive(Default)]
struct Hints {
    read_size: Option<usize>,
    /// The runs reading now, each registered with the indexed source as many
    /// times as here.
    runs: Runs,
    wait: Option<WaitPolicy>,
    cancel: Option<CancellationToken>,
    in_flight: Option<bool>,
    /// The readers parked now, each announced to the indexed source as one
    /// park.
    parked: usize,
}

impl Hints {
    fn replay(&self, done: &dyn ByteRangeSource) {
        if let Some(len) = self.read_size {
            done.hint_read_size(len);
        }
        self.runs.replay(done);
        if let Some(policy) = self.wait {
            done.hint_wait_policy(policy);
        }
        if let Some(cancel) = &self.cancel {
            done.hint_cancellation(cancel.clone());
        }
        if let Some(binds) = self.in_flight {
            done.hint_in_flight_identity(binds);
        }
        (0..self.parked).for_each(|_| done.hint_parked(true));
    }
}

/// Its pools are its own until they are an opened dump's owner's.
impl<P: CodecPass + 'static> crate::Ownerless for FirstPass<P> {}

impl<P: CodecPass> ByteRangeSource for FirstPass<P> {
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
            Feed::File(file) => Some(Arc::new(PassRead {
                shared: Arc::clone(&self.shared),
                file: Arc::clone(file),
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

    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        Box::pin(async move {
            match &self.feed {
                #[cfg(any(feature = "http", test))]
                Feed::Fetched(raw) => raw.modified().await,
                Feed::File(file) => {
                    let file = Arc::clone(file);
                    let mtime = tokio::task::spawn_blocking(move || file.modified())
                        .await
                        .map_err(Error::join)??;
                    Ok(Some(mtime))
                }
            }
        })
    }

    /// The compressed file's own length, live: a `stat` on the file, or the
    /// transport's answer (`docs/design/decisions.md`, "D21").
    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        Box::pin(async move {
            match &self.feed {
                #[cfg(any(feature = "http", test))]
                Feed::Fetched(raw) => raw.stored_size().await,
                Feed::File(file) => {
                    let file = Arc::clone(file);
                    tokio::task::spawn_blocking(move || file.metadata().map(|m| m.len()))
                        .await
                        .map_err(Error::join)?
                }
            }
        })
    }

    fn hint_read_size(&self, len: usize) {
        self.pool.hint(len);
        self.hint(|hints| hints.read_size = Some(len), |done| done.hint_read_size(len));
    }

    fn hint_run(&self, run: ReadingRun, reading: bool) {
        self.hint(
            |hints| {
                if hints.runs.hear(run, reading) {
                    self.pool.set_limits(hints.runs.bytes(), POOL_DEPTH);
                }
            },
            |done| done.hint_run(run, reading),
        );
    }

    /// **The codec's pass hears it, and the indexed source never does**: once
    /// the pass has ended, every decode is charged its widest at open.
    fn hint_floor(&self, floor: Option<RunFloor>) {
        self.lock().bound(floor);
    }

    fn hint_wait_policy(&self, policy: WaitPolicy) {
        self.pool.set_policy(policy);
        self.hint(|hints| hints.wait = Some(policy), |done| done.hint_wait_policy(policy));
    }

    /// **The pass's own pool keeps its depth**, which no reader count sizes;
    /// the count is kept for the indexed source, whose parcel pool's depth
    /// follows it.
    fn hint_parked(&self, parked: bool) {
        self.hint(
            |hints| match parked {
                true => hints.parked += 1,
                false => hints.parked = hints.parked.saturating_sub(1),
            },
            |done| done.hint_parked(parked),
        );
    }

    fn hint_cancellation(&self, cancel: CancellationToken) {
        if let Some(raw) = self.fetched() {
            raw.hint_cancellation(cancel.clone());
        }
        let forwarded = cancel.clone();
        self.hint(|hints| hints.cancel = Some(cancel), |done| done.hint_cancellation(forwarded));
    }

    fn remote_identity(&self) -> Option<RemoteIdentity> {
        self.fetched().and_then(|raw| raw.remote_identity())
    }

    fn hint_in_flight_identity(&self, binds: bool) {
        if let Some(raw) = self.fetched() {
            raw.hint_in_flight_identity(binds);
        }
        self.hint(
            |hints| hints.in_flight = Some(binds),
            |done| done.hint_in_flight_identity(binds),
        );
    }

    fn in_flight_unchecked(&self) -> Option<String> {
        self.fetched().and_then(|raw| raw.in_flight_unchecked())
    }

    /// The index as far as the pass has got — its last pallet open until the
    /// end — which a save persists and a later pass resumes from.
    ///
    /// Deficiency register: `deficiency: KD156` — a pass stopped by its
    /// window store refusing a window's write answers the index holding that window's
    /// checkpoint, which the pass placed before handing it out (each codec's
    /// `Pass::serve_frontier`'s `stopped`) — but a gzip pass resumed and
    /// placing none since, which answers the index it resumed over — so a save of it
    /// refuses at that checkpoint's window, and a pass resumed from it would.
    /// `pgdt` saves nothing after the failure; a library caller saving or
    /// resuming does. **(c) unowned**; promoted by a caller that saves after a
    /// failed read. Closed by each codec's pass withdrawing such a checkpoint
    /// (`Forward::withdraw`), as it withdraws one its budget refuses.
    fn compression_index(&self) -> Option<CompressionIndex> {
        match self.done.get() {
            Some(done) => done.compression_index(),
            None => Some(self.lock().compression_index()),
        }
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
            Feed::File(_) => {
                let cores = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
                let cores = physical_cores().map_or(cores, |physical| cores.min(physical));
                let chunks = self.sizing.chunks;
                Recommendation::Workers(cores.min(usize::try_from(chunks).unwrap_or(usize::MAX)))
            }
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
    /// admits. **(c) unowned**; promoted by a phase
    /// reworking how a serial pass is charged.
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
