//! The pass's frontier: `pgdt_gzip_seek`'s parallel pass, and the tasks it hands out,
//! run ahead of it on the caller's threads.
//!
//! **The frontier is [`pgdt_gzip_seek::Parallel`] whatever runs beside it**: with no
//! task run it is the serial pass, and with tasks run it builds the same index
//! (`docs/design/decisions.md`, "D117"), so lifting the inflate changes who
//! decoded the bytes, never what the pass records. Nothing here starts a
//! thread of its own or runs a task the caller's
//! [`Parallelism`](crate::Parallelism) did not allow
//! (`docs/design/decisions.md`, "D1").
//!
//! **A task reads what the frontier's feed reads.** On a local file each task
//! is a `spawn_blocking` of its own reading the file positionally, as a pallet
//! read is (`docs/design/decisions.md`, "D12"). On a fetched one it reads the
//! pass's one download (the shell's `download.rs`), each piece fetched on the
//! runtime and decoded on a `spawn_blocking`, as the fetched arm goes back to
//! the runtime between pallets (`docs/design/decisions.md`, "D15"), and its
//! speculations are handed out no further ahead than the download holds.
//!
//! **A wait never rests on a thread the runtime has yet to give.** A pulled
//! frontier, stepping on a thread that may block, waits there, running itself a task
//! no blocking thread has started; a fetched one hands the wait back to its
//! read, which awaits the task's landing on the runtime, where a fetch it
//! needs can run.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex, mpsc};

use tokio::sync::Notify;

use pgdt_core::{Error, Result};

#[cfg(any(feature = "http", test))]
use super::super::super::first_pass::Download;
use super::super::super::first_pass::codec::{Decode, ForwardDecode, Lift, Reads, Seats, Step};
use super::super::{INPUT_CHUNK, gzip_error, parcel_opens};
use crate::source::holdings::TaskSeat;
use crate::source::positioned::Positioned;

/// How many decodes a task may have handed out or held for the frontier,
/// and how many speculations or their guesses: what `Ahead::top_up` hands out
/// to and [`Reaches::task_bytes`] charges, two consumers of one pair. A
/// decode has a room of its own, so guesses held never keep a worker from
/// the decodes they let begin (`docs/design/decisions.md`, "D120").
const DECODES_A_TASK: usize = 2;
const GUESSES_A_TASK: usize = 5;

/// How many compressed bytes a reach of the file is, which a speculation
/// guesses the start of and the engine then decodes: rapidgzip's length,
/// four input chunks, so a local task reads its reach in four positioned
/// reads (`docs/design/decisions.md`, "D121").
#[cfg(not(feature = "gzip-1mib-reach"))]
const REACH_BYTES: NonZeroU64 = NonZeroU64::new(4 << 20).unwrap();

/// The input chunk every gzip decode pulls in place of the shipped length,
/// the limit held: the `gzip-first-pass` figure's reach-length leg, which is
/// never shipped (`scripts/measurement/builds/leg_binaries.py`, `GZPASS_REACH_LEG`).
#[cfg(feature = "gzip-1mib-reach")]
const REACH_BYTES: NonZeroU64 = NonZeroU64::new(INPUT_CHUNK).unwrap();

/// How a pass cuts its file into reaches: their compressed length, the most
/// plaintext one speculation or decode holds, and how many reaches past where
/// it would land just ahead of the frontier a speculation is placed
/// (`pgdt_gzip_seek::Parallel::set_lead`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Reaches {
    pub(super) bytes: NonZeroU64,
    pub(super) limit: usize,
    pub(super) lead: u64,
}

impl Reaches {
    /// The reaches a pass ships with: the limit `pgdt_gzip_seek`'s, a constant of
    /// its writers' blocks rather than of the reach, a guess it cuts being
    /// continued from its stop; and a lead far enough that the decodes a
    /// guess lets begin begin far enough ahead of the frontier that many
    /// workers' seldom waits for one (`docs/design/decisions.md`, "D120"). Placing them
    /// further buys two or four jobs nothing: two to six reaches past the lag is
    /// one plateau, and three or four times the lag overshoots.
    pub(super) const SHIPPED: Reaches =
        Reaches { bytes: REACH_BYTES, limit: pgdt_gzip_seek::SPECULATION_LIMIT, lead: 4 };

