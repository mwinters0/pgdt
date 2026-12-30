//! The worker pool under a bulk range read: one fetcher, N decoders, one queue.
//!
//! [`Pool`] is what [`RangeRead`](crate::RangeRead) runs on at two workers and
//! above; at one worker there is no pool at all and the calling thread does
//! everything, which is the shape `src/range.rs` describes. Nothing here is
//! public: the pool is an implementation of a delivery contract that does not
//! change with the worker count, and the only thing a caller sees of it is that
//! the bytes arrive sooner.
//!
//! See `docs/design/decisions.md`, "D255", "D256" and "D257".
//!
//! ```text
//!        fetch stage                 work queue            decoders
//!   ┌──────────────────┐        ┌────────────────┐      ┌──────────────┐
//!   │ source.read_at   │ window │ sync_channel(1)│ ───► │ decode_into  │
//!   │ ascending, one   │ ─────► │  shared, FIFO  │      │ into a slot  │
//!   │ block at a time  │        └────────────────┘      └──────┬───────┘
//!   └──────────────────┘                                       │ (seq, slot)
//!                          ┌────────────────────┐              ▼
//!            free slots ◄──┤  the delivery head  │◄──── results (unordered)
//!         (exactly N of ──►│  RangeRead::read    │
//!          them, reused)   └────────────────────┘
//! ```
//!
//! Five properties are the whole of it, and each is a decision rather than an
//! implementation detail:
//!
//! * **One fetcher, ascending.** Every source read the pool makes is for one
//!   block's own compressed extent, and the reads go in ascending file order.
//! * **One block is one unit of work**, drawn from a shared queue rather than
//!   cut per worker up front.
//! * **Exactly N decoded slots, reused.** They are handed out by a free list
//!   pre-filled with N buffers, so a worker whose slot is not yet drained cannot
//!   start another block — and **a worker takes its slot before it takes
//!   work**, which is what keeps exactly-N from deadlocking against the reorder
//!   buffer. [`decode`] carries the invariant.
//! * **The delivery head holds none of them while it waits.** It hands its
//!   spent slot back before asking for the next block, so all N circulate for
//!   the length of every wait. `Pool::slots_while_waiting` is that property as
//!   ordinary state.
//! * **Drop cancels, and the join is bounded by one block's decode or one
//!   block's fetch.** Workers poll the cancel flag before each decoder call,
//!   the fetcher between blocks.
//!
//!   Deficiency register: `deficiency: KD237` — a worker decodes out of a
//!   window that lends the block's whole compressed tail, into room for its
//!   whole plaintext, and either backend takes both in one call, so the poll
//!   falls once, ahead of it, and dropping a handle mid-block waits out the
//!   block, 128 MiB of plaintext where `xz -T` was told that size. **(c)
//!   unowned**; promoted by a caller whose drop must return sooner than a
//!   block. The fix is a bound on the room offered a call.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::error::{Error, Result};
use crate::source::CompressedSource;
use crate::task::BlockTask;
use crate::window::Window;

/// One block's compressed bytes, on their way from the fetcher to a decoder.
type Fetched = (usize, BlockTask, Window<Vec<u8>>);

/// One block's plaintext, or the fault that stopped it, on its way to the head.
type Decoded = (usize, Result<Vec<u8>>);

/// What one of the pool's threads runs.
type Job = Box<dyn FnOnce() + Send>;

/// How deep the work queue is, beyond what the workers and the fetcher hold.
///
/// The plan charges **N + 2** compressed windows and this is where the two
/// come from: one sits in this queue while the fetcher fills the next.
///
/// So this constant and `RangePlan`'s window term are one decision written
/// twice, and they move together: a deeper queue that the plan does not charge
/// for makes the footprint understate. `docs/design/decisions.md`, "D254".
const QUEUE_DEPTH: usize = 1;

