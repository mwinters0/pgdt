//! The first pass over a gzip file with no complete index: a source reading
//! the file forward from its start — or from the last checkpoint an
//! interrupted pass saved — building the index as it goes, and handing over
//! to the indexed source once it reaches the end.
//!
//! **The index is the first full pass's by-product**
//! (`docs/design/decisions.md`, "D128"): a single
//! member states nothing about its own interior, so the scan that maps the
//! file is the decode that finds its checkpoints, placed by `pgdt_gzip_seek`'s rule
//! at [`CHECKPOINT_SPACING`] — a function of the file alone, so a pass
//! resumed from a saved index builds the one an uninterrupted pass builds.
//! A fetched BGZF file is read here too, the rule coalescing its members as
//! the local arm's walk does (`docs/design/decisions.md`, "D116").
//!
//! **One partition until the end, then the indexed source.** The extent is
//! open until a read meets the file's end, so nothing cuts the file and one
//! forward pass serves the scan — `pgdt_gzip_seek`'s parallel pass, which runs chunks
//! of the file ahead of it on as many of the caller's threads as its
//! parallelism allows, lifting the inflate but not the scan (`ahead.rs`), a
//! fetched file's tasks and frontier reading one download of it
//! (`download.rs`); at the end the complete index, its windows in the
//! pass's spill file, opens the source a later run opens from its cache
//! ([`CompressedFileSource`],
//! [`FetchedCompressedSource`](crate::FetchedCompressedSource)), and every
//! read, partitioning and worker recommendation is that source's from then on
//! — so a cold `query`'s replay planned once the pass has ended reads units,
//! one planned before with one reader (`docs/design/decisions.md`, "D19").
//!
//! **No window is resident**: each is written as it is placed to a file the
//! run alone holds, in the directory `open`'s caller names
//! (`docs/design/decisions.md`, "D115").
//!
//! **Announced where its first read begins and where it completes**, on the
//! status channel as the `.xz` walk is: the source says why its scan is one
//! reader and whether its inflate runs ahead of it, the arrangement reading
//! only its advice (`docs/design/decisions.md`, "D64").

use std::future::Future;
use std::num::{NonZeroU64, NonZeroUsize};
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
use crate::parallelism::{Parallelism, WorkerMemory, worker_count};
use crate::partition::Partitioning;
use crate::source::pool::{BufferPool, POOL_DEPTH, PooledBuffer, budget_bytes};
use crate::source::{
    BlockingRead, ByteRangeSource, Extent, Recommendation, RemoteIdentity, WaitPolicy,
};

#[cfg(any(feature = "http", test))]
use super::super::FetchedCompressedSource;
use super::super::{CompressedFileSource, CompressionIndex, DumpFile, short_read};
use super::{CHECKPOINT_SPACING, GZIP, GzipIndex, INPUT_CHUNK, WindowProvider, gzip_error};

mod ahead;
#[cfg(any(feature = "http", test))]
mod download;
mod inflating;
mod pass;
mod spill;

use self::ahead::{Chunking, Frontier, Lift, Reads};
#[cfg(any(feature = "http", test))]
use self::download::Download;
use self::inflating::Inflating;
#[cfg(all(feature = "introspect", any(feature = "http", test)))]
use self::pass::heard_filled;
use self::pass::{Job, Pass, SKIP_SCRATCH};
#[cfg(any(feature = "http", test))]
use self::pass::{Route, Served};
use self::spill::PassWindows;

/// What one forward decode of the pass holds besides the plaintext it hands
/// out: the inflater and its window, the window copy a checkpoint is read out
/// of, and the compressed input chunk.
///
/// Deficiency register: `deficiency: KD152` — a fetched frontier's input is
/// the rest of the download's piece it stands in ([`Download::read_frontier`]),
/// up to a chunk, where this charges `INPUT_CHUNK`: a fetched first pass holds
/// up to a chunk less an input chunk that no term names, the download's own
/// term billing the piece and not this copy of it. **(c) unowned**; promoted
/// by a reading of a fetched first pass's resident.
const DECODE_BYTES: u64 =
    pgdt_gzip_seek::DECODER_BYTES + pgdt_gzip_seek::WINDOW_SIZE as u64 + INPUT_CHUNK;

