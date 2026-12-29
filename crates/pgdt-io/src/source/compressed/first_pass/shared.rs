//! **What a first pass holds and how a read moves it**: the codec's decodes behind
//! one lock, where its compressed bytes come from, and a job over them, on the
//! calling thread or fed between fetches, to the hand-over to the indexed source.
//! How its decode goes ahead of its readers is `ahead.rs`'s, over this.

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use bytes::Bytes;
use tokio::sync::Notify;

#[cfg(any(feature = "http", test))]
use pgdt_core::Error;
use pgdt_core::Result;

use super::codec::{Lift, PassCodec, Reads, Seats};
#[cfg(any(feature = "http", test))]
use super::download::Download;
use super::filing::Ahead;
use super::named::Named;
use super::pass::{Pass, Route, Served};
use super::sizing::Sizing;
use crate::kept::Kept;
use crate::parallelism::{RowWork, WorkerMemory, worker_count};
use crate::source::ByteRangeSource;
use crate::source::compressed::parcels::DecodeBudget;
use crate::source::compressed::{CompressedFileSource, short_read};
#[cfg(any(feature = "http", test))]
use crate::source::compressed::{FetchedCompressedSource, INPUT_CHUNK};
use crate::source::holdings::{Holdings, OpenedDump, PassUnderway};
use crate::source::local::DumpFile;
use crate::source::pool::{BufferPool, PooledBuffer};
use crate::source::positioned::Positioned;

/// What a [`FirstPass`] holds, shared with the synchronous read it hands out
/// and reached through it, its fields private to the pass.
pub(crate) struct Shared<C: PassCodec> {
    pub(super) feed: Feed,
    /// What the pass calls what it reads.
    pub(super) named: Named,
    /// The codec's decodes and the index as far as they have got, locked for
    /// a pulled read whole, its hand-over included, a fetched read's decode
    /// steps and hand-over, a floor heard, the decode behind left as a run's reads
    /// complete, or a snapshot, never across an `await`.
    pub(super) inner: Arc<Mutex<Pass<C>>>,
    /// Serialises a fetched feed's reads: the frontier goes forward only, and
    /// the feed releases `inner` while it waits for bytes.
    #[cfg(any(feature = "http", test))]
    pub(super) turn: tokio::sync::Mutex<()>,
    /// The decode budget its owner holds, whose chunk pool a read is answered
    /// in; its parcels and decoders are the indexed source's to use.
    pub(super) budget: Arc<DecodeBudget>,
    /// The owner it is built over, which the indexed source is built over too.
    pub(super) holdings: Holdings,
    /// Its place among the passes running over that owner, which share what the
    /// runs registered afford tasks ahead, given up as it hands over.
    pub(super) abreast: Mutex<Option<PassUnderway>>,
    /// The indexed source, once the pass has reached the end.
    pub(super) done: OnceLock<Arc<dyn ByteRangeSource>>,
    /// Where the stream ends, once the pass has reached it.
    pub(super) ends: OnceLock<u64>,
    /// What the pass holds and how far it runs ahead.
    pub(super) sizing: Sizing,
    /// The started line, said by the first read [`Named::says`] allows, once
    /// the run making it is registered.
    pub(super) started: Mutex<Option<Started>>,
    /// The one download a fetched feed's frontier and tasks read.
    #[cfg(any(feature = "http", test))]
    pub(super) download: Option<Arc<Download>>,
    /// Told each time a task ahead lands, for a fetched read awaiting one.
    pub(super) landed: Arc<Notify>,
    /// The parcels a pulled pass files ahead of its readers.
    pub(super) ahead: Ahead,
    /// The thread a pulled pass's every async read runs on, and its decode ahead
    /// of its readers.
    pub(super) kept: Kept,
    /// Every thread a pulled read's job has run on.
    #[cfg(test)]
    pub(super) served_on: Mutex<std::collections::HashSet<std::thread::ThreadId>>,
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

    /// The stream a pulled one reads, none of a fetched one.
    pub(super) fn pulled(&self) -> Option<&Arc<dyn Positioned>> {
        match self {
            Feed::Pulled { stream, .. } => Some(stream),
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(_) => None,
        }
    }

    /// The owner a pass over it is built over: the dump's, or the transport's,
    /// one dump having one.
    pub(super) fn owner(&self) -> Holdings {
        match self {
            Feed::Pulled { owner, .. } => owner.clone(),
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(raw) => raw.holdings().clone(),
        }
    }
}