/// The threads under one bulk range read, and the channels between them.
pub(crate) struct Pool {
    /// Decoded blocks and faults, in whatever order they finished.
    ///
    /// `Option` so that [`Pool::drop`] can hang it up before joining. The
    /// channel is unbounded, so no send blocks; once the receiver is gone a
    /// worker's next send fails and the worker exits.
    results: Option<Receiver<Decoded>>,
    /// Where a drained slot goes back to. Dropping it releases every worker
    /// waiting for one.
    free: Option<Sender<Vec<u8>>>,
    /// Results that arrived ahead of the delivery head, keyed by block sequence.
    ///
    /// Bounded by the slot count, since a worker cannot start a block without a
    /// slot and every slot in here is one the head has not drained.
    ahead: BTreeMap<usize, Result<Vec<u8>>>,
    /// Set by [`Pool::drop`]. Polled by the workers inside the decode loop and
    /// by the fetcher between blocks.
    cancel: Arc<AtomicBool>,
    /// The fetcher first, then the decoders.
    threads: Vec<JoinHandle<()>>,
    /// How many of the N slots the delivery head is holding right now: those
    /// [`Pool::take`] has handed out and [`Pool::recycle`] has not had back.
    ///
    /// Never more than one, and zero while the head waits, because it hands its
    /// spent slot back before asking for the next block. It is a count rather
    /// than a flag so that the accounting is the pool's own — a flag the head
    /// set would say what the head believes rather than what it has returned.
    head_slots: usize,
    /// The fewest slots the pool had to work with at a moment the delivery head
    /// went to the decoders for a block. `usize::MAX` until it has gone once.
    ///
    /// N where the head hands its spent slot back before waiting, and N − 1
    /// where it holds it across the wait (`docs/design/decisions.md`, "D256").
    /// Read by `src/range.rs`'s own tests, which are the only thing that can
    /// see it.
    slots_while_waiting: usize,
    /// How many decoders were actually started, which is also how many slots
    /// the free list circulates.
    workers: usize,
}

impl Pool {
    /// Start a fetcher and up to `workers` decoders over `tasks`.
    ///
    /// `None` where the pool could not be built — its fetcher would not start, or
    /// none of its decoders — in which case the caller runs the one-worker path, which needs
    /// no threads and delivers the same bytes. **A pool that cannot be built is
    /// a slower read and never an error** (`docs/design/decisions.md`, "D257").
    ///
    /// `slot_len` is the plan's `decoded_slot_bytes()`, and the free list is
    /// pre-filled with empty buffers that each worker grows once — so a read
    /// dropped or faulted before a worker takes a block never allocates its slot.
    // xz: XZ14 — workers start on std's default 2 MiB stack, which an `xz4rust`
    // decoder's construction needs tens of KB of
    pub(crate) fn spawn<S>(
        source: S,
        tasks: Arc<[BlockTask]>,
        workers: usize,
        slot_len: usize,
    ) -> Option<Pool>
    where
        S: CompressedSource + Send + 'static,
    {
        Self::spawn_on(start_thread, source, tasks, workers, slot_len)
    }

