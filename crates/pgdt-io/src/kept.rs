//! A reader's own blocking thread: every job its holder sends run in order on
//! one `spawn_blocking`, kept until the holder retires it or drops, so the
//! work stays on one thread, and on the core whose caches hold its state, from
//! one job to the next. A local first pass's async reads keep its
//! frontier on one (`docs/design/decisions.md`, "D126"), and a reader reads
//! and scans its chunks on one ([`ReaderThread`], "D281").
//!
//! **Why a `spawn_blocking` a job would not do**: the runtime's blocking
//! pool wakes one idle thread on a condvar, the one waiting longest in
//! `pgdt`'s build, whose tokio waits on `parking_lot`'s queue — so once other
//! tasks have left threads idle, each job lands on the next of them in turn,
//! each on the core it last ran on; kept, the jobs stay on one thread however
//! many are idle.
//!
//! **What ends the thread** is its channel closing: the holder retiring it,
//! the holder dropped, or the thread's runtime shutting down. The
//! channel's one sender sits in a slot held strongly only by a parked task
//! spawned beside the thread on its runtime, and [`Kept`] sends through a
//! weak reference to it, so a runtime shutting down, which drops every task
//! before its wait for its blocking threads ends
//! (`docs/design/runtime-invariants.md`, "RT28"), closes the channel and the
//! thread leaves once the jobs already queued are run, rather than holding
//! the shutdown up.
//!
//! **A kept thread's heap is fresh where the pool starts a thread for it**,
//! not where it hands over one idle, so under mimalloc's per-thread heaps a
//! reader's first objects can sit at page starts, crowding a few L1 sets. It cost
//! the strict `INSERT` re-read no cycles; a reader bound by L1 is where it
//! would show, read off an IBS recording of its misses.

use std::sync::{Arc, Mutex, Weak, mpsc};

use pgdt_core::{Error, Result};

mod reader;
pub use reader::ReaderThread;

/// One job, run where it is sent.
type Work = Box<dyn FnOnce() + Send>;

/// The kept thread's channel's one sender, taken out to close it.
type Slot = Mutex<Option<mpsc::Sender<Work>>>;

/// The kept thread's channel, as [`Kept`] reaches it: the slot the parked
/// task holds, and that task, for the pass to end it by.
struct Line {
    slot: Weak<Slot>,
    parked: tokio::task::AbortHandle,
}

impl Line {
    /// Queue `work` on the line's thread, or hand it back where the channel
    /// is closed. A send that succeeds is received but where the runtime
    /// shuts down before the thread has started and its pool drops the
    /// thread's task, the channel with it, rather than running it: once
    /// running, the thread leaves only once the sender is gone and the
    /// channel is empty.
    fn send(&self, work: Work) -> std::result::Result<(), Work> {
        let Some(slot) = self.slot.upgrade() else { return Err(work) };
        let sender = lock(&slot);
        match sender.as_ref() {
            Some(sender) => sender.send(work).map_err(|mpsc::SendError(work)| work),
            None => Err(work),
        }
    }

    /// Close the channel, so the thread leaves once it has run what was sent,
    /// and end the parked task.
    fn close(self) {
        if let Some(slot) = self.slot.upgrade() {
            drop(lock(&slot).take());
        }
        self.parked.abort();
    }
}

/// A holder's thread: started by the first job, kept until the holder
/// [retires](Kept::retire) it or drops it, or its runtime shuts down, the
/// next job then starting another.
pub(crate) struct Kept {
    line: Mutex<Option<Line>>,
    /// Whose thread it is, as a panicking job's error names it.
    whose: &'static str,
}

impl Kept {
    /// A holder's thread, none started until its first job; `whose` names it
    /// in a panicking job's error, as "a job on `whose` thread panicked".
    pub(crate) fn new(whose: &'static str) -> Kept {
        Kept { line: Mutex::new(None), whose }
    }