impl<C: PassCodec> Shared<C> {
    /// Up to `len` bytes at `offset` of a pulled stream, all of them where
    /// `strict`, decoded on the calling thread: the indexed source's once the
    /// pass has handed over, the pass's until then, handing over where the
    /// frontier meets the end. Tasks run ahead of the frontier on `runtime` where
    /// there is one.
    ///
    /// **The pass's lock is the read's turn**, held from its route to its
    /// hand-over, so the frontier goes forward one read or one filed parcel at a
    /// time whichever thread each runs on, and no read finds the frontier gone
    /// before the indexed source is there to answer it.
    pub(super) fn read_here(
        &self,
        stream: &Arc<dyn Positioned>,
        offset: u64,
        len: usize,
        strict: bool,
        runtime: Option<&tokio::runtime::Handle>,
    ) -> Result<Bytes> {
        if let Some(done) = self.done.get() {
            return delegated_here(done, offset, len, strict);
        }
        let job = Job::Read { offset, len };
        self.ahead.in_hand.let_go();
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
        let forward = offset >= pass.stands();
        let (out, filled, ended) = self.pull(&mut pass, stream, job, out, tasks, runtime)?;
        if ended {
            self.hand_over(&pass)?;
            self.ahead.moves();
        }
        let read = answered(out.expect("a read is answered in a buffer"), filled, len, strict)?;
        // Under the lock, so none is kept once the pass has handed over.
        if forward && !ended && self.may_run_ahead() {
            self.ahead.in_hand.keep(offset, read.clone());
        }
        drop(pass);
        Ok(read)
    }

    /// Whether the pass may come to run ahead of its readers: over a local
    /// stream, read by more than one worker.
    fn may_run_ahead(&self) -> bool {
        !self.is_fetched() && self.holdings.together().jobs() > 1
    }

