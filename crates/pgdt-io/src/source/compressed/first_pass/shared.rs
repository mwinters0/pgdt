//! **What a first pass holds and how a read moves it**: the codec's decodes behind
//! one lock, where its compressed bytes come from, and a stretch of decoding fed
//! on the calling thread, to the hand-over to the indexed source. How one is fed
//! between fetches is `fetching.rs`'s, and how the decode goes ahead of its
//! readers `ahead.rs`'s, over this.

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use bytes::Bytes;
use tokio::sync::Notify;

use pgdt_core::Result;

use super::codec::{Lift, PassCodec, Reads, Seats};
#[cfg(any(feature = "http", test))]
use super::download::Download;
use super::filing::Ahead;
use super::named::Named;
use super::pass::Pass;
use super::sizing::Sizing;
use super::stretch::{Doing, Job, Stretch, Wants};
use crate::kept::Kept;
use crate::parallelism::{Parallelism, RowWork, WorkerMemory, worker_count};
use crate::source::ByteRangeSource;
#[cfg(any(feature = "http", test))]
use crate::source::compressed::FetchedCompressedSource;
use crate::source::compressed::parcels::DecodeBudget;
use crate::source::compressed::{CompressedFileSource, short_read};
use crate::source::holdings::{Holdings, OpenedDump, PassUnderway};
use crate::source::local::DumpFile;
use crate::source::pool::PooledBuffer;
use crate::source::positioned::Positioned;

