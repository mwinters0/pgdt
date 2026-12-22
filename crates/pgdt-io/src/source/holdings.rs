//! **What the readers of one opened dump hold, and its one owner**: the chunk
//! pools every plain and archive source of the dump reads into, one a read
//! unit, the runs and parks that size them, and the guards a reader registers
//! and parks with (`docs/design/decisions.md`, "D324", "D327").

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use super::pool::BufferPool;
use super::runs::Seats;
use super::{ByteRangeSource, ReadingRun, WaitPolicy};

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
///
/// **A run registers with it, never with a source** ([`ReadingRun::register`],
/// [`ParkedReader`](crate::ParkedReader)), and a read loop states its read size
/// and its wait to it; no source built over it hears any of that for it.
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
    /// The read length last stated, `0` for none ([`Holdings::set_read_size`]).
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

    /// **One reader of `run` begins reading the dump (`true`), or ends**,
    /// told by the guard registering it ([`ReadingRun::register`]): each pool
    /// seats the readers of every run reading, `POOL_DEPTH` its floor, where
    /// their budgets afford them (`docs/design/decisions.md`, "D324"). A
    /// mapping pass's reader holds one chunk while it scans it, so a `parse`
    /// at `--jobs n` runs `n` fused workers against `n` chunk slots, and a
    /// worker blocks for a slot only where the budget affords fewer. Below
    /// `POOL_DEPTH` readers the depth is the *replay* path's, which retains
    /// chunks past the read that produced them.
    pub(crate) fn hear(&self, run: ReadingRun, reading: bool) {
        self.0.seats.hear(run, reading, || self.settle_limits());
    }

    /// **One of their readers parks (`true`), or a parked one resumes**: its
    /// seat comes off each pool's depth, the free chunks over it dropped at
    /// once (`docs/design/decisions.md`, "D162"). The budget stands. Told by
    /// the guard parking it ([`ParkedReader`](crate::ParkedReader)).
    // Deficiency register: `deficiency: KD203` — the depth is floored at
    // `POOL_DEPTH` for the replay's retained chunks (`Seats::depth`), and the
    // budget a mapping pass is carved holds a chunk a reader, so while fewer
    // than `POOL_DEPTH` readers read the slots stay at the lesser of the
    // readers carved and `POOL_DEPTH`, and
    // the chunk a parked reader dropped stays on the free list: the ledger
    // lends what `Terms` credits it, up to `POOL_DEPTH` chunks still
    // resident. **(c) unowned**; promoted by a chunk large beside a ledger's
    // room, or a phase reworking the pool's depth, the fix a floor the
    // replay's retention alone states.
    pub(crate) fn park(&self, parked: bool) {
        self.0.seats.park(parked, || self.each(|pool| pool.set_depth(self.0.seats.depth())));
    }

    /// **The read length a loop is about to repeat**, which becomes each
    /// pool's slot, stated by the loop before its first read, as a compressed
    /// source is told it ([`ByteRangeSource::hint_read_size`](crate::ByteRangeSource::hint_read_size)).
    /// The last stated stands.
    ///
    /// **The pools' one non-size rule**: it is what lets a buffer of that
    /// length be kept above `POOL_MAX_BYTES`, so a raised
    /// `ReadOptions::chunk_size_bytes` keeps its pooling instead of paying a
    /// fresh `calloc` per chunk, at a bounded cost and the caller's own number:
    /// `BufferPool::slots` buffers of the size it asked for.
    pub fn set_read_size(&self, len: usize) {
        self.0.read_size.store(len, Ordering::Relaxed);
        self.each(|pool| pool.hint(len));
    }

    /// **What the read loop about to start permits**, each pool's policy,
    /// stated by the loop as a compressed source is told it
    /// ([`ByteRangeSource::hint_wait_policy`](crate::ByteRangeSource::hint_wait_policy)):
    /// safe under a grant, a reader holding the plaintext pool's buffer while
    /// it asks the stored bytes' pool, never one's while it asks the same
    /// (`docs/design/decisions.md`, "D5"). The last stated stands. A loop
    /// that permits a wait gets one: its reads block for a free buffer rather
    /// than allocating past the stated budget. One that does not allocates,
    /// the buffers it holds being perhaps the only ones that could free a
    /// slot.
    pub fn set_policy(&self, policy: WaitPolicy) {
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

    /// The readers parked now.
    #[cfg(test)]
    pub(super) fn parked(&self) -> usize {
        self.0.seats.parked()
    }
}

impl std::fmt::Debug for Holdings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (stored, plaintext) = (self.0.stored.get().is_some(), self.0.plaintext.get().is_some());
        f.debug_struct("Holdings").field("stored", &stored).field("plaintext", &plaintext).finish()
    }
}

/// **Registering a run's reader**, with the owner and the source it reads.
impl ReadingRun {
    /// **Register one reader of this run with `holdings`, the owner of what
    /// the readers of its dump hold, as it reads `source`**, before that
    /// reader's first read of it and until what this answers is dropped: the
    /// owner's pools seat it, and `source` hears it for what it holds of its
    /// own (`docs/design/decisions.md`, "D327").
    pub fn register<'a>(
        &self,
        holdings: &Holdings,
        source: &'a dyn ByteRangeSource,
    ) -> RegisteredRun<'a> {
        holdings.hear(*self, true);
        source.hint_run(*self, true);
        RegisteredRun { holdings: holdings.clone(), source, run: *self }
    }
}

/// **One reader of a [`ReadingRun`] registered with its dump's owner and the
/// source it reads** for as long as this lives: made by
/// [`ReadingRun::register`], its drop announcing the end
/// ([`ByteRangeSource::hint_run`]) — so a reader leaving by an error or a
/// cancellation is registered no longer, as a [`ParkedReader`] resumes. A run
/// ends at the owner, and at a source, with the last of these.
#[must_use = "a run is registered only while this lives"]
pub struct RegisteredRun<'a> {
    holdings: Holdings,
    source: &'a dyn ByteRangeSource,
    run: ReadingRun,
}

impl Drop for RegisteredRun<'_> {
    fn drop(&mut self) {
        self.source.hint_run(self.run, false);
        self.holdings.hear(self.run, false);
    }
}

impl std::fmt::Debug for RegisteredRun<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegisteredRun").field("run", &self.run).finish_non_exhaustive()
    }
}

/// **One reader of a dump parked** for as long as this lives: made by
/// [`ParkedReader::park`], which tells the dump's owner of the park, and the
/// source the reader reads ([`ByteRangeSource::hint_parked`]), and dropped as
/// the reader resumes, which tells them that — so a reader leaving its pass by
/// an error or a cancellation resumes too, and nothing keeps a park nobody
/// holds.
///
/// **Parking is the reader's to keep**: it holds no read of the source while
/// this lives, the promise that lets the owner and the source give back what
/// they kept for it (`docs/design/decisions.md`, "D162").
#[must_use = "a reader is parked only while this lives"]
pub struct ParkedReader<'a> {
    holdings: Holdings,
    source: &'a dyn ByteRangeSource,
}

impl<'a> ParkedReader<'a> {
    /// Park one reader of `source`, a source of the dump `holdings` owns
    /// what its readers hold of, until this is dropped.
    pub fn park(holdings: &Holdings, source: &'a dyn ByteRangeSource) -> Self {
        holdings.park(true);
        source.hint_parked(true);
        Self { holdings: holdings.clone(), source }
    }
}

impl Drop for ParkedReader<'_> {
    fn drop(&mut self) {
        self.source.hint_parked(false);
        self.holdings.park(false);
    }
}

impl std::fmt::Debug for ParkedReader<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParkedReader").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