    /// How many reaches a compressed file `stored_size` bytes long is cut
    /// into, at least one.
    pub(super) fn count(self, stored_size: u64) -> u64 {
        stored_size.div_ceil(self.bytes.get()).max(1)
    }

    /// What one task ahead of the frontier holds, running and then held for
    /// it, each term but the last a bound `pgdt_gzip_seek` states on what the
    /// code writes: a
    /// running speculation, the larger of the two kinds of task, fed a read
    /// of [`INPUT_CHUNK`] on a local file or a piece of a reach on a fetched
    /// one; [`DECODES_A_TASK`] decodes handed out or held for the frontier,
    /// and [`GUESSES_A_TASK`] guesses with the windows of the decodes queued
    /// behind them (`Ahead::top_up` holding the results to those multiples of
    /// the tasks' count); and this crate's [`INPUT_CHUNK`], the buffer a local
    /// task reads its input into, which a fetched task, reading the download's
    /// pieces, is charged without holding.
    /// No decode's plaintext buffer is freed while the pass runs, the pass
    /// keeping each for the next decode, so the buffers never outnumber the
    /// decodes charged here (`docs/design/decisions.md`, "D124") but across a
    /// chain's reset or a fall in the tasks' count (`KD153`). What the frontier holds of theirs is
    /// [`Self::taking_bytes`].
    ///
    /// Deficiency register: `deficiency: KD148` — no term charges what the
    /// allocator keeps of a buffer a task outgrows as it grows — a
    /// speculation's input, its sinks, a decode's events — the way mimalloc
    /// commits a freed page for its purge delay and glibc serves the next
    /// allocation from a thread's arena, trimming only past its threshold.
    /// What a task outgrows is under what it ends up holding, so it is up to
    /// as much again of those terms; they hold little on every file
    /// `gzip-resident` reads. **(c) unowned**; promoted by a reading over a
    /// file whose speculations fill their sinks.
    pub(super) const fn task_bytes(self) -> u64 {
        let (reach, limit) = (self.bytes.get(), self.limit);
        let feed = if reach > INPUT_CHUNK { reach } else { INPUT_CHUNK };
        let speculation = pgdt_gzip_seek::ReachTask::speculation_bytes(reach, limit, feed);
        let decode = pgdt_gzip_seek::ReachTask::decode_bytes(limit);
        let running = if speculation > decode { speculation } else { decode };
        let (decodes, guesses) = (DECODES_A_TASK as u64, GUESSES_A_TASK as u64);
        let held = decodes * decode + guesses * pgdt_gzip_seek::ReachTask::GUESS_BYTES;
        running + held + INPUT_CHUNK
    }

    /// What the frontier holds of what tasks decoded, beside a pass's own: the
    /// decode it serves, and the window at the chain's end, which the next decode
    /// begins with.
    pub(super) const fn taking_bytes(self) -> u64 {
        pgdt_gzip_seek::ReachTask::decode_bytes(self.limit) + pgdt_gzip_seek::WINDOW_SIZE as u64
    }

    /// How many pieces a fetched pass's download may hold with `tasks` run
    /// ahead, two a worker: the piece the frontier stands in, twice as many
    /// reaches ahead of it as tasks run — how far ahead its speculations are
    /// handed out (`pgdt_gzip_seek::Parallel::speculation_through`) — and the piece
    /// after the last, where its speculation stops (`Download::last_reach`).
    #[cfg(any(feature = "http", test))]
    pub(super) const fn download_pieces(tasks: usize) -> u64 {
        2 * (tasks as u64 + 1)
    }

    /// What a fetched pass's download holds beside the frontier, and again beside
    /// each task: two pieces of a reach each ([`Reaches::download_pieces`]).
    #[cfg(any(feature = "http", test))]
    pub(super) const fn download_bytes(self) -> u64 {
        2 * self.bytes.get()
    }
}