/// What a [`FirstPass`] holds, shared with the synchronous read it hands out
/// and reached through it, its fields private to the pass.
pub(crate) struct Shared<C: PassCodec> {
    pub(super) feed: Feed,
    /// What the pass calls what it reads.
    pub(super) named: Named,
    /// The codec's decodes and the index as far as they have got, locked for
    /// what a pulled read decodes for itself, its hand-over included, each parcel
    /// filed ahead, a fetched read's decode
    /// steps and hand-over, a floor heard, the decode behind left as a run's reads
    /// complete, or a snapshot, never across an `await`.
    pub(super) inner: Arc<Mutex<Pass<C>>>,
    /// Serialises a fetched feed's stretches, a read's and a parcel's filed
    /// ahead: the frontier goes forward only, and the feed releases `inner` while
    /// it waits for bytes.
    #[cfg(any(feature = "http", test))]
    pub(super) turn: tokio::sync::Mutex<()>,
    /// The decode budget its owner holds, whose chunk pool a read is answered
    /// in, and whose parcel cache a pass running ahead files into; its decoders
    /// are the indexed source's to use.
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
    /// How many bytes the stream is stored in, `None` where nothing said.
    pub(super) stored: Option<u64>,
    /// The started line, said by the first read [`Named::says`] allows, once
    /// the run making it is registered.
    pub(super) started: Mutex<Option<Started>>,
    /// The one download a fetched feed's frontier and tasks read.
    #[cfg(any(feature = "http", test))]
    pub(super) download: Option<Arc<Download>>,
    /// Told each time a task ahead lands, for a fetched read awaiting one.
    pub(super) landed: Arc<Notify>,
    /// The parcels the pass files ahead of its readers.
    pub(super) ahead: Ahead,
    /// How the decode ahead of the readers is started on a runtime, once it is
    /// sent: its feed's.
    pub(super) starts: fn(&Arc<Self>, &tokio::runtime::Handle),
    /// The thread a pulled pass's every async read runs on, and its decode ahead
    /// of its readers: a fetched one's is a task of the runtime.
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
        if let Some(runtime) = runtime {
            pass.lift(&self.lift(tasks, None, runtime));
        }
        let mut read = Doing::of(job, out);
        self.pull(&mut pass, stream, &mut read)?;
        self.read_in_step(&pass, read, (offset, len), forward, strict)
    }

    /// What `read`, of `len` bytes at `offset` decoded in step with its reader and
    /// done, is answered with, `pass` handing over where it met the file's end:
    /// one going `forward` of the frontier kept for a fold begun inside it, where
    /// the pass may come to run ahead of its readers, one of more workers than one.
    pub(super) fn read_in_step(
        &self,
        pass: &Pass<C>,
        read: Doing,
        (offset, len): (u64, usize),
        forward: bool,
        strict: bool,
    ) -> Result<Bytes> {
        let Doing { out, filled, ended, .. } = read;
        if ended {
            self.hand_over(pass)?;
            self.ahead.moves();
        }
        let read = answered(out.expect("a read is answered in a buffer"), filled, len, strict)?;
        // Under the lock, so none is kept once the pass has handed over.
        if forward && !ended && self.holdings.together().jobs() > 1 {
            self.ahead.in_hand.keep(offset, read.clone());
        }
        Ok(read)
    }

    /// `stretch` stepped to its end over the locked `pass`, its decode pulling its
    /// compressed bytes from `stream`. A frontier waiting for a task ahead waits
    /// where it stands, so this returns only once it is done.
    pub(super) fn pull(
        &self,
        pass: &mut Pass<C>,
        stream: &Arc<dyn Positioned>,
        stretch: &mut impl Stretch<C>,
    ) -> Result<()> {
        #[cfg(test)]
        self.serves_here();
        let mut parcel = |at| stream.parcel_begins(at);
        loop {
            match stretch.step(pass, &mut parcel)? {
                Wants::Nothing => return Ok(()),
                Wants::Bytes(route, at) => pass.refill(route, &**stream, at)?,
                Wants::Landing => unreachable!("a pulled frontier waits where it stands"),
            }
        }
    }

    /// The one download a fetched feed's frontier and tasks read.
    #[cfg(any(feature = "http", test))]
    pub(super) fn download(&self) -> &Arc<Download> {
        self.download.as_ref().expect("a fetched feed has its download")
    }

    /// What lets `tasks` run ahead of the frontier, on `runtime`, `among` the
    /// threads they and the readers scanning have between them, where that is
    /// said: each reading what the frontier's feed reads.
    pub(super) fn lift(
        &self,
        tasks: usize,
        among: Option<usize>,
        runtime: &tokio::runtime::Handle,
    ) -> Lift {
        Lift {
            reads: match &self.feed {
                Feed::Pulled { stream, .. } => Reads::Pulled(Arc::clone(stream)),
                #[cfg(any(feature = "http", test))]
                Feed::Fetched(_) => Reads::Fetched(Arc::clone(self.download())),
            },
            runtime: runtime.clone(),
            tasks,
            seats: Seats { owner: self.holdings.clone(), among },
            landed: Arc::clone(&self.landed),
        }
    }

    /// How many tasks may run ahead of the frontier inside its reader's read: its
    /// share, among the passes running over its owner, of the workers the runs
    /// registered with it afford together at what they hold then, but the one the
    /// frontier is; none where none is registered, and no more than there are
    /// reaches past the first.
    pub(crate) fn ahead_tasks(&self) -> usize {
        let passed = self.open_memory(self.budget.pool.slot_bytes(), RowWork::Passed);
        self.afforded(passed).saturating_sub(1).min(self.reaches_ahead())
    }

    /// How many workers holding `memory` the runs registered afford in each first
    /// pass's share of their count and their budget.
    pub(super) fn afforded(&self, memory: WorkerMemory) -> usize {
        let (runs, passes) = (self.holdings.together(), self.holdings.passes().max(1));
        let jobs = runs.jobs() / passes;
        match runs.memory_bytes() {
            Some(budget) if jobs > 0 => {
                worker_count(Parallelism::workers(jobs, budget / passes as u64), memory)
            }
            _ => jobs,
        }
    }

    /// How many reaches past the first a task could be on.
    pub(super) fn reaches_ahead(&self) -> usize {
        usize::try_from(self.sizing.reaches - 1).unwrap_or(usize::MAX)
    }

    /// **What the workers doing `work` hold while the stream is open**, each
    /// reading `chunk` bytes at a time.
    ///
    /// **The pass is billed once**, its decodes and the skip scratch, its
    /// windows being on disk, and of a fetched one the pieces its download holds
    /// ([`Sizing::fetching`]): with the parcels it keeps ahead and a parcel for each
    /// reader where the rows are recorded, and elsewhere, the pass filing nothing,
    /// with a chunk for each; and the tasks it runs ahead beside either
    /// (`docs/design/decisions.md`, "D344"). The frontier's decode alone is the one
    /// no floor shrinks ([`Sizing::decoder_bytes`]; "D288").
    pub(super) fn open_memory(&self, chunk: usize, work: RowWork) -> WorkerMemory {
        let memory = match work {
            RowWork::Recorded => self.filing(chunk),
            RowWork::Passed | RowWork::Replayed => {
                WorkerMemory::one_pass(self.sizing.pass_bytes, chunk as u64)
                    .running(self.sizing.tasks())
            }
        };
        memory.decoding(self.sizing.decoder_bytes)
    }

    /// What the pass, its tasks and its readers hold where it files parcels ahead
    /// of them, each reading `chunk` bytes at a time and an entry's read its
    /// archive's frame beside.
    pub(super) fn filing(&self, chunk: usize) -> WorkerMemory {
        let read = match self.named.stream() {
            Some(_) => self.holdings.dump().entry_charge().beside(chunk),
            None => chunk,
        };
        WorkerMemory::filing(self.sizing.pass_bytes, self.ahead.slot as u64, read as u64)
            .running(self.sizing.tasks())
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
            Feed::Fetched(raw) => {
                Arc::new(FetchedCompressedSource::handed_over(raw, end, index, |codec| {
                    self.budget.parcels.indexed(&self.ahead.parcels, codec)
                })?)
            }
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