    /// [`Pool::spawn`] over a chosen way to start a thread, so that a machine
    /// that will not start one is reachable from a test.
    fn spawn_on<S>(
        start: impl Fn(String, Job) -> std::io::Result<JoinHandle<()>>,
        source: S,
        tasks: Arc<[BlockTask]>,
        workers: usize,
        slot_len: usize,
    ) -> Option<Pool>
    where
        S: CompressedSource + Send + 'static,
    {
        let cancel = Arc::new(AtomicBool::new(false));
        let faulted = Arc::new(AtomicBool::new(false));
        let (work_tx, work_rx) = sync_channel::<Fetched>(QUEUE_DEPTH);
        let (results_tx, results_rx) = std::sync::mpsc::channel::<Decoded>();
        let (free_tx, free_rx) = std::sync::mpsc::channel::<Vec<u8>>();

        let fetcher = {
            let tasks = Arc::clone(&tasks);
            let cancel = Arc::clone(&cancel);
            let faulted = Arc::clone(&faulted);
            let results = results_tx.clone();
            let job = move || fetch(&source, &tasks, &work_tx, &results, &cancel, &faulted);
            start("xz-seek-fetch".to_owned(), Box::new(job)).ok()?
        };

        let work_rx = Arc::new(Mutex::new(work_rx));
        let free_rx = Arc::new(Mutex::new(free_rx));
        let mut threads = vec![fetcher];
        for i in 0..workers {
            let work_rx = Arc::clone(&work_rx);
            let free_rx = Arc::clone(&free_rx);
            let results = results_tx.clone();
            let cancel = Arc::clone(&cancel);
            let faulted = Arc::clone(&faulted);
            let job = move || decode(&work_rx, &free_rx, &results, &cancel, &faulted, slot_len);
            match start(format!("xz-seek-decode-{i}"), Box::new(job)) {
                Ok(handle) => threads.push(handle),
                // Whatever the machine would give is what runs. One decoder is
                // still a pool — a fetch stage overlapping a decode — and it is
                // strictly less memory than the plan reported.
                Err(_) => break,
            }
        }
        // The last sender in this scope: without dropping it, the head's
        // `recv` in `Pool::take` could never see every worker gone.
        drop(results_tx);
        // And the queue's receiver, which the decoders alone hold from here:
        // with none of them left, a fetcher's send into a full queue fails
        // rather than waiting, and the join that follows returns.
        drop(work_rx);

        let started = threads.len() - 1;
        let mut pool = Pool {
            results: Some(results_rx),
            free: Some(free_tx),
            ahead: BTreeMap::new(),
            cancel,
            threads,
            head_slots: 0,
            slots_while_waiting: usize::MAX,
            workers: started,
        };
        if started == 0 {
            // The fetcher alone delivers nothing. Dropping the pool joins it.
            return None;
        }
        for _ in 0..started {
            pool.recycle_raw(Vec::new());
        }
        Some(pool)
    }

    /// How many decoders are running.
    ///
    /// Normally the plan's worker count; fewer where the machine declined to
    /// start a thread, which is a slower read and never a wrong one.
    pub(crate) fn workers(&self) -> usize {
        self.workers
    }

    /// The fewest slots this pool has had to work with while the delivery head
    /// waited on it.
    ///
    /// `workers()` where the head releases its spent slot before waiting, and
    /// one less where it does not — the difference between N overlapping
    /// decodes and N − 1, asserted rather than left to a wall clock. `None`
    /// before the head has waited at all, which is before the first
    /// [`Pool::take`]: nothing is stashed until the head has waited once.
    #[cfg(test)]
    pub(crate) fn slots_while_waiting(&self) -> Option<usize> {
        (self.slots_while_waiting != usize::MAX).then_some(self.slots_while_waiting)
    }

    /// The plaintext of block `seq`, blocking until it arrives.
    ///
    /// Results arrive in whatever order the decoders finish, so anything that
    /// is not the block at the delivery head is stashed and returned later.
    /// **Ordered delivery is here and nowhere else**: no worker knows or cares
    /// what the head is waiting for.
    pub(crate) fn take(&mut self, seq: usize, task: &BlockTask) -> Result<Vec<u8>> {
        if let Some(done) = self.ahead.remove(&seq) {
            return self.hand_to_head(done);
        }
        // The head is about to wait on the decoders, which is the one moment
        // the slot accounting is about: every slot the head is not holding is
        // one a worker can be decoding into for the length of this wait.
        self.slots_while_waiting =
            self.slots_while_waiting.min(self.workers.saturating_sub(self.head_slots));
        loop {
            // The borrow of the results channel ends with this statement, so
            // the stash below is a plain `&mut self` again.
            let received = match self.results.as_ref() {
                Some(results) => results.recv(),
                None => return Err(lost(task)),
            };
            match received {
                Ok((got, done)) if got == seq => return self.hand_to_head(done),
                Ok((got, done)) => {
                    self.ahead.insert(got, done);
                }
                // Every sender is gone — the fetcher and every decoder have
                // exited — and the block never came. The fetcher issues work
                // ascending, so every sequence at or below a fault has been
                // dispatched, and every one of those sends a result, a
                // panicked decoder's included. Only a fetcher that panicked, in
                // the caller's own source, leaves a block undispatched and
                // unsaid.
                Err(_) => return Err(lost(task)),
            }
        }
    }