/// What the pass holds besides the plaintext it hands out: its two decodes —
/// the frontier and one behind it, a forward decode at most — and the scratch
/// a read skipping to its first wanted byte decodes into.
const PASS_BYTES: u64 = 2 * DECODE_BYTES + SKIP_SCRATCH as u64;

/// A gzip file read by its first pass ([`open`](crate::open)'s source for one
/// no cache has indexed), building its index as a forward decode reaches each
/// checkpoint.
///
/// **One forward pass at the frontier**, behind a lock and taken one read
/// at a time, so the checkpoints are placed in file order whoever reads,
/// whichever of the caller's threads decoded the chunks it takes; a
/// read behind it begins a second decode at the last checkpoint at or before
/// its first byte, kept across reads so a scan behind the frontier continues
/// rather than restarting.
///
/// **What the frontier hands out is checked at the member's end**, as every
/// byte of a single member is: its trailer is the only check the file carries,
/// the units' own CRC-32s being recorded from the plaintext this pass decodes.
/// A pass stopped short of it has compared nothing, and a later pass resumed
/// from its index compares the member's trailer against those recorded values
/// combined, so a corrupted prefix is still refused at the end. **A read
/// behind the frontier inside a closed unit is compared against that unit's
/// recorded CRC-32** as the decode leaves the unit, or as the run's reads
/// complete ([`ByteRangeSource::complete_reads`]); one inside the open unit
/// decodes the frontier's own bytes and is the frontier's to check, and is
/// left once the frontier closes that unit, the next read there decoding the
/// closed unit.
///
/// **A local file's reads have one body**, run on the calling thread by the
/// synchronous read it hands a reader with a thread of its own, and on the
/// pass's kept thread by its async read ([`Shared::read_pulled`];
/// `docs/design/decisions.md`, "D126", "D280").
pub(crate) struct FirstPass {
    shared: Arc<Shared>,
}

/// What a [`FirstPass`] holds, shared with the synchronous read it hands out
/// and reached through it, every field and method private to the pass.
pub(crate) struct Shared {
    feed: Feed,
    /// What the pass's status lines name the file by: its origin as a message
    /// to the user names it.
    named: String,
    /// The compressed file's length, as the open's probe found it.
    stored_size: u64,
    /// The decodes and the index as far as they have got, locked for
    /// a pulled read whole, its hand-over included, a fetched read's decode
    /// steps, or a snapshot, never across an `await`.
    inner: Arc<Mutex<Pass>>,
    /// Serialises a fetched feed's reads: the frontier goes forward only, and
    /// the feed releases `inner` while it waits for bytes.
    #[cfg(any(feature = "http", test))]
    turn: tokio::sync::Mutex<()>,
    /// Every window the pass has placed, in its spill file, and the provider a
    /// saved index reads them through.
    windows: Arc<PassWindows>,
    /// The plaintext buffers a read is answered in.
    pool: Arc<BufferPool>,
    /// The indexed source, once the pass has reached the end.
    done: OnceLock<Arc<dyn ByteRangeSource>>,
    /// What callers announced, replayed on the indexed source when it is
    /// built.
    hints: Mutex<Hints>,
    /// How the file is cut into chunks for the tasks run ahead of the
    /// frontier.
    chunking: Chunking,
    /// The started line, said by the first read, once the parallelism it
    /// runs under is announced.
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

impl std::ops::Deref for FirstPass {
    type Target = Shared;

    fn deref(&self) -> &Shared {
        &self.shared
    }
}

/// Where a pass started, for its started line.
#[derive(Clone, Copy)]
enum Started {
    Fresh,
    Resumed { checkpoint: usize, plaintext: u64 },
}

/// Where the compressed bytes come from: a local file, pulled inside the
/// blocking task the decode runs in, or a transport fetched through between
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

impl FirstPass {
    /// A pass from the file's first byte, placing checkpoints at
    /// [`CHECKPOINT_SPACING`] and spilling their windows into `spill`, its
    /// status lines naming the file `named` — its origin as a message to the
    /// user names it, a `String` because naming `source::origin` here closes
    /// a module cycle through the openers.
    pub(crate) fn fresh(
        named: String,
        feed: Feed,
        stored_size: u64,
        spill: &Path,
    ) -> Result<FirstPass> {
        Self::spaced(named, feed, stored_size, CHECKPOINT_SPACING, spill)
    }