    /// `work`'s answer, run on the kept thread after every job sent to that
    /// thread before it, a thread retired or ended draining on beside it;
    /// a panic in it is an [`Error::Join`], as one in a `spawn_blocking` is,
    /// and leaves the thread kept.
    pub(crate) async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T> {
        let (answer, answered) = tokio::sync::oneshot::channel();
        #[cfg(feature = "test-support")]
        let flight = InFlight::start();
        #[cfg(feature = "test-support")]
        let _ =
            COUNTED.try_with(|counted| counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst));
        self.send(Box::new(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let _ = answer.send(outcome);
            #[cfg(feature = "test-support")]
            drop(flight);
        }));
        match answered.await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(_)) => Err(Error::join(std::io::Error::other(format!(
                "a job on {} thread panicked",
                self.whose
            )))),
            Err(dropped) => Err(Error::join(dropped)),
        }
    }

    /// Queue `work`, whose answer nobody awaits, on the kept thread after every
    /// job sent to it before, from within a runtime: a panic in it is the job's
    /// to hear as it unwinds, and leaves the thread kept.
    pub(crate) fn start(&self, work: impl FnOnce() + Send + 'static) {
        self.send(Box::new(move || {
            drop(std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)));
        }));
    }

    /// Give the thread back to the runtime once the jobs sent so far are run.
    pub(crate) fn retire(&self) {
        if let Some(line) = lock(&self.line).take() {
            line.close();
        }
    }

    /// Queue `work` on the kept thread, starting one where none is kept: none
    /// started yet, retired, or ended with its runtime.
    fn send(&self, work: Work) {
        let mut line = lock(&self.line);
        let work = match line.as_ref() {
            Some(kept) => match kept.send(work) {
                Ok(()) => return,
                Err(work) => work,
            },
            None => work,
        };
        if let Some(ended) = line.take() {
            ended.close();
        }
        let (sender, receiver) = mpsc::channel();
        sender.send(work).expect("the receiver is held");
        let slot = Arc::new(Mutex::new(Some(sender)));
        let weak = Arc::downgrade(&slot);
        let parked = tokio::spawn(async move {
            let _slot = slot;
            std::future::pending::<()>().await;
        });
        drop(tokio::task::spawn_blocking(move || serve(&receiver)));
        *line = Some(Line { slot: weak, parked: parked.abort_handle() });
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.retire();
    }
}

/// Run each job as it comes until the channel closes and is empty.
fn serve(receiver: &mpsc::Receiver<Work>) {
    while let Ok(work) = receiver.recv() {
        work();
    }
}

/// Jobs sent to any kept thread whose answer is not yet sent.
#[cfg(feature = "test-support")]
static IN_FLIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// **How many jobs sent to a kept thread, in this process, have not yet
/// answered**: what a test polling a reader by hand waits out before it
/// reads a `Pending` as the reader's own wait — on a draw, a park or its
/// source — rather than a job its thread is running. A test's seam, never
/// an embedder's.
#[cfg(feature = "test-support")]
pub fn jobs_in_flight() -> usize {
    IN_FLIGHT.load(std::sync::atomic::Ordering::SeqCst)
}

/// **`future`'s next poll, the jobs it awaits on kept threads waited out**: a reader
/// reads and scans on a thread it keeps (`docs/design/decisions.md`,
/// "D281"), so a poll is pending while a job runs there, which says nothing
/// of what it waits on. Polled again once no job is in flight, where that
/// woke it, it is pending only where the future waits on something else — a
/// draw, a park or its source. Polled outside tokio's cooperative budget, which a test polling by
/// hand never yields to restore. A test's seam, never an embedder's.
#[cfg(feature = "test-support")]
pub fn settled_poll<F: std::future::Future + ?Sized>(
    mut future: std::pin::Pin<&mut F>,
) -> std::task::Poll<F::Output> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::task::{Context, Poll, Wake, Waker};

    /// A waker saying whether it was woken.
    struct Woken(AtomicBool);
    impl Wake for Woken {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let woken = Arc::new(Woken(AtomicBool::new(false)));
    let waker = Waker::from(Arc::clone(&woken));
    let mut cx = Context::from_waker(&waker);
    loop {
        let once = std::future::poll_fn(|cx| Poll::Ready(future.as_mut().poll(cx)));
        let Poll::Ready(polled) = std::pin::pin!(tokio::task::unconstrained(once)).poll(&mut cx)
        else {
            unreachable!("polling once is ready");
        };
        if polled.is_ready() {
            return polled;
        }
        while jobs_in_flight() > 0 {
            std::thread::yield_now();
        }
        if !woken.0.swap(false, Ordering::SeqCst) {
            return Poll::Pending;
        }
    }
}

#[cfg(feature = "test-support")]
tokio::task_local! {
    /// The jobs [`Kept::run`] sent to any kept thread from the task
    /// [`counting_jobs`] scopes.
    static COUNTED: Arc<std::sync::atomic::AtomicUsize>;
}

/// **`future`'s output, and how many jobs it sent to kept threads and awaits**
/// while polled in this task — a task it spawns is not counted, nor a job whose
/// answer nobody awaits: what a test pins
/// a reader's jobs a chunk by (`docs/design/decisions.md`, "D281"). A test's
/// seam, never an embedder's.
#[cfg(feature = "test-support")]
pub async fn counting_jobs<F: std::future::Future>(future: F) -> (F::Output, usize) {
    let counted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let output = COUNTED.scope(Arc::clone(&counted), future).await;
    (output, counted.load(std::sync::atomic::Ordering::SeqCst))
}

/// One job counted in [`IN_FLIGHT`] from its sending until its answer is
/// sent, or until it is dropped unrun.
#[cfg(feature = "test-support")]
struct InFlight;

#[cfg(feature = "test-support")]
impl InFlight {
    fn start() -> Self {
        IN_FLIGHT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        InFlight
    }
}

#[cfg(feature = "test-support")]
impl Drop for InFlight {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests;