    /// Note that a block is on its way to the delivery head, which now holds
    /// the slot it arrived in.
    ///
    /// A fault hands the head nothing, so the count moves only on the `Ok` arm.
    fn hand_to_head(&mut self, done: Result<Vec<u8>>) -> Result<Vec<u8>> {
        self.head_slots += usize::from(done.is_ok());
        done
    }

    /// Hand a drained slot back, so a worker can start another block.
    ///
    /// The head calls this **before** asking for its next block, so the slot is
    /// back in circulation for the whole of the wait. Only a slot this pool
    /// handed out reaches here: the handle's own first buffer is not one of the
    /// N, and recycling it would grow the pool by one and make the plan's
    /// footprint understate — `RangeRead::take_from_pool` is where that is
    /// known, since the handle is what allocated it.
    pub(crate) fn recycle(&mut self, slot: Vec<u8>) {
        self.recycle_raw(slot);
        self.head_slots = self.head_slots.saturating_sub(1);
    }

    fn recycle_raw(&mut self, slot: Vec<u8>) {
        if let Some(free) = self.free.as_ref() {
            let _ = free.send(slot);
        }
    }
}

/// Start one of the pool's threads.
fn start_thread(name: String, job: Job) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name(name).spawn(job)
}

/// The error a block a thread of the pool panicked over is reported as: the
/// caller's source failing rather than the file being damaged, because the file
/// is not what went wrong.
fn lost(task: &BlockTask) -> Error {
    Error::Io {
        compressed_offset: task.compressed_range().start,
        source: std::io::Error::other(
            "xz-seek: the bulk read's threads stopped before delivering this block",
        ),
    }
}

/// Cancellation is `Drop`, and `Drop` is the only cancellation.
///
/// **It must not panic** (`docs/design/decisions.md`, "D257"). So a fetcher
/// that panicked is joined and its panic discarded, the delivery head having
/// had it as an error: unwinding into the dropper turns one bug into two.
///
/// The order matters. Setting the flag alone wakes nobody — a thread parked in
/// `recv` is not polling anything — so both channel ends the handle owns are
/// hung up first: the free list, which releases a worker waiting for a slot,
/// and the results channel, which fails a worker's send. The fetcher notices
/// the flag between blocks and drops the work queue behind it, which releases
/// the rest.
impl Drop for Pool {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.free = None;
        self.results = None;
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// The fetch stage: one block's compressed extent at a time, ascending.
///
/// It is the only thing in the pool that touches the caller's source
/// (`docs/design/decisions.md`, "D255").
fn fetch<S: CompressedSource>(
    source: &S,
    tasks: &[BlockTask],
    work: &SyncSender<Fetched>,
    results: &Sender<Decoded>,
    cancel: &AtomicBool,
    faulted: &AtomicBool,
) {
    // The source's *own* size, not the table's. A window is told the file size
    // so that a read running off the end of the file short-returns where the
    // file would — which is how a truncated file reaches `Truncated` here
    // exactly as it does on the seeking path, instead of arriving as a window
    // that refuses a read it should have answered short.
    let file_size = match source.size() {
        Ok(size) => size,
        Err(e) => {
            faulted.store(true, Ordering::Relaxed);
            let _ = results.send((0, Err(Error::Io { compressed_offset: 0, source: e })));
            return;
        }
    };

    for (seq, task) in tasks.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) || faulted.load(Ordering::Relaxed) {
            return;
        }
        // A fresh `Vec` per block: the fetcher allocates one window per block
        // and drops it once its decoder is done with it, because `workers + 2`
        // of them circulate. The one-worker path hands the same call its
        // previous buffer back, which is re-allocated after any block shorter
        // than the range's largest.
        //
        // A short fetch is the file ending early, and it is left to the decode
        // to say so: the window short-returns exactly where the file does, and
        // `Truncated` is raised with the offset the seeking path would name.
        let window = match task.fetch_window(source, file_size, Vec::new()) {
            Ok(window) => window,
            Err(e) => {
                faulted.store(true, Ordering::Relaxed);
                let _ = results.send((seq, Err(e)));
                return;
            }
        };
        if work.send((seq, *task, window)).is_err() {
            return;
        }
    }
}