    /// A pass named `named` from the file's first byte, placing checkpoints
    /// at `spacing` and spilling their windows into `spill`, its first read
    /// saying it has started.
    pub(crate) fn spaced(
        named: String,
        feed: Feed,
        stored_size: u64,
        spacing: NonZeroU64,
        spill: &Path,
    ) -> Result<FirstPass> {
        Self::chunked(named, feed, stored_size, spacing, Chunking::SHIPPED, spill)
    }

    /// [`FirstPass::spaced`], cutting the file as `chunking` says for the
    /// tasks run ahead of the frontier.
    fn chunked(
        named: String,
        feed: Feed,
        stored_size: u64,
        spacing: NonZeroU64,
        chunking: Chunking,
        spill: &Path,
    ) -> Result<FirstPass> {
        let mut pass =
            pgdt_gzip_seek::Parallel::new(spacing, chunking.bytes, chunking.limit, stored_size)
                .map_err(gzip_error)?;
        pass.set_lead(chunking.lead);
        let windows = PassWindows::fresh(spill);
        let frontier = Inflating::new(Frontier::new(pass));
        let started = Started::Fresh;
        Ok(Self::over(named, feed, stored_size, frontier, 0, None, windows, chunking, started))
    }

    /// A pass named `named` resumed at the last checkpoint of `index`, an
    /// incomplete index a previous pass over the *same* file saved, its
    /// windows read through the provider riding on it and those it places
    /// spilled into `spill`, its first read saying it has started and from
    /// which checkpoint.
    ///
    /// **Checked against the file, reading no bytes of it**: an index whose
    /// last checkpoint lies at or past the file's end, or that `pgdt_gzip_seek`
    /// cannot resume, does not describe this file, which
    /// [`open`](crate::open) turns into
    /// [`Recognized::Mismatch`](crate::Recognized::Mismatch).
    pub(crate) fn resumed(
        named: String,
        feed: Feed,
        stored_size: u64,
        index: GzipIndex,
        spill: &Path,
    ) -> Result<FirstPass> {
        Self::resumed_chunked(named, feed, stored_size, index, Chunking::SHIPPED, spill)
    }

