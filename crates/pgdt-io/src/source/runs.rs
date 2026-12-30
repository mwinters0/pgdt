//! The runs registered with one owner, or with an archive's compressed entry,
//! and what its pools, its decoders and the arm its reads take are sized by:
//! every reader of every run reading it, less those parked
//! (`docs/design/decisions.md`, "D324").

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::memory::DEFAULT_MEMORY_BUDGET;
use crate::parallelism::Parallelism;

use super::ReadingRun;
use super::pool::POOL_DEPTH;

/// **The runs registered with one owner, or one entry, now**, each once, with how many of
/// its readers hold it registered.
#[derive(Debug, Default)]
pub(super) struct Runs(Vec<(ReadingRun, usize)>);

impl Runs {
    /// One registration of `run` begins (`reading`) or ends, and whether that
    /// moved which runs are reading. An end past every beginning ends nothing.
    pub(super) fn hear(&mut self, run: ReadingRun, reading: bool) -> bool {
        let at = self.0.iter().position(|(held, _)| *held == run);
        match (at, reading) {
            (None, true) => self.0.push((run, 1)),
            (Some(at), false) if self.0[at].1 == 1 => {
                self.0.remove(at);
            }
            (Some(at), true) => {
                self.0[at].1 += 1;
                return false;
            }
            (Some(at), false) => {
                self.0[at].1 -= 1;
                return false;
            }
            (None, false) => return false,
        }
        true
    }

    /// The readers of every run reading, none where none is.
    fn readers(&self) -> usize {
        self.0.iter().map(|(run, _)| run.parallelism().jobs()).fold(0, usize::saturating_add)
    }

    /// The bytes the runs reading may hold together, or
    /// [`DEFAULT_MEMORY_BUDGET`] where none is.
    pub(super) fn bytes(&self) -> usize {
        self.budgets().reduce(usize::saturating_add).unwrap_or(DEFAULT_MEMORY_BUDGET as usize)
    }

    /// What the run of the largest budget may hold, or
    /// [`DEFAULT_MEMORY_BUDGET`] where none is reading.
    fn largest(&self) -> usize {
        self.budgets().max().unwrap_or(DEFAULT_MEMORY_BUDGET as usize)
    }

    /// The runs reading as one, their readers inside their bytes, or the
    /// serial path stating nothing where none is.
    fn together(&self) -> Parallelism {
        match self.0.is_empty() {
            true => Parallelism::default(),
            false => Parallelism::workers(self.readers(), self.bytes() as u64),
        }
    }

    fn budgets(&self) -> impl Iterator<Item = usize> {
        self.0.iter().map(|(run, _)| budget_bytes(run.parallelism()))
    }
}

/// The byte budget a run's [`Parallelism`] states, as a `usize`, falling
/// back to [`DEFAULT_MEMORY_BUDGET`] where it states none — which is
/// [`Parallelism::default`], and also a `u64` too large to be a length on this
/// target, where the default is the smaller and therefore the safe answer.
fn budget_bytes(parallelism: Parallelism) -> usize {
    parallelism
        .memory_bytes()
        .and_then(|bytes| usize::try_from(bytes).ok())
        .unwrap_or(DEFAULT_MEMORY_BUDGET as usize)
}

/// **The readers an owner or an entry seats**: those of every run registered
/// with it ([`ReadingRun::register`]), less those parked now
/// ([`ParkedReader`](super::ParkedReader)), and the bytes those runs may hold.
///
/// **A pool whose readers each hold one buffer while they read is that many
/// deep**, [`POOL_DEPTH`] its floor ([`Seats::depth`]): a compressed source's
/// parcel pool, one retained parcel a reader, and a plain source's chunk pool,
/// one chunk a reader scanning it, where a pool held at [`POOL_DEPTH`] would
/// keep the readers past it waiting on a slot the budget paid for
/// (`docs/design/decisions.md`, "D4", "D162").
///
/// **What is sized by them is settled under the lock a change is made under**,
/// so a run registering as another ends leaves every pool sized for the runs
/// that are left. The counts are read without it: a read racing a change sees
/// that change's readers stale, a run's or one parked, which costs a wait or a
/// kept buffer and never a hang, the
/// floor being at least one slot and every charged buffer coming back.
#[derive(Debug)]
pub(super) struct Seats {
    heard: Mutex<Heard>,
    /// The readers still reading ([`Seats::reading`]).
    reading: AtomicUsize,
    /// What the runs may hold together ([`Seats::bytes`]).
    bytes: AtomicUsize,
    /// What the run of the largest budget may ([`Seats::largest`]).
    largest: AtomicUsize,
}

