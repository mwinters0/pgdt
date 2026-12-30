//! **The threads a dump's readers and its first passes' tasks take of one
//! count**: who scans, who scans at this moment, and the tasks inflating ahead
//! in the threads they leave (`docs/design/decisions.md`, "D346").

use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::Notify;
use tokio::sync::futures::Notified;

/// **What an owner's threads are taken by**, shared by the guards below.
#[derive(Default)]
pub(super) struct Division {
    taken: Mutex<Taken>,
    /// Told as a task, a reader or a fold ends, and as a reader leads; a fold
    /// taking a thread with fewer scanning than it had told tells nobody.
    freed: Notify,
}

/// How many threads are taken, and by whom.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Taken {
    /// Readers counted for as long as they are to scan, scanning now or not.
    seated: usize,
    /// Those of them that scan now.
    scanning: usize,
    /// Folds waiting for a thread, which no task is given ahead of.
    claimed: usize,
    /// First passes' tasks handed out and not yet done.
    tasks: usize,
    /// The most taken at once so far.
    #[cfg(any(test, feature = "test-support"))]
    most: ThreadsTaken,
}

/// **The most of an owner's threads taken at once**, by readers scanning, by
/// tasks, and by both together, and the most tasks out as one was given while more
/// than one reader was seated, for a test to read
/// ([`Holdings::threads_taken`](super::Holdings::threads_taken)).
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ThreadsTaken {
    pub scanning: usize,
    pub tasks: usize,
    pub together: usize,
    pub beside_a_fold: usize,
}

impl Taken {
    /// What is taken now is the most yet, where it is.
    #[cfg(any(test, feature = "test-support"))]
    fn peak(&mut self) {
        let Self { scanning, tasks, most, .. } = self;
        most.scanning = most.scanning.max(*scanning);
        most.tasks = most.tasks.max(*tasks);
        most.together = most.together.max(*scanning + *tasks);
    }
}

impl Division {
    fn lock(&self) -> MutexGuard<'_, Taken> {
        self.taken.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `change` what is taken, telling whoever waits for a thread.
    fn give_back(&self, change: impl FnOnce(&mut Taken)) {
        change(&mut self.lock());
        self.freed.notify_waiters();
    }

    /// The most taken at once so far.
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn most(&self) -> ThreadsTaken {
        self.lock().most
    }

    /// How many readers are counted as scanning, however many do now.
    pub(super) fn seated(&self) -> usize {
        self.lock().seated
    }

    /// **A thread for a task, of the `among` that readers scanning and tasks
    /// have between them**, held until what it is answered is dropped: `None`
    /// where they are taken, or a fold waits for the next.
    pub(super) fn task(self: &Arc<Self>, among: usize) -> Option<TaskSeat> {
        let mut taken = self.lock();
        if taken.scanning + taken.claimed + taken.tasks >= among {
            return None;
        }
        taken.tasks += 1;
        #[cfg(any(test, feature = "test-support"))]
        {
            if taken.seated > 1 {
                taken.most.beside_a_fold = taken.most.beside_a_fold.max(taken.tasks);
            }
            taken.peak();
        }
        Some(TaskSeat(Arc::clone(self)))
    }
}

/// One task's thread ([`Division::task`]).
pub(crate) struct TaskSeat(Arc<Division>);

impl Drop for TaskSeat {
    fn drop(&mut self) {
        self.0.give_back(|taken| taken.tasks -= 1);
    }
}

/// **One reader scanning rows it gathers or checks**
/// ([`Holdings::scanning`](super::Holdings::scanning)).
#[must_use]
pub struct Scanning(Arc<Division>);

impl Scanning {
    pub(super) fn begin(division: &Arc<Division>) -> Self {
        let mut taken = division.lock();
        (taken.seated, taken.scanning) = (taken.seated + 1, taken.scanning + 1);
        drop(taken);
        Self(Arc::clone(division))
    }

    /// **This reader leads `workers` in its place**, until what it is answered
    /// is dropped: counted as scanning for as long as the fold lasts, and taking
    /// a thread as each piece is cut ([`FoldThreads::take`]).
    pub fn leads(&self, workers: usize) -> FoldThreads {
        let more = workers.saturating_sub(1);
        self.0.give_back(|taken| {
            taken.seated += more;
            taken.scanning -= 1;
        });
        FoldThreads { division: Arc::clone(&self.0), workers, more, held: Mutex::default() }
    }
}

impl Drop for Scanning {
    fn drop(&mut self) {
        self.0.give_back(|taken| {
            taken.seated -= 1;
            taken.scanning -= 1;
        });
    }
}

/// **The threads a fold's pieces scan on** ([`Scanning::leads`]): its workers'
/// where the pass's tasks leave them, told of anew as each is cut
/// (`docs/design/decisions.md`, "D346").
#[must_use]
pub struct FoldThreads {
    division: Arc<Division>,
    /// The count its pieces and the tasks divide.
    workers: usize,
    /// The readers it is counted as beside its leader.
    more: usize,
    held: Mutex<Held>,
}

/// What a fold has told of itself.
#[derive(Default)]
struct Held {
    scanning: usize,
    claims: bool,
}

impl FoldThreads {
    /// **One thread more, for a piece beside the `scanning` that scan now**, or
    /// `false` where the tasks hold the rest, the next given back being this
    /// fold's then. The fold's own width is its caller's to hold to: with no task
    /// out it is refused none.
    pub fn take(&self, scanning: usize) -> bool {
        let mut taken = self.division.lock();
        let others = taken.scanning - self.held().scanning;
        let free = taken.tasks == 0 || others + scanning + taken.tasks < self.workers;
        self.tell(&mut taken, Held { scanning: scanning + usize::from(free), claims: !free });
        free
    }

    /// Until a task, a reader or another fold gives its threads back, asked for
    /// before [`FoldThreads::take`] is.
    pub fn freed(&self) -> Notified<'_> {
        self.division.freed.notified()
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// It holds `now`, whatever it did.
    fn tell(&self, taken: &mut Taken, now: Held) {
        let mut held = self.held();
        taken.scanning = taken.scanning - held.scanning + now.scanning;
        taken.claimed = taken.claimed - usize::from(held.claims) + usize::from(now.claims);
        *held = now;
        #[cfg(any(test, feature = "test-support"))]
        taken.peak();
    }
}

impl Drop for FoldThreads {
    /// Its leader scans alone again.
    fn drop(&mut self) {
        self.division.give_back(|taken| {
            self.tell(taken, Held::default());
            taken.seated -= self.more;
            taken.scanning += 1;
        });
    }
}

#[cfg(test)]
mod tests;