    /// [`FirstPass::resumed`], cutting the file as `chunking` says.
    fn resumed_chunked(
        named: String,
        feed: Feed,
        stored_size: u64,
        index: GzipIndex,
        chunking: Chunking,
        spill: &Path,
    ) -> Result<FirstPass> {
        let GzipIndex { index, windows } = index;
        let checkpoints = index.checkpoints();
        let last = *checkpoints.last().expect("an index holds its first checkpoint");
        if last.bit / 8 >= stored_size {
            return Err(gzip_error(pgdt_gzip_seek::Error::InvalidIndex {
                reason: "the index's last checkpoint lies past the file's end",
            }));
        }
        let mut window = vec![0u8; last.window_len()];
        if !window.is_empty() {
            let provider = windows.as_ref().ok_or_else(|| {
                Error::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "a gzip index resumed inside a member was handed in with no window provider",
                ))
            })?;
            provider.read_window(checkpoints.len() - 1, &mut window)?;
        }
        let mut pass = pgdt_gzip_seek::Parallel::resume(
            &index,
            &window,
            chunking.bytes,
            chunking.limit,
            stored_size,
        )
        .map_err(gzip_error)?;
        pass.set_lead(chunking.lead);
        // A pass resumed at a member start places that checkpoint again.
        let placed = checkpoints.len() - usize::from(last.start == pgdt_gzip_seek::Start::Member);
        let base = checkpoints.len();
        let pass_windows = PassWindows::after(windows, base, spill);
        let frontier = Inflating::new(Frontier::new(pass));
        let started = Started::Resumed { checkpoint: base - 1, plaintext: last.plaintext };
        let resumed_over = Some(index);
        Ok(Self::over(
            named,
            feed,
            stored_size,
            frontier,
            placed,
            resumed_over,
            pass_windows,
            chunking,
            started,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn over(
        named: String,
        feed: Feed,
        stored_size: u64,
        frontier: Inflating<Frontier>,
        placed: usize,
        resumed_over: Option<pgdt_gzip_seek::Index>,
        windows: PassWindows,
        chunking: Chunking,
        started: Started,
    ) -> FirstPass {
        let pass = Pass::new(frontier, placed, resumed_over);
        #[cfg(any(feature = "http", test))]
        let download = match &feed {
            Feed::File(_) => None,
            Feed::Fetched(raw) => {
                Some(Arc::new(Download::new(Arc::clone(raw), chunking.bytes, stored_size)))
            }
        };
        let shared = Shared {
            feed,
            named,
            stored_size,
            inner: Arc::new(Mutex::new(pass)),
            #[cfg(any(feature = "http", test))]
            turn: tokio::sync::Mutex::new(()),
            windows: Arc::new(windows),
            pool: Arc::new(BufferPool::default()),
            done: OnceLock::new(),
            hints: Mutex::new(Hints::default()),
            chunking,
            started: Mutex::new(Some(started)),
            #[cfg(any(feature = "http", test))]
            download,
            landed: Arc::new(Notify::new()),
            kept: Kept::new("a gzip first pass's frontier"),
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

    /// Leave the decode behind the frontier where it sits inside a closed
    /// unit, decoding the unit to its end so its check is compared.
    ///
    /// Deficiency register: `deficiency: KD138` — run with no tasks, so on a
    /// fetched pass its lift sets the download's room to two pieces, whatever
    /// a read's lift last set, at every `complete_reads`, a save's included,
    /// until the next read: a task handed out under the wider room is refused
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

impl Shared {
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
            let index = pass.ended.clone().expect("the frontier reached the end");
            self.hand_over(index)?;
        }
        drop(pass);
        answered(out.expect("a read is answered in a buffer"), filled, len, strict)
    }

    /// `job` over the locked `pass`, pulling from `file`, `tasks` let run
    /// ahead of the frontier on `runtime` where there is one, each on a
    /// blocking task of its own ([`Pass::pull`]).
    fn pull(
        &self,
        pass: &mut Pass,
        file: &Arc<DumpFile>,
        job: Job,
        out: Option<PooledBuffer>,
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
        pass.pull(job, out, file, &self.windows, self.stored_size)
    }

    /// How many tasks may run ahead of the frontier: every worker the
    /// announced parallelism affords at a task's charge but the one the
    /// frontier is, none before any is announced, and no more than there are
    /// chunks past the first (`ahead.rs`).
    fn ahead_tasks(&self) -> usize {
        let parallelism = self.hints.lock().unwrap_or_else(|e| e.into_inner()).parallelism;
        let task = WorkerMemory::per_worker(self.charges().1);
        let ahead = self.chunking.chunks(self.stored_size) - 1;
        let afforded = worker_count(parallelism.unwrap_or_default(), task).saturating_sub(1);
        afforded.min(usize::try_from(ahead).unwrap_or(usize::MAX))
    }

    /// What the pass holds besides its tasks, and what a task ahead holds: a
    /// fetched file's download adds its pieces to each
    /// (`Chunking::download_bytes`), a local file's nothing.
    fn charges(&self) -> (u64, u64) {
        #[cfg(any(feature = "http", test))]
        let download = if self.download.is_some() { self.chunking.download_bytes() } else { 0 };
        #[cfg(not(any(feature = "http", test)))]
        let download = 0;
        (PASS_BYTES + download, self.chunking.task_bytes() + download)
    }

    /// Say the pass has started, once, at its first read: the codec, where it
    /// resumes from if it does, and whether its inflate runs ahead on `tasks`
    /// more workers than the frontier or serially (`docs/design/decisions.md`,
    /// "D64").
    fn announce(&self, tasks: usize) {
        let Some(started) = self.started.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return;
        };
        let (source, codec, workers) = (&self.named, GZIP, tasks + 1);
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

    fn lock(&self) -> std::sync::MutexGuard<'_, Pass> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The index as far as the pass has got, its windows read through the
    /// pass's own provider.
    fn index(&self) -> GzipIndex {
        let index = self.lock().index();
        GzipIndex { index, windows: Some(Arc::clone(&self.windows) as Arc<dyn WindowProvider>) }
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
            let index = self.lock().ended.clone().expect("the frontier reached the end");
            self.hand_over(index)?;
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
        let mut state: Option<(Option<PooledBuffer>, usize, Route)> = None;
        let mut supply: Option<(u64, Bytes)> = None;
        loop {
            let (inner, windows, pool) =
                (Arc::clone(&self.inner), Arc::clone(&self.windows), Arc::clone(&self.pool));
            let given = supply.take();
            let carried = state.take();
            let lift = Arc::clone(&lift);
            let stepped = tokio::task::spawn_blocking(move || {
                let mut pass = inner.lock().unwrap_or_else(|e| e.into_inner());
                pass.lift(&lift);
                let (mut out, mut filled, route) = match carried {
                    Some(carried) => carried,
                    None => {
                        let out = job.obtain(&pool);
                        match job.route(&mut pass)? {
                            Some(route) => (out, 0, route),
                            None => return Ok(None),
                        }
                    }
                };
                if let Some((at, bytes)) = given {
                    pass.supply(route, at, &bytes);
                }
                let served = pass.serve(
                    route,
                    job.offset(),
                    job.buffer(&mut out),
                    &mut filled,
                    &windows,
                    stored_size,
                )?;
                // The last step's thread, which may not be the first's.
                #[cfg(feature = "introspect")]
                heard_filled(&mut out, filled, &served);
                Ok::<_, Error>(Some((out, filled, route, served)))
            })
            .await
            .map_err(Error::join)??;
            let Some((out, filled, route, served)) = stepped else {
                return Ok((None, 0, false));
            };
            match served {
                Served::Full => return Ok((out, filled, false)),
                Served::Ended => return Ok((out, filled, matches!(route, Route::Frontier))),
                Served::Needs(at) => {
                    let bytes = match route {
                        Route::Frontier => download.read_frontier(at).await?,
                        Route::Behind => {
                            let want = INPUT_CHUNK.min(stored_size.saturating_sub(at)) as usize;
                            raw.read_range(at, want).await?
                        }
                    };
                    supply = Some((at, bytes));
                    state = Some((out, filled, route));
                }
                Served::Waits => {
                    self.landed.notified().await;
                    state = Some((out, filled, route));
                }
            }
        }
    }

    /// The pass has reached the end, `index` complete: the indexed source over
    /// it, its windows still read out of the spill file, which every read,
    /// partitioning and index answer is from now on — the identity answers
    /// staying the feed's — with what callers announced replayed on it, saying
    /// what the index holds.
    fn hand_over(&self, index: pgdt_gzip_seek::Index) -> Result<()> {
        self.kept.retire();
        #[cfg(any(feature = "http", test))]
        if let Some(download) = &self.download {
            download.clear();
        }
        let windows = Arc::clone(&self.windows) as Arc<dyn WindowProvider>;
        let index = GzipIndex { index, windows: Some(windows) };
        let (units, members) = (index.unit_count(), index.member_count());
        let index = CompressionIndex::Gzip(index);
        let done: Arc<dyn ByteRangeSource> = match &self.feed {
            Feed::File(file) => Arc::new(CompressedFileSource::with_index(file.path(), index)?),
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(raw) => Arc::new(FetchedCompressedSource::with_index(
                Arc::clone(raw),
                self.stored_size,
                index,
            )?),
        };
        tracing::info!(
            source = %self.named,
            codec = %GZIP,
            units,
            members,
            "first pass complete, the index built",
        );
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
struct PassRead {
    shared: Arc<Shared>,
    file: Arc<DumpFile>,
    /// The runtime the tasks ahead of the frontier run on: the one the read
    /// was asked for on, none where it was asked outside one.
    runtime: Option<tokio::runtime::Handle>,
}

impl BlockingRead for PassRead {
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
    parallelism: Option<Parallelism>,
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
        if let Some(parallelism) = self.parallelism {
            done.hint_parallelism(parallelism);
        }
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

impl ByteRangeSource for FirstPass {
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
    /// run on the runtime this is asked on, none where it is asked outside one.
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

    /// Open at the frontier until the pass reaches the end, the indexed
    /// source's exact extent from then on.
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move {
            if let Some(done) = self.done.get() {
                return done.extent().await;
            }
            let pass = self.lock();
            Ok(match (&pass.ended, &pass.frontier) {
                (Some(index), _) => Extent::Exact(index.end().expect("complete").plaintext),
                (None, Some(frontier)) => {
                    Extent::Open { at_least: frontier.decode.pass.position() }
                }
                (None, None) => Extent::Open { at_least: 0 },
            })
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

    fn hint_parallelism(&self, parallelism: Parallelism) {
        self.pool.set_limits(budget_bytes(parallelism), POOL_DEPTH);
        self.hint(
            |hints| hints.parallelism = Some(parallelism),
            |done| done.hint_parallelism(parallelism),
        );
    }

    fn hint_wait_policy(&self, policy: WaitPolicy) {
        self.pool.set_policy(policy);
        self.hint(|hints| hints.wait = Some(policy), |done| done.hint_wait_policy(policy));
    }

    /// **The pass's own pool keeps its depth**, which no reader count sizes;
    /// the count is kept for the indexed source, whose block pool's depth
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

    /// The index as far as the pass has got — its last unit open until the
    /// end — which a save persists and a later pass resumes from.
    ///
    /// Deficiency register: `deficiency: KD156` — a pass stopped by its spill
    /// file refusing a window's write answers the index holding that window's
    /// checkpoint, which the pass placed before handing it out
    /// (`Pass::serve_frontier`'s `stopped`) — but a pass resumed and placing
    /// none since, which answers the index it resumed over — so a save of it refuses at that
    /// checkpoint's window, and a pass resumed from it would. `pgdt` saves
    /// nothing after the failure; a library caller saving or resuming does.
    /// **(c) unowned**; promoted by a caller that saves after a failed read.
    fn compression_index(&self) -> Option<CompressionIndex> {
        match self.done.get() {
            Some(done) => done.compression_index(),
            None => Some(CompressionIndex::Gzip(self.index())),
        }
    }

    /// One partition until the end: nothing cuts a file whose extent is open.
    ///
    /// Deficiency register: `deficiency: KD157` — its cost is a forward
    /// decode and the skip scratch, where a pass read behind its frontier, as
    /// a cold query's replay reads it, holds two decodes and the scratch
    /// (`PASS_BYTES`), so a budget between the two is not told it is below
    /// one reader's floor. **(c) unowned**; promoted by a reading of a cold
    /// `.gz` query's resident under a tight `--memory`.
    fn partitions(&self, range: Range<u64>) -> Partitioning {
        match self.done.get() {
            Some(done) => done.partitions(range),
            None => Partitioning::single(DECODE_BYTES + SKIP_SCRATCH as u64),
        }
    }

    fn block_decode_bytes(&self) -> Option<u64> {
        self.done.get().and_then(|done| done.block_decode_bytes())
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
                let chunks = self.chunking.chunks(self.stored_size);
                Recommendation::Workers(cores.min(usize::try_from(chunks).unwrap_or(usize::MAX)))
            }
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(_) => Recommendation::Workers(1),
        }
    }

    /// The whole pass — two decodes, each charged a forward one's, the
    /// frontier and one behind it, and the skip scratch, its windows being on
    /// disk — a worker on a file of one chunk. On a file of more than one,
    /// where a task can run at all, every worker the larger of that and a
    /// task's charge, what one holds running and waiting for the frontier,
    /// the pass's own inside the first's. A fetched file's download adds its pieces to
    /// every worker (`Chunking::download_bytes`).
    fn default_worker_memory(&self) -> Option<WorkerMemory> {
        if let Some(done) = self.done.get() {
            return done.default_worker_memory();
        }
        let (pass, task) = self.charges();
        let ahead = self.chunking.chunks(self.stored_size) > 1;
        let per_worker = if ahead { pass.max(task) } else { pass };
        Some(WorkerMemory::per_worker(per_worker))
    }

    /// Leave the decode behind the frontier, comparing the check of a closed
    /// unit it sits inside, and then the indexed source's, once there is one.
    /// Nothing else: a single member's only check is its trailer, which a
    /// pass stopped short of it has not reached, and reaching it would mean
    /// decoding the rest of the file.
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
