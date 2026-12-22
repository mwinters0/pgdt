//! **What the readers of one opened dump hold, and its one owner**: the chunk
//! pools every plain and archive source of the dump reads into, one a read
//! unit, and the runs and parks that size them (`docs/design/decisions.md`,
//! "D324", "D327").

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use super::pool::BufferPool;
use super::runs::Seats;
use super::{ReadingRun, WaitPolicy};

/// **The owner of what the readers of one opened dump hold**: made beside the
/// root source by [`open`](crate::open), and every plain and archive source of
/// the dump built over it — the file's, `toc.dat`'s, an entry's file in a
/// directory, an entry's plaintext — so a query over N entries reads into two
/// chunk pools, sized by every run reading any of them, where each had its own
/// (`docs/design/decisions.md`, "D327").
///
/// **A pool a read unit**, as `BufferPool::hinted` describes one: the stored bytes' —
/// the plain file's reads, `toc.dat`'s, a directory's entry files' and a
/// custom archive's framed reads — and its entries' plaintext, which a reader
/// decoding one holds while it asks for the input, so a wait granted to a
/// file cut beside it never has it wait on a pool holding its own buffer
/// ("D5").
///
/// **A clone is the same owner.** Each pool is made by the first source built
/// over it reading that unit, so an owner nothing plain is built over, a
/// compressed file's, holds none, and a plain file's no plaintext pool.
#[derive(Clone, Default)]
pub struct Holdings(Arc<Owned>);

/// What a [`Holdings`] owns.
#[derive(Default)]
struct Owned {
    /// The readers the pools seat ([`Holdings::hear`]).
    seats: Seats,
    /// The stored bytes' chunk pool, once a source reading them is built
    /// over it.
    stored: OnceLock<Arc<BufferPool>>,
    /// The entries' plaintext pool, once an entry built over it reads.
    plaintext: OnceLock<Arc<BufferPool>>,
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

    /// **The pool every source built over this owner reads its stored bytes
    /// into**, made at the first ask and sized as the runs heard so far have
    /// it, the read size and the wait announced so far stated to it.
    pub(super) fn stored(&self) -> Arc<BufferPool> {
        self.made(&self.0.stored)
    }

    /// **The pool every entry built over this owner reads its plaintext
    /// into**, made and sized so.
    pub(super) fn plaintext(&self) -> Arc<BufferPool> {
        self.made(&self.0.plaintext)
    }

    fn made(&self, unit: &OnceLock<Arc<BufferPool>>) -> Arc<BufferPool> {
        let pool = Arc::clone(unit.get_or_init(BufferPool::chunks));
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
    /// (`true`), or ends**: each pool seats the readers of every run reading,
    /// `POOL_DEPTH` its floor, where their budgets afford them
    /// (`docs/design/decisions.md`, "D324").
    pub(super) fn hear(&self, run: ReadingRun, reading: bool) {
        self.0.seats.hear(run, reading, || self.settle_limits());
    }

    /// **One of their readers parks (`true`), or a parked one resumes**: its
    /// seat comes off each pool's depth, the free chunks over it dropped at
    /// once (`docs/design/decisions.md`, "D162"). The budget stands.
    pub(super) fn park(&self, parked: bool) {
        self.0.seats.park(parked, || self.each(|pool| pool.set_depth(self.0.seats.depth())));
    }

    /// The read length a loop is about to repeat, which becomes each pool's
    /// slot ([`ByteRangeSource::hint_read_size`](crate::ByteRangeSource::hint_read_size)).
    pub(super) fn hint_read_size(&self, len: usize) {
        self.0.read_size.store(len, Ordering::Relaxed);
        self.each(|pool| pool.hint(len));
    }

    /// What the read loop about to start permits, each pool's policy: safe
    /// under a grant, a reader holding the plaintext pool's buffer while it
    /// asks the stored bytes' pool, never one's while it asks the same
    /// (`docs/design/decisions.md`, "D5").
    pub(super) fn set_policy(&self, policy: WaitPolicy) {
        self.0.policy.store(policy as usize, Ordering::Relaxed);
        self.each(|pool| pool.set_policy(policy));
    }

    /// `settle` each pool made so far.
    fn each(&self, settle: impl Fn(&BufferPool)) {
        [&self.0.stored, &self.0.plaintext]
            .into_iter()
            .filter_map(OnceLock::get)
            .for_each(|pool| settle(pool));
    }

    fn policy(&self) -> WaitPolicy {
        match self.0.policy.load(Ordering::Relaxed) {
            n if n == WaitPolicy::MayWait as usize => WaitPolicy::MayWait,
            _ => WaitPolicy::NeverWait,
        }
    }

    /// Each pool sized for the runs reading now.
    fn settle_limits(&self) {
        self.each(|pool| pool.set_limits(self.0.seats.bytes(), self.0.seats.depth()));
    }

    /// The readers still reading.
    #[cfg(test)]
    pub(super) fn seated(&self) -> usize {
        self.0.seats.reading()
    }
}

impl std::fmt::Debug for Holdings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (stored, plaintext) = (self.0.stored.get().is_some(), self.0.plaintext.get().is_some());
        f.debug_struct("Holdings").field("stored", &stored).field("plaintext", &plaintext).finish()
    }
}

#[cfg(test)]
mod tests;