/// The frontier's decode: the parallel pass, the tasks running ahead of it
/// where its feed runs any, and the download a fetched one reads.
pub(crate) struct Frontier {
    pass: pgdt_gzip_seek::Parallel,
    /// The compressed file's length, told at the open: what its reaches are cut
    /// from.
    stored_size: u64,
    ahead: Option<Ahead>,
    #[cfg(any(feature = "http", test))]
    download: Option<Arc<Download>>,
    /// How many steps stood waiting for a decode, and of those, how many the
    /// frontier ran itself, no blocking thread having started it.
    #[cfg(test)]
    waits: (usize, usize),
}

impl Frontier {
    /// The frontier `pass` is, over a file `stored_size` bytes long.
    pub(super) fn new(pass: pgdt_gzip_seek::Parallel, stored_size: u64) -> Frontier {
        Frontier {
            pass,
            stored_size,
            ahead: None,
            #[cfg(any(feature = "http", test))]
            download: None,
            #[cfg(test)]
            waits: (0, 0),
        }
    }

    /// A step of the pass, the tasks' results it can use handed to it first
    /// and the tasks it has room for handed out, and the task it stands
    /// waiting for where its read is to await it: a pulled frontier waits
    /// here, so its next step goes on with the result.
    fn read(
        &mut self,
        input: &[u8],
        out: &mut [u8],
    ) -> Result<(pgdt_gzip_seek::ParallelStep, Option<pgdt_gzip_seek::TaskId>)> {
        self.release();
        let last = self.last_reach();
        if let Some(ahead) = &mut self.ahead {
            ahead.reap(&mut self.pass);
            ahead.top_up(&mut self.pass, last);
        }
        let step = self.pass.read(input, out).map_err(gzip_error)?;
        self.release();
        let Some(id) = step.wait else { return Ok((step, None)) };
        #[cfg(test)]
        {
            self.waits.0 += 1;
        }
        match &mut self.ahead {
            Some(ahead) if ahead.pulls() => {
                let _ran_here = ahead.wait_for(id, &mut self.pass)?;
                #[cfg(test)]
                {
                    self.waits.1 += usize::from(_ran_here);
                }
                Ok((step, None))
            }
            Some(ahead) => {
                ahead.awaitable(id)?;
                Ok((step, Some(id)))
            }
            None => Err(unrun(id)),
        }
    }

    /// Drop what the download holds behind where the frontier now stands.
    fn release(&self) {
        #[cfg(any(feature = "http", test))]
        if let Some(download) = &self.download {
            download.release_before(self.pass.compressed_position());
        }
    }

    /// The last reach a speculation may be handed out on: any on a local
    /// file, one the download's room holds on a fetched one.
    fn last_reach(&self) -> u64 {
        #[cfg(any(feature = "http", test))]
        if let Some(download) = &self.download {
            return download.last_reach();
        }
        u64::MAX
    }

    /// How many reaches' decodes the frontier has taken from a task.
    #[cfg(test)]
    pub(super) fn taken(&self) -> u64 {
        self.pass.taken()
    }

    /// How many steps stood waiting for a decode, and how many of those
    /// decodes the frontier ran itself.
    #[cfg(test)]
    pub(super) fn waits(&self) -> (usize, usize) {
        self.waits
    }

    /// What a read does before it steps, with no step: every result that has
    /// come back handed to the pass, and the tasks it has room for handed
    /// out. Answers how many decodes the pass then holds for the frontier,
    /// and how many tasks are still running, so a test can wait for a
    /// decode to land rather than race the frontier to it.
    #[cfg(test)]
    pub(super) fn settle(&mut self) -> (usize, usize) {
        self.release();
        let last = self.last_reach();
        let Some(ahead) = &mut self.ahead else { return (self.pass.ready(), 0) };
        ahead.reap(&mut self.pass);
        ahead.top_up(&mut self.pass, last);
        (self.pass.ready(), ahead.running)
    }
}

impl Decode for Frontier {
    fn position(&self) -> u64 {
        self.pass.position()
    }

    fn compressed_position(&self) -> u64 {
        self.pass.compressed_position()
    }