/// One decoder: take a slot, take work, fill the slot, hand it on.
///
/// **The slot is taken first, and the order is what keeps the pool from
/// deadlocking** (`docs/design/decisions.md`, "D256"). It makes *"dequeued"*
/// imply *"holds a slot"*, and the queue is FIFO over an ascending sequence, so
/// the block at the head is either already being decoded by a worker that can
/// finish or is still in a queue that an idle worker — slot in hand — will draw
/// from.
///
/// **It never reads `faulted`.** By the same FIFO argument a block already
/// taken is a block the delivery head may still be waiting for; abandoning it
/// on someone else's fault is the same deadlock by another route. What the
/// fault does is stop the *fetcher*, which is what "fetching and decoding past
/// the fault stop as soon as it is found" costs to do safely.
///
/// **A panic over a block is that block's fault**, sent like any other
/// ("D257"). Unsent, it would leave the head waiting for good: the survivors
/// park for a slot the dead decoder took with it, and theirs are the senders
/// whose hanging up would have told the head.
fn decode(
    work: &Mutex<Receiver<Fetched>>,
    free: &Mutex<Receiver<Vec<u8>>>,
    results: &Sender<Decoded>,
    cancel: &AtomicBool,
    faulted: &AtomicBool,
    slot_len: usize,
) {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let Ok(mut slot) = recv(free) else {
            return;
        };
        let Ok((seq, task, window)) = recv(work) else {
            return;
        };
        // Nothing the closure borrows is read after a panic: the slot and the
        // window go with the thread.
        let decoded = catch_unwind(AssertUnwindSafe(|| {
            if slot.len() < slot_len {
                // `vec![0u8; n]` reaches `alloc_zeroed`, where growing an empty
                // `Vec` writes the zeros a byte at a time in an unoptimized
                // build.
                slot = vec![0u8; slot_len];
            }
            task.decode_into_until(&window, &mut slot, Some(cancel))
        }));
        match decoded.unwrap_or_else(|_| Err(lost(&task))) {
            Ok(true) => {
                if results.send((seq, Ok(slot))).is_err() {
                    return;
                }
            }
            // Cancelled between decoder calls. Nothing is owed off a dropped
            // handle, so the slot and the window go with the thread.
            Ok(false) => return,
            Err(e) => {
                faulted.store(true, Ordering::Relaxed);
                let _ = results.send((seq, Err(e)));
                return;
            }
        }
    }
}