    /// `job` over the locked `pass`, its decode pulling its compressed bytes
    /// from `stream`, `tasks` let run ahead of the frontier on `runtime` where
    /// there is one, each on a blocking task of its own: what it filled — the
    /// buffer, how many bytes, and whether the frontier met the file's end. A
    /// frontier waiting for a task ahead waits where it stands, so this
    /// returns only once served.
    pub(super) fn pull(
        &self,
        pass: &mut Pass<C>,
        stream: &Arc<dyn Positioned>,
        job: Job,
        mut out: Option<PooledBuffer>,
        tasks: usize,
        runtime: Option<&tokio::runtime::Handle>,
    ) -> Result<(Option<PooledBuffer>, usize, bool)> {
        #[cfg(test)]
        self.serves_here();
        if let Some(runtime) = runtime {
            pass.lift(&self.lift(stream, tasks, None, runtime));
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
                Served::Full => match job.onward(leg, pass)? {
                    Some(next) => leg = next,
                    None => return Ok((out, filled, false)),
                },
                Served::Ended => return Ok((out, filled, matches!(leg.route, Route::Frontier))),
                Served::Needs(at) => pass.refill(leg.route, &**stream, at)?,
                Served::Waits => unreachable!("a pulled frontier waits where it stands"),
                Served::Parcel => unreachable!("a read's leg stops at no parcel"),
            }
        }
    }

    /// What lets `tasks` run ahead of a pulled frontier, on `runtime`, `among` the
    /// threads they and the readers scanning have between them, where that is
    /// said.
    pub(super) fn lift(
        &self,
        stream: &Arc<dyn Positioned>,
        tasks: usize,
        among: Option<usize>,
        runtime: &tokio::runtime::Handle,
    ) -> Lift {
        Lift {
            reads: Reads::Pulled(Arc::clone(stream)),
            runtime: runtime.clone(),
            tasks,
            seats: Seats { owner: self.holdings.clone(), among },
            landed: Arc::clone(&self.landed),
        }
    }

    /// How many tasks may run ahead of the frontier: its share, among the
    /// passes running over its owner, of the workers the runs registered with
    /// it afford together at a task's charge, but the one the frontier is; none
    /// where none is registered, and no more than there are reaches past the
    /// first.
    pub(crate) fn ahead_tasks(&self) -> usize {
        let task = WorkerMemory::per_worker(self.charges().1);
        self.afforded(task).saturating_sub(1).min(self.reaches_ahead())
    }

    /// How many workers holding `memory` the runs registered afford, for each
    /// first pass running.
    pub(super) fn afforded(&self, memory: WorkerMemory) -> usize {
        worker_count(self.holdings.together(), memory) / self.holdings.passes().max(1)
    }

    /// How many reaches past the first a task could be on.
    pub(super) fn reaches_ahead(&self) -> usize {
        usize::try_from(self.sizing.reaches - 1).unwrap_or(usize::MAX)
    }

    /// What the pass holds besides its tasks, and what a task ahead holds: a
    /// fetched file's download adds its pieces to each, a local file's nothing.
    pub(super) fn charges(&self) -> (u64, u64) {
        let download = self.download_bytes();
        (self.sizing.pass_bytes + download, self.sizing.task_bytes + download)
    }

    /// What a fetched file's download holds a worker
    /// ([`Sizing::download_bytes`]), a local file having none.
    fn download_bytes(&self) -> u64 {
        #[cfg(any(feature = "http", test))]
        let download = if self.download.is_some() { self.sizing.download_bytes } else { 0 };
        #[cfg(not(any(feature = "http", test)))]
        let download = 0;
        download
    }

    /// **What the workers doing `work` hold while the stream is open**, each
    /// reading `chunk` bytes at a time.
    ///
    /// **A local pass of one decode is billed once**, its decodes and the skip
    /// scratch, its windows being on disk: with the parcels it keeps ahead and
    /// a parcel for each reader where the rows are recorded, and elsewhere, the
    /// pass filing nothing, with a chunk for each
    /// (`docs/design/decisions.md`, "D344").
    ///
    /// **A pass that runs tasks bills each worker alike**, the larger of the
    /// whole pass and a task ([`Sizing::each`]): what one holds running and
    /// waiting for the frontier, the pass's own inside the first's. **A reader of
    /// rows it records gives back its parcel and its read as it parks**, the tasks
    /// staying the pass's (`docs/design/decisions.md`, "D346"). The
    /// frontier's decode alone is the one no floor shrinks
    /// ([`Sizing::decoder_bytes`]; "D288").
    ///
    /// Deficiency register: `deficiency: KD235` — a fetched zstd or lz4 file
    /// bills each worker a stated count names the whole pass and its download's
    /// pieces, though one pass runs and files nothing ahead: at `N` workers,
    /// `N - 1` passes nothing holds. Billed once, a run that reads blocks
    /// again after its pass would do it inside one reader's budget. **(b) owned
    /// by P51**, slice 51.11, which files its parcels.
    pub(super) fn open_memory(&self, chunk: usize, work: RowWork) -> WorkerMemory {
        let each = self.sizing.each();
        let memory = if self.is_fetched() || each.is_some() {
            let each = each.unwrap_or(self.sizing.pass_bytes);
            let memory = WorkerMemory::per_worker(each + self.download_bytes());
            match work {
                RowWork::Recorded if !self.is_fetched() => {
                    memory.lending(self.filing(chunk).bytes_per_worker())
                }
                _ => memory,
            }
        } else {
            match work {
                RowWork::Recorded => self.filing(chunk),
                RowWork::Passed | RowWork::Replayed => {
                    WorkerMemory::one_pass(self.sizing.pass_bytes, chunk as u64)
                }
            }
        };
        memory.decoding(self.sizing.decoder_bytes)
    }

    /// What the pass and its readers hold where it files parcels ahead of them,
    /// each reading `chunk` bytes at a time and an entry's read its archive's
    /// frame beside.
    pub(super) fn filing(&self, chunk: usize) -> WorkerMemory {
        let read = match self.named.stream() {
            Some(_) => self.holdings.dump().entry_charge().beside(chunk),
            None => chunk,
        };
        WorkerMemory::filing(self.sizing.pass_bytes, self.ahead.slot as u64, read as u64)
    }

    /// Whether the stream is a fetched object's.
    pub(super) fn is_fetched(&self) -> bool {
        !matches!(self.feed, Feed::Pulled { .. })
    }

    /// Say the pass has started, once, at the first read, `to` where that ends,
    /// that is to say it ([`Named::says`]): the codec, where it resumes from if it does, and
    /// whether its decode takes `tasks` more workers than the frontier or is
    /// serial, whoever scans it (`docs/design/decisions.md`, "D64").
    pub(super) fn announce(&self, tasks: impl FnOnce() -> usize, to: u64) {
        if !self.named.says(to) {
            return;
        }
        let Some(started) = self.started.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return;
        };
        let tasks = tasks();
        let (source, codec, workers) = (self.named.source(), C::CODEC, tasks + 1);
        match (started, tasks) {
            (Started::Fresh, 0) => tracing::info!(
                %source,
                %codec,
                "first pass started, decoding serially while it builds the index",
            ),
            (Started::Fresh, _) => tracing::info!(
                %source,
                %codec,
                workers,
                "first pass started, inflating in parallel while it builds the index",
            ),
            (Started::Resumed { checkpoint, plaintext }, 0) => tracing::info!(
                %source,
                %codec,
                checkpoint,
                plaintext,
                "first pass started, resuming from a saved checkpoint and decoding serially \
                 while it builds the index",
            ),
            (Started::Resumed { checkpoint, plaintext }, _) => tracing::info!(
                %source,
                %codec,
                checkpoint,
                plaintext,
                workers,
                "first pass started, resuming from a saved checkpoint and inflating in \
                 parallel while it builds the index",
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
    pub(super) async fn read_fetched(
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
        self.announce(|| tasks, offset.saturating_add(len as u64));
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
    pub(super) async fn run_fetched(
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
            seats: Seats { owner: self.holdings.clone(), among: None },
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
                Served::Full => match job.onward(leg, &locked(&self.inner))? {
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
                Served::Parcel => unreachable!("a read's leg stops at no parcel"),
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
    pub(super) fn hand_over(&self, pass: &Pass<C>) -> Result<()> {
        self.kept.retire();
        #[cfg(any(feature = "http", test))]
        if let Some(download) = &self.download {
            download.clear();
        }
        let (index, end) = pass.complete().expect("the frontier reached the end");
        let ends = index.uncompressed_size();
        let done: Arc<dyn ByteRangeSource> = match &self.feed {
            Feed::Pulled { stream, .. } => {
                stream.passed();
                Arc::new(CompressedFileSource::handed_over(
                    Arc::clone(stream),
                    stream.size()?.unwrap_or(end),
                    index,
                    self.named.stream().cloned(),
                    &self.holdings,
                    |codec| self.budget.parcels.indexed(&self.ahead.parcels, codec),
                )?)
            }
            #[cfg(any(feature = "http", test))]
            Feed::Fetched(raw) => Arc::new(FetchedCompressedSource::with_index(raw, end, index)?),
        };
        // Where it said it had started, as every file's has by now.
        if self.started.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
            pass.say_complete(self.named.source());
        }
        // The indexed source's reads wait on the pool its buffer is of.
        self.ahead.in_hand.unpooled();
        let _ = self.ends.set(ends);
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

    /// The calling thread decodes for a pulled read, or ahead of one.
    #[cfg(test)]
    pub(super) fn serves_here(&self) {
        let here = std::thread::current().id();
        self.served_on.lock().unwrap_or_else(|e| e.into_inner()).insert(here);
    }

    /// Every thread a pulled read's job has run on.
    #[cfg(test)]
    pub(crate) fn served_on(&self) -> std::collections::HashSet<std::thread::ThreadId> {
        self.served_on.lock().unwrap().clone()
    }
}

/// `pass`, locked.
pub(super) fn locked<C: PassCodec>(pass: &Mutex<Pass<C>>) -> std::sync::MutexGuard<'_, Pass<C>> {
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
pub(super) enum Job {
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
                        let behind = pass.stands().saturating_sub(offset);
                        len.min(usize::try_from(behind).unwrap_or(usize::MAX))
                    }
                };
                Some(Leg { route, until })
            }
            Job::Leave => pass.leave().then_some(Leg { route: Route::Behind, until: 0 }),
        })
    }

    /// The leg serving the rest of a read once `leg` has filled its part:
    /// the frontier's, where the decode behind it stopped where it stands,
    /// refused where it failed there.
    fn onward<C: PassCodec>(self, leg: Leg, pass: &Pass<C>) -> Result<Option<Leg>> {
        match self {
            Job::Read { len, .. } if leg.until < len => {
                pass.frontier_position()?;
                Ok(Some(Leg { route: Route::Frontier, until: len }))
            }
            _ => Ok(None),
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
pub(super) async fn delegated(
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