    /// A step standing waiting for a task has waited for it, or says its read
    /// is to await it, so it needs no input to go on.
    fn step(&mut self, input: &[u8], out: &mut [u8]) -> Result<Step> {
        let (step, waits) = self.read(input, out)?;
        Ok(Step {
            produced: step.progress.produced,
            checkpoint: step.checkpoint.map(|c| c.bit / 8),
            parcel: step.checkpoint.map(|c| parcel_opens(c.bit)),
            moved: !step.needs_input(),
            waits: waits.is_some(),
        })
    }

    /// A step may hand out a reach's plaintext, or move past one, with no
    /// compressed input at all.
    fn steps_without_input(&self) -> bool {
        true
    }
}

impl ForwardDecode for Frontier {
    type Index = pgdt_gzip_seek::Index;

    fn window(&self) -> &[u8] {
        self.pass.window()
    }

    fn withdraw(&mut self) {
        self.pass.withdraw();
    }

    /// The count of tasks, and a fetched download's room with it, set at each
    /// read, so they follow the runs registered then; what the tasks read and
    /// the runtime they run on, at the first lift with any. None is the serial
    /// pass.
    fn lift(&mut self, lift: &Lift) {
        #[cfg(any(feature = "http", test))]
        if let Reads::Fetched(download) = &lift.reads {
            download.set_room(Reaches::download_pieces(lift.tasks));
            self.download = Some(Arc::clone(download));
        }
        if lift.tasks == 0 && self.ahead.is_none() {
            return;
        }
        let ahead = self.ahead.get_or_insert_with(|| {
            let (landing, landed) = mpsc::channel();
            Ahead {
                reads: lift.reads.clone(),
                stored_size: self.stored_size,
                runtime: lift.runtime.clone(),
                notify: Arc::clone(&lift.landed),
                tasks: 0,
                seats: lift.seats.clone(),
                running: 0,
                landing,
                landed,
                unstarted: BTreeMap::new(),
                failed: BTreeSet::new(),
            }
        });
        ahead.tasks = lift.tasks;
        ahead.seats = lift.seats.clone();
    }

    fn index(&self) -> Self::Index {
        self.pass.index()
    }

    fn finish(self) -> Result<Self::Index> {
        self.pass.finish().map_err(gzip_error)
    }
}

/// The tasks running ahead of the frontier, and the channel their results
/// come back on.
struct Ahead {
    reads: Reads,
    stored_size: u64,
    runtime: tokio::runtime::Handle,
    notify: Arc<Notify>,
    /// How many may run at once.
    tasks: usize,
    /// Where each takes its thread.
    seats: Seats,
    running: usize,
    landing: mpsc::Sender<Landed>,
    landed: mpsc::Receiver<Landed>,
    /// Each task handed out, until its result lands: empty once a blocking
    /// thread, a fetched feed's async task or the frontier has taken it to run.
    unstarted: BTreeMap<pgdt_gzip_seek::TaskId, Slot>,
    /// Tasks that panicked, which the pass would otherwise wait for forever.
    failed: BTreeSet<pgdt_gzip_seek::TaskId>,
}

/// A task handed out and the thread it has, taken by whichever runs it first:
/// the frontier, whose own thread it then is, gives the task's back.
type Slot = Arc<Mutex<Option<(pgdt_gzip_seek::ReachTask, TaskSeat)>>>;

/// What a task came back with.
enum Landed {
    Done(pgdt_gzip_seek::ReachDone),
    Failed(pgdt_gzip_seek::TaskId),
}

impl Ahead {
    /// Whether the tasks read a local file, so a wait is made here.
    fn pulls(&self) -> bool {
        matches!(self.reads, Reads::Pulled(_))
    }

    /// Hand the pass every result that has come back.
    fn reap(&mut self, pass: &mut pgdt_gzip_seek::Parallel) {
        while let Ok(landed) = self.landed.try_recv() {
            self.land(landed, pass);
        }
    }