/// Receive from a queue shared by every worker.
///
/// A poisoned lock is taken anyway: the mutex guards a channel endpoint, which
/// a panic while parked in `recv` cannot leave half-modified, and refusing to
/// take it would turn one worker's bug into a hung pool.
fn recv<T>(queue: &Mutex<Receiver<T>>) -> std::result::Result<T, ()> {
    let guard = match queue.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    guard.recv().map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Backend;
    use crate::backend::COMPILED;
    use crate::check::{Check, Verify};
    use crate::decode::DEFAULT_MEMLIMIT;
    use crate::table::BlockEntry;
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Duration;

    /// How long a pool that should have ended is given before it is called
    /// hung.
    const HUNG: Duration = Duration::from_secs(60);

    /// What `body` answers, or a failure where it never does: the faults under
    /// test are hangs, which would otherwise hold the suite.
    fn unless_hung<T: Send + 'static>(what: &str, body: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        let run = std::thread::spawn(move || tx.send(body()));
        match rx.recv_timeout(HUNG) {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Timeout) => panic!("{what}: hung"),
            Err(RecvTimeoutError::Disconnected) => {
                std::panic::resume_unwind(run.join().expect_err("the body said nothing"))
            }
        }
    }

    /// `many-blocks.xz`, its blocks, and the check its one stream declares.
    fn many_blocks() -> (Vec<u8>, Vec<BlockEntry>, Check) {
        let dir = pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds");
        let bytes = std::fs::read(dir.join("many-blocks.xz")).expect("the fixture reads");
        let table = crate::walk(&bytes.as_slice()).expect("the fixture walks");
        (bytes, table.blocks, table.streams[0].check)
    }

    fn tasks(blocks: &[BlockEntry], check: Check, backend: Backend) -> Arc<[BlockTask]> {
        blocks
            .iter()
            .map(|block| BlockTask::new(*block, check, Verify::Full, DEFAULT_MEMLIMIT, backend))
            .collect()
    }

    fn slot_len(blocks: &[BlockEntry]) -> usize {
        blocks.iter().map(|block| block.uncompressed_size).max().expect("a block") as usize
    }

    /// The fixture's bytes, saying as each read of them begins.
    struct Announced {
        bytes: Vec<u8>,
        began: Sender<()>,
    }

    impl CompressedSource for Announced {
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
            let _ = self.began.send(());
            self.bytes.as_slice().read_at(offset, buf)
        }

        fn size(&self) -> std::io::Result<u64> {
            Ok(self.bytes.len() as u64)
        }
    }

    /// A pool no decoder of which would start is no pool, and its fetcher is
    /// joined.
    ///
    /// The decoders are refused only once the fetcher is reading its second
    /// block, past its last look at the cancel flag: the first block fills the
    /// queue, so the second's send has nothing but the receiver's hanging up to
    /// end it.
    #[test]
    fn a_pool_whose_decoders_would_not_start_ends_its_fetcher() {
        let pooled = unless_hung("a pool with no decoder", || {
            let (bytes, blocks, check) = many_blocks();
            let (began, reads) = std::sync::mpsc::channel();
            Pool::spawn_on(
                |name, job| {
                    if name == "xz-seek-fetch" {
                        return start_thread(name, job);
                    }
                    for _ in 0..2 {
                        reads.recv().expect("the fetcher reads two blocks");
                    }
                    Err(std::io::ErrorKind::WouldBlock.into())
                },
                Announced { bytes, began },
                tasks(&blocks, check, COMPILED[0]),
                4,
                slot_len(&blocks),
            )
            .is_some()
        });
        assert!(!pooled, "a pool with no decoder was handed out");
    }

    /// A decoder that panics over a block fails that block, in its turn, and
    /// the survivors neither hang nor are hung.
    ///
    /// The panic is an overflow: the block's check is wrong and its entry
    /// claims plaintext past the last offset there is, so naming the range the
    /// damage ruins overflows. A build without overflow checks names a wrapped
    /// one instead, and the block fails all the same.
    #[test]
    fn a_decoder_that_panics_fails_its_block_and_nothing_hangs() {
        const DAMAGED: usize = 1;
        for &backend in COMPILED {
            let e = unless_hung("a pool with a panicked decoder", move || {
                let (mut bytes, mut blocks, check) = many_blocks();
                let block = &mut blocks[DAMAGED];
                bytes[(block.compressed_offset + block.total_size() - 1) as usize] ^= 1;
                block.uncompressed_offset = u64::MAX;

                let tasks = tasks(&blocks, check, backend);
                let source = Window::new(0, bytes.len() as u64, bytes);
                let mut pool = Pool::spawn(source, Arc::clone(&tasks), 2, slot_len(&blocks))
                    .expect("this machine starts a thread");
                for (seq, task) in tasks.iter().enumerate().take(DAMAGED) {
                    let slot = pool.take(seq, task).expect("the block before it delivers");
                    pool.recycle(slot);
                }
                pool.take(DAMAGED, &tasks[DAMAGED]).expect_err("the block has no plaintext")
            });
            if cfg!(debug_assertions) {
                assert!(matches!(e, Error::Io { .. }), "{backend}: {e}");
            }
        }
    }
}