/// What an owner, or an entry's first pass, has been told of the runs reading it.
#[derive(Debug, Default)]
struct Heard {
    runs: Runs,
    /// How many of their readers are parked now.
    parked: usize,
}

impl Default for Seats {
    fn default() -> Self {
        let default = DEFAULT_MEMORY_BUDGET as usize;
        Self {
            heard: Mutex::default(),
            reading: AtomicUsize::new(0),
            bytes: AtomicUsize::new(default),
            largest: AtomicUsize::new(default),
        }
    }
}

impl Seats {
    /// One registration of `run` begins (`reading`) or ends, and `settle`
    /// sizes what its holder holds where that moved which runs are reading.
    ///
    /// **A run seats the readers it was carved**, where a mapping pass's
    /// budget may deliver fewer: slack a reader never charges, never a wait
    /// (`KD21`).
    pub(super) fn hear(&self, run: ReadingRun, reading: bool, settle: impl FnOnce()) {
        self.change(|heard| heard.runs.hear(run, reading), settle);
    }

    /// One reader parks (`true`) or a parked one resumes (`false`), and
    /// `settle` sizes what its source holds; a resume past every park counts
    /// nothing.
    pub(super) fn park(&self, parked: bool, settle: impl FnOnce()) {
        let count = |heard: &mut Heard| {
            heard.parked = match parked {
                true => heard.parked + 1,
                false => heard.parked.saturating_sub(1),
            };
            true
        };
        self.change(count, settle);
    }

    /// The readers one caller keeps off their seats go `from` one count `to`
    /// another, counted among those parked, and `settle` sizes what their source
    /// holds.
    pub(super) fn unseat(&self, from: usize, to: usize, settle: impl FnOnce()) {
        let count = |heard: &mut Heard| {
            heard.parked = heard.parked.saturating_sub(from) + to;
            from != to
        };
        self.change(count, settle);
    }

    /// `settle` what a source holds for another reason than its readers, so
    /// that no change to them is settled half past it.
    pub(super) fn settle(&self, settle: impl FnOnce()) {
        self.change(|_| true, settle);
    }

    fn change(&self, change: impl FnOnce(&mut Heard) -> bool, settle: impl FnOnce()) {
        let mut heard = self.heard.lock().unwrap_or_else(|e| e.into_inner());
        if !change(&mut heard) {
            return;
        }
        let reading = match heard.runs.readers() {
            0 => 0,
            readers => readers.saturating_sub(heard.parked).max(1),
        };
        self.reading.store(reading, Ordering::Relaxed);
        self.bytes.store(heard.runs.bytes(), Ordering::Relaxed);
        self.largest.store(heard.runs.largest(), Ordering::Relaxed);
        settle();
    }

    /// The runs reading as one, their readers inside their bytes, or the
    /// serial path stating nothing where none is.
    pub(super) fn together(&self) -> Parallelism {
        self.heard.lock().unwrap_or_else(|e| e.into_inner()).runs.together()
    }

    /// How many are parked now.
    #[cfg(test)]
    pub(super) fn parked(&self) -> usize {
        self.heard.lock().unwrap_or_else(|e| e.into_inner()).parked
    }

    /// The depth a pool seating them takes: [`POOL_DEPTH`] or the readers
    /// still reading, whichever is more.
    pub(super) fn depth(&self) -> usize {
        POOL_DEPTH.max(self.reading())
    }

    /// The readers still reading: those of every run registered less those
    /// parked, and one at least while any run is; none where none is.
    pub(super) fn reading(&self) -> usize {
        self.reading.load(Ordering::Relaxed)
    }

    /// What the runs reading may hold together, which sizes the pools they
    /// share: [`DEFAULT_MEMORY_BUDGET`] where none is.
    pub(super) fn bytes(&self) -> usize {
        self.bytes.load(Ordering::Relaxed)
    }

    /// What the run of the largest budget may hold, which decides the arm
    /// every read takes: [`DEFAULT_MEMORY_BUDGET`] where none is reading.
    pub(super) fn largest(&self) -> usize {
        self.largest.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests;