    /// Hand out tasks while fewer than `tasks` run and the dump's readers leave
    /// each a thread ([`Seats::take`]): a decode while the pass
    /// has fewer than [`DECODES_A_TASK`] times that many handed out or held
    /// for the frontier, and otherwise a speculation, on a reach at or before
    /// `last`, while it has fewer than [`GUESSES_A_TASK`] times as many
    /// handed out or guesses held ([`Reaches::task_bytes`]).
    ///
    /// None is handed out from when a speculation finds nothing until the
    /// frontier next crosses a block or member start
    /// (`docs/design/decisions.md`, "D125"), so over a member whose writer ends no block before its last
    /// only the speculations handed out before the first lands run, and the
    /// pass is read at its serial pace at every count (`gzip-first-pass`).
    fn top_up(&mut self, pass: &mut pgdt_gzip_seek::Parallel, last: u64) {
        while self.running < self.tasks {
            let Some(seat) = self.seats.take() else { return };
            let decode = match pass.decodes_pending() < DECODES_A_TASK * self.tasks {
                true => pass.decode_task(),
                false => None,
            };
            let task =
                decode.or_else(|| match pass.guesses_pending() < GUESSES_A_TASK * self.tasks {
                    true => pass.speculation_through(last),
                    false => None,
                });
            let Some(task) = task else { return };
            self.spawn(task, seat);
        }
    }

    /// Wait for task `id`'s result, handing the pass every result that comes
    /// back meanwhile — or run it here where no blocking thread has started
    /// it, so a wait never rests on a thread the runtime has yet to give:
    /// answers whether it ran here.
    fn wait_for(
        &mut self,
        id: pgdt_gzip_seek::TaskId,
        pass: &mut pgdt_gzip_seek::Parallel,
    ) -> Result<bool> {
        let Some(slot) = self.unstarted.get(&id) else {
            // Not handed out, or landed: the pass waits for a landed task
            // only where it failed, its result never handed over.
            self.outcome(id)?;
            return Err(unrun(id));
        };
        let stream = match &self.reads {
            Reads::Pulled(stream) => Arc::clone(stream),
            #[cfg(any(feature = "http", test))]
            Reads::Fetched(_) => unreachable!("only a pulled frontier waits where it stands"),
        };
        if let Some((task, seat)) = take(slot) {
            drop(seat);
            let landed = run_caught(task, &*stream, self.stored_size);
            self.land(landed, pass);
            return self.outcome(id).map(|()| true);
        }
        loop {
            let landed = self.landed.recv().map_err(|_| unrun(id))?;
            if self.land(landed, pass) == id {
                return self.outcome(id).map(|()| false);
            }
        }
    }

    /// Whether a read may await task `id`: one handed out and not yet
    /// landed, its result then coming back on the channel. A landed one the
    /// pass still waits for failed.
    fn awaitable(&self, id: pgdt_gzip_seek::TaskId) -> Result<()> {
        if self.unstarted.contains_key(&id) {
            return Ok(());
        }
        self.outcome(id)?;
        Err(unrun(id))
    }

    /// What task `id`, landed, came to: its failure where it panicked.
    fn outcome(&self, id: pgdt_gzip_seek::TaskId) -> Result<()> {
        match self.failed.contains(&id) {
            true => Err(Error::Io(std::io::Error::other(
                "a task of this gzip file's first pass failed before its result came back",
            ))),
            false => Ok(()),
        }
    }

    /// Hand the pass one result, answering which task it came from.
    fn land(
        &mut self,
        landed: Landed,
        pass: &mut pgdt_gzip_seek::Parallel,
    ) -> pgdt_gzip_seek::TaskId {
        self.running -= 1;
        let id = match landed {
            Landed::Done(done) => {
                let id = done.id();
                pass.done(done);
                id
            }
            Landed::Failed(id) => {
                self.failed.insert(id);
                id
            }
        };
        self.unstarted.remove(&id);
        id
    }

