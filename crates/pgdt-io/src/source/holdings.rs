//! **What the readers of one opened dump hold, and its one owner**: the chunk
//! pool every plain and archive source of the dump reads into, and the runs
//! and parks that size it (`docs/design/decisions.md`, "D324", "D327").

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use super::pool::BufferPool;
use super::runs::Seats;
use super::{ReadingRun, WaitPolicy};

/// **The owner of what the readers of one opened dump hold**: made beside the
/// root source by [`open`](crate::open), and every plain and archive source of
/// the dump built over it — the file's, `toc.dat`'s, an entry's file in a
/// directory, an entry's plaintext — so a query over N entries reads into one
/// chunk pool, sized by every run reading any of them, where each had its own
/// (`docs/design/decisions.md`, "D327").
///
/// **A clone is the same owner.** Its pool is made by the first source built
/// over it, so an owner nothing plain is built over, a compressed file's,
/// holds none.
#[derive(Clone, Default)]
pub struct Holdings(Arc<Owned>);

/// What a [`Holdings`] owns.
#[derive(Default)]
struct Owned {
    /// The readers the pool seats ([`Holdings::hear`]).
    seats: Seats,
    /// The chunk pool, once a source is built over it.
    chunks: OnceLock<Arc<BufferPool>>,
    /// The read length last announced, `0` for none ([`Holdings::hint_read_size`]).
    read_size: AtomicUsize,
    /// The wait last permitted, as [`WaitPolicy`] encodes it
    /// ([`Holdings::set_policy`]).
    policy: AtomicUsize,
}

impl Holdings {
    /// An owner of nothing yet, for a dump about to be opened.
    pub fn new() -> Self {
        Self::default()
    }

    /// **The chunk pool every source built over this owner reads into**, made
    /// at the first ask and sized as the runs heard so far have it, the read
    /// size and the wait announced so far stated to it.
    pub(super) fn chunks(&self) -> Arc<BufferPool> {
        let pool = Arc::clone(self.0.chunks.get_or_init(BufferPool::chunks));
        // Settled once it is published, so a change heard meanwhile is
        // settled on it either by that change or here.
        self.0.seats.settle(|| pool.set_limits(self.0.seats.bytes(), self.0.seats.depth()));
        match self.0.read_size.load(Ordering::Relaxed) {
            0 => {}
            len => pool.hint(len),
        }
        pool.set_policy(self.policy());
        pool
    }

    /// **One reader of `run` begins reading a source built over this owner
    /// (`true`), or ends**: the pool seats the readers of every run reading,
    /// `POOL_DEPTH` its floor, where their budgets afford them
    /// (`docs/design/decisions.md`, "D324").
    pub(super) fn hear(&self, run: ReadingRun, reading: bool) {
        self.0.seats.hear(run, reading, || self.settle_limits());
    }

    /// **One of their readers parks (`true`), or a parked one resumes**: its
    /// seat comes off the pool's depth, the free chunks over it dropped at
    /// once (`docs/design/decisions.md`, "D162"). The budget stands.
    pub(super) fn park(&self, parked: bool) {
        self.0.seats.park(parked, || {
            if let Some(pool) = self.0.chunks.get() {
                pool.set_depth(self.0.seats.depth());
            }
        });
    }

    /// The read length a loop is about to repeat, which becomes the pool's
    /// slot ([`ByteRangeSource::hint_read_size`](crate::ByteRangeSource::hint_read_size)).
    pub(super) fn hint_read_size(&self, len: usize) {
        self.0.read_size.store(len, Ordering::Relaxed);
        if let Some(pool) = self.0.chunks.get() {
            pool.hint(len);
        }
    }

    /// What the read loop about to start permits, the pool's one policy
    /// (`docs/design/decisions.md`, "D5").
    pub(super) fn set_policy(&self, policy: WaitPolicy) {
        self.0.policy.store(policy as usize, Ordering::Relaxed);
        if let Some(pool) = self.0.chunks.get() {
            pool.set_policy(policy);
        }
    }

    fn policy(&self) -> WaitPolicy {
        match self.0.policy.load(Ordering::Relaxed) {
            n if n == WaitPolicy::MayWait as usize => WaitPolicy::MayWait,
            _ => WaitPolicy::NeverWait,
        }
    }

    /// The pool sized for the runs reading now.
    fn settle_limits(&self) {
        if let Some(pool) = self.0.chunks.get() {
            pool.set_limits(self.0.seats.bytes(), self.0.seats.depth());
        }
    }

    /// The readers still reading.
    #[cfg(test)]
    pub(super) fn seated(&self) -> usize {
        self.0.seats.reading()
    }
}

impl std::fmt::Debug for Holdings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Holdings").field("pooled", &self.0.chunks.get().is_some()).finish()
    }
}

#[cfg(test)]
mod tests;