    /// Run `task` where its feed's tasks run, its result sent back: on a
    /// blocking thread of its own unless the frontier has taken it to run
    /// first, or on the runtime over the download, each piece decoded on a
    /// blocking thread.
    fn spawn(&mut self, task: pgdt_gzip_seek::ReachTask, seat: TaskSeat) {
        let (stored_size, landing, notify) =
            (self.stored_size, self.landing.clone(), Arc::clone(&self.notify));
        let id = task.id();
        let slot: Slot = Arc::new(Mutex::new(Some((task, seat))));
        let ours = Arc::clone(&slot);
        self.unstarted.insert(id, slot);
        self.running += 1;
        // Detached: a result nobody waits for any more lands in a channel
        // whose receiver may be gone, and is dropped.
        match &self.reads {
            Reads::Pulled(stream) => {
                let stream = Arc::clone(stream);
                drop(self.runtime.spawn_blocking(move || {
                    if let Some((task, seat)) = take(&ours) {
                        let landed = run_caught(task, &*stream, stored_size);
                        drop(seat);
                        let _ = landing.send(landed);
                        notify.notify_one();
                    }
                }));
            }
            #[cfg(any(feature = "http", test))]
            Reads::Fetched(download) => {
                let download = Arc::clone(download);
                drop(self.runtime.spawn(async move {
                    if let Some((task, seat)) = take(&ours) {
                        let landed = run_downloaded(task, &download).await;
                        drop(seat);
                        let _ = landing.send(landed);
                        notify.notify_one();
                    }
                }));
            }
        }
    }
}

/// The task in `slot`, where nothing has taken it yet.
fn take(slot: &Slot) -> Option<(pgdt_gzip_seek::ReachTask, TaskSeat)> {
    slot.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// `task` fed from the download until it is done, each piece it is handed
/// decoded on a blocking thread, a panic landing as its failure. A piece the
/// download refuses or fails to fetch leaves it unfinished, so it hands back
/// nothing and the frontier meets those bytes, and the failure, itself.
#[cfg(any(feature = "http", test))]
async fn run_downloaded(mut task: pgdt_gzip_seek::ReachTask, download: &Download) -> Landed {
    let id = task.id();
    while let Some(at) = task.wants() {
        let Ok(Some(bytes)) = download.read(at).await else { break };
        let ended = bytes.is_empty();
        match tokio::task::spawn_blocking(move || {
            task.supply(&bytes);
            task
        })
        .await
        {
            Ok(supplied) => task = supplied,
            Err(_) => return Landed::Failed(id),
        }
        if ended && task.wants() == Some(at) {
            break;
        }
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| task.finish())) {
        Ok(done) => Landed::Done(done),
        Err(_) => Landed::Failed(id),
    }
}

/// `task` run to its result, a panic landing as its failure.
fn run_caught(
    task: pgdt_gzip_seek::ReachTask,
    stream: &dyn Positioned,
    stored_size: u64,
) -> Landed {
    let id = task.id();
    let run = std::panic::AssertUnwindSafe(|| run_task(task, stream, stored_size));
    match std::panic::catch_unwind(run) {
        Ok(done) => Landed::Done(done),
        Err(_) => Landed::Failed(id),
    }
}

/// `task` fed from `stream` until it is done. A read that fails leaves it
/// unfinished, so it hands back nothing and the frontier meets those bytes,
/// and the failure, itself.
fn run_task(
    mut task: pgdt_gzip_seek::ReachTask,
    stream: &dyn Positioned,
    stored_size: u64,
) -> pgdt_gzip_seek::ReachDone {
    let mut buf = Vec::new();
    while let Some(at) = task.wants() {
        let want = INPUT_CHUNK.min(stored_size.saturating_sub(at)) as usize;
        buf.resize(want, 0);
        let Ok(got) = stream.read_at(at, &mut buf) else { break };
        task.supply(&buf[..got]);
        if got == 0 && task.wants() == Some(at) {
            break;
        }
    }
    task.finish()
}

/// The pass waiting for a task this frontier never ran: a defect, refused
/// rather than waited on forever.
fn unrun(id: pgdt_gzip_seek::TaskId) -> Error {
    Error::Io(std::io::Error::other(format!(
        "this gzip file's first pass waits for the task on reach {} that nothing runs",
        id.reach()
    )))
}
