//! The buffer pool every source reads into but the remote one and a compressed
//! `toc.dat`'s, decoded whole at its open — a read unit's
//! chunk pool, and the parcel pool the parcel path decodes into.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use crate::memory::DEFAULT_MEMORY_BUDGET;

use super::WaitPolicy;

#[cfg(any(test, feature = "test-support"))]
pub(crate) mod census;

/// How deep a [`BufferPool`] would like to be, in slots.
///
/// A scan holds one chunk at a time, so one slot would serve it; the query
/// replay path retains chunks past the read that produced them
/// (`pgdt_query::batch::RetainedChunks`), so the buffer of chunk *N* can still be
/// alive when chunk *N+1* is read — and every chunk a batch's views point into
/// is alive until that batch flushes or its reader parks, which this depth
/// does not cover (`KD54`).
///
/// **It is the decode budget's chunk pool's ceiling on the slot count, and
/// a plain one's floor under the readers it seats (`Seats::depth`, `runs`); the
/// stated budget lowers it**
/// where a slot is large; the two together are what make a slot able to hold a decoded xz block rather
/// than only a read chunk.
///
/// **It is also the floor under a stated worker count**, not a second number
/// beside it (`Seats::depth`): a parcel pool of one makes eviction drain
/// before every decode and stops pooling exactly when a caller is holding a
/// block, and a plain chunk pool of fewer than the replay retains drops what
/// it would reuse. Neither depth is measured against what block retention
/// buys a seeking query.
// Deficiency register: `deficiency: KD54` — a replay batch pins every chunk
// its rows came from, so a batch of rows wider than a chunk over the pool's
// depth pins more chunks than the free list keeps: at its flush the rest are
// dropped ([`BufferPool::release`]), and the reads after it allocate
// `vec![0u8; len]` afresh ([`BufferPool::pick`]), the zeroing a `memset`
// under mimalloc. The costing input's profiles find a third of the off leg's
// user cycles there, in a provider scan
// (`docs/design/measurements.md`, "What DataFusion's dynamic filters buy a
// query"). **(c) unowned**; promoted by a figure pricing the zeroing or a
// phase taking up query-path memory, the fix being a depth that follows what
// a batch retains, which the budget then has to bill (`KD24`).
pub(crate) const POOL_DEPTH: usize = 4;

/// The largest buffer worth keeping, in bytes, for a length nobody has
/// announced as a read size.
///
/// The read path's steady state is chunk-sized — [`crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES`],
/// tunable through `ReadOptions::chunk_size_bytes`. What can be far larger is
/// `pgdt_dump::attach_text`'s reads of the DDL between data blocks, one per
/// contiguous run each time a pass attaches its map's text, and no read
/// loop's; holding one of those for the rest of a process would trade
/// what a scan holds resident (`peak-rss`) for an allocation seldom asked for
/// again.
///
/// **Size stands in for one-off-ness, and the caller is what overrides it**:
/// [`Holdings::set_read_size`](crate::Holdings::set_read_size) names the length a read loop is about
/// to repeat, and *becomes* the pool's slot size
/// ([`BufferPool::slot_bytes`]), so a buffer of that length is kept however
/// large it is and, of pools, this constant governs only one nobody has
/// announced to. It caps a plain file's partition too (`source/local.rs`).
pub(crate) const POOL_MAX_BYTES: usize = 8 << 20;

/// Read buffers, reused rather than allocated per chunk.
///
/// **What this is for is not allocator throughput.** A fresh `vec![0u8; len]`
/// per chunk is `calloc`, so the kernel or the allocator zeroes a chunk that
/// `read_exact_at` immediately overwrites (`chunk-size`), and hands the region
/// back once per chunk, driving `madvise` traffic (`allocator`). See
/// `docs/design/decisions.md`, "D10".
///
/// **A pooled buffer is fully initialized and stays at its own length.** It is
/// created once as `vec![0u8; len]` and thereafter only ever read into, so no
/// reuse memsets anything. A read shorter than the buffer takes the buffer
/// whole and the `Bytes` handed back is sliced down to what was read, so a
/// short final chunk does not shrink a pooled buffer.
///
/// **Whether an acquisition blocks is the caller's permission, not the pool's
/// policy.** [`BufferPool::obtain`] waits for a free slot where the read loop
/// granted [`WaitPolicy::MayWait`] and allocates past the budget where it
/// granted [`WaitPolicy::NeverWait`] (`docs/design/decisions.md`, "D5").
/// [`BufferPool::pick`] is the unwaiting primitive underneath both.
#[derive(Debug)]
pub(crate) struct BufferPool {
    /// The free list and the count of charged buffers outstanding, under
    /// one lock because [`BufferPool::returned`] is what a waiting acquisition
    /// blocks on and a condvar needs the state it waits on beside it.
    ///
    /// A poisoned lock is not a corruption hazard here — the only thing under
    /// it is a list of scratch buffers and a counter — so every caller
    /// recovers the guard rather than propagating a panic from an unrelated
    /// task.
    state: Mutex<PoolState>,
    /// Signalled whenever a charged buffer comes back, and by a raised
    /// ceiling ([`BufferPool::set_limits`]). A smaller announced slot
    /// ([`BufferPool::hint`]) raises the slot count too and signals nothing: a
    /// waiter meets it at the next return or ceiling.
    returned: Condvar,
    /// What this pool may hold in free buffers at once, in bytes: for a chunk
    /// pool what the runs reading its sources may hold together, or
    /// [`DEFAULT_MEMORY_BUDGET`] while none is registered with their owner
    /// ([`Holdings`](crate::Holdings)), for the parcel pool what the decode
    /// budget's chunk pool leaves of that (`DecodeBudget::apportion`).
    ///
    /// **The pool is bounded in bytes because a parcel pool cannot be bounded
    /// in slots** ([`POOL_DEPTH`] slots of a decoded xz block can be the whole
    /// of a small cgroup). The byte budget makes the count the consequence
    /// ([`BufferPool::slots`]) and the memory the number a caller states.
    ///
    /// **It bounds the free list at or below its own slot size, and not above
    /// it.** [`BufferPool::slots`] clamps to at least one, so a parcel larger
    /// than the budget still gets a slot at that parcel's size; what keeps that
    /// floor from making the budget a fiction is that a decoded xz block is
    /// refused *before* a slot is asked for (`StreamCharge::affordable`).
    ///
    /// `Relaxed` for the same reason [`BufferPool::hinted`] is.
    budget: AtomicUsize,
    /// The ceiling on the free list in slots, whatever the budget affords:
    /// [`POOL_DEPTH`], which the decode budget's chunk pool keeps however
    /// many readers read, and which a pool seating its readers raises to one
    /// slot per reader still reading above it (`Seats::depth`), or more while a
    /// first pass files ahead of its readers:
    /// the parcel pool ([`DecodeBudget::apportion`](crate::source::compressed::parcels::DecodeBudget::apportion))
    /// and each of an opened dump's owner's chunk pools (`Holdings::hear`).
    depth: AtomicUsize,
    /// How many of [`BufferPool::slots`] are held by a holder outside the free
    /// list — `0` for every pool but [`ParcelCache`](crate::source::compressed::parcels::ParcelCache)'s, whose retained parcels
    /// own slots of this pool's own unit ([`BufferPool::reserve`]).
    reserved: AtomicUsize,
    /// The read length a caller announced through
    /// [`Holdings::set_read_size`](crate::Holdings::set_read_size), or, of
    /// the parcel pool, the widest parcel decoded into it
    /// ([`BufferPool::widen`]), or `0` for none — the pool's slot size, and a
    /// buffer of exactly this length is kept past [`POOL_MAX_BYTES`].
    ///
    /// It is an atomic rather than part of the `Mutex` because
    /// `set_read_size` takes `&self`: an owner is shared, and
    /// `hint` waits behind no `take` on another task.
    /// `Relaxed` is enough — nothing is published through it, and a hint that
    /// arrives a buffer late costs one allocation.
    ///
    /// **One value, so one pool describes one read unit.** It drives both
    /// [`BufferPool::keeps`] and [`BufferPool::slot_bytes`], and a pool asked
    /// to serve two units is wrong for one of them either way, so a source
    /// with a second unit it retains takes a second pool rather than a second
    /// hint.
    hinted: AtomicUsize,
    /// What the read loop currently reading through this pool permits, as
    /// [`WaitPolicy`] encodes it — [`WaitPolicy::NeverWait`] until one is
    /// granted, so a pool nobody has spoken to never waits.
    ///
    /// `Relaxed` for the same reason [`BufferPool::hinted`] is. It is read
    /// *inside* the state lock by [`BufferPool::obtain`], so a policy that
    /// changes between the read and the wait cannot leave a charge unmatched —
    /// the charge is carried by the buffer, not re-derived at release.
    policy: AtomicUsize,
    /// Which kind of pool an instrumented binary counts this one's
    /// acquisitions under ([`BufferPool::obtain`]).
    #[cfg(feature = "introspect")]
    role: pgdt_core::instrument::SlotPool,
}

/// What a [`BufferPool`] holds under its lock.
#[derive(Debug, Default)]
struct PoolState {
    /// Buffers nobody is using. A release adds one only while fewer than
    /// [`BufferPool::free_slots`] are here, and a lowered limit drops the
    /// ones over it at once ([`BufferPool::set_limits`]).
    free: Vec<Vec<u8>>,
    /// Buffers handed to a [`WaitPolicy::MayWait`] loop and not yet
    /// returned — the term a waiting acquisition is bounded by, and the only
    /// one of the two the library sets. What in-flight batches pin is the
    /// caller's and is deliberately not counted here
    /// (`docs/design/decisions.md`, "D5").
    charged: usize,
    /// Every buffer handed out and not yet returned, whatever it was taken
    /// under, and the most there have been at once: what a test's census reads
    /// a parcel pool's parcels alive by
    /// ([`most_parcels_alive`](census::most_parcels_alive)).
    #[cfg(any(test, feature = "test-support"))]
    out: usize,
    #[cfg(any(test, feature = "test-support"))]
    most_out: usize,
    /// Every buffer ever handed out, a parcel pool's one a decode
    /// ([`parcels_decoded`](census::parcels_decoded)).
    #[cfg(any(test, feature = "test-support"))]
    taken: usize,
}

impl BufferPool {
    /// **A pool no census counts**: what [`BufferPool::chunks`] and
    /// [`BufferPool::parcels`] wrap and count, and this module's own tests
    /// take bare. Private and not `Default`, so that no `Arc::default()` or
    /// derived `Default` elsewhere makes a pool the census cannot see.
    fn unshared() -> Self {
        Self {
            state: Mutex::new(PoolState::default()),
            returned: Condvar::new(),
            budget: AtomicUsize::new(DEFAULT_MEMORY_BUDGET as usize),
            depth: AtomicUsize::new(POOL_DEPTH),
            reserved: AtomicUsize::new(0),
            hinted: AtomicUsize::new(0),
            policy: AtomicUsize::new(WaitPolicy::NeverWait as usize),
            #[cfg(feature = "introspect")]
            role: pgdt_core::instrument::SlotPool::Chunk,
        }
    }

    /// **A read unit's chunk pool**, shared by its reads, and a test's census
    /// counts it: with [`BufferPool::parcels`], the only way to make a pool
    /// outside this module.
    pub(super) fn chunks() -> Arc<Self> {
        let pool = Arc::new(Self::unshared());
        #[cfg(any(test, feature = "test-support"))]
        made().push((Arc::downgrade(&pool), false));
        pool
    }

    /// **A decode budget's parcel pool**, shared so, and counted so.
    pub(super) fn parcels() -> Arc<Self> {
        let pool = Arc::new(Self::of_parcels());
        #[cfg(any(test, feature = "test-support"))]
        made().push((Arc::downgrade(&pool), true));
        pool
    }

    /// A decode budget's parcel pool: an unshared pool, but for the
    /// kind an instrumented binary counts it under.
    fn of_parcels() -> Self {
        #[cfg(feature = "introspect")]
        {
            Self { role: pgdt_core::instrument::SlotPool::Parcel, ..Self::unshared() }
        }
        #[cfg(not(feature = "introspect"))]
        {
            Self::unshared()
        }
    }

    /// The smallest free buffer that fits `len`, or a fresh allocation —
    /// taken under the guard [`BufferPool::take`] is already holding, so
    /// that a waiting acquisition's wait and its take are one critical
    /// section.
    ///
    /// **An allocation this pool will keep makes its own room**: where the
    /// free list is full of buffers too short for `len`, the shortest is
    /// dropped, or they would hold the slots for good, every longer buffer
    /// allocated afresh and refused as it came back.
    fn pick(&self, state: &mut PoolState, len: usize) -> Vec<u8> {
        let pick = state
            .free
            .iter()
            .enumerate()
            .filter(|(_, buf)| buf.len() >= len)
            .min_by_key(|(_, buf)| buf.len())
            .map(|(i, _)| i);
        if let Some(i) = pick {
            return state.free.swap_remove(i);
        }
        if self.keeps(len) && state.free.len() >= self.free_slots() {
            let shortest = state.free.iter().enumerate().min_by_key(|(_, buf)| buf.len());
            if let Some((i, _)) = shortest {
                state.free.swap_remove(i);
            }
        }
        vec![0u8; len]
    }

    /// The buffer for one read, waiting or allocating according to what the
    /// read loop permitted.
    ///
    /// [`WaitPolicy::MayWait`] blocks while [`BufferPool::slots`] buffers
    /// taken under that permission are already out, so the pool's slot count
    /// bounds what is outstanding; the buffer carries the charge, so the
    /// matching release cannot be lost to a policy granted in between.
    /// [`WaitPolicy::NeverWait`] takes the same buffer without blocking and
    /// without charging.
    ///
    /// **The wait is safe only because a waiting loop holds one buffer** —
    /// the promise [`Holdings::set_policy`](crate::Holdings::set_policy) documents.
    ///
    /// An instrumented binary counts each acquisition, each wait and its
    /// length (`pgdt_core::instrument::SlotReading`).
    pub(super) fn obtain(self: &Arc<Self>, len: usize) -> PooledBuffer {
        self.take(len, true)
    }

    /// The buffer for one read taken **without waiting, whatever the read loop
    /// permitted**, and uncharged: a fetched source's, which takes it on the
    /// runtime's own task, where a wait would block the thread the release it
    /// waits for needs (`docs/design/decisions.md`, "D5", "D332").
    pub(super) fn obtain_now(self: &Arc<Self>, len: usize) -> PooledBuffer {
        self.take(len, false)
    }

    /// The buffer for one read, waiting where the loop permits it and the
    /// caller `may_wait`.
    fn take(self: &Arc<Self>, len: usize, may_wait: bool) -> PooledBuffer {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let charged = may_wait && self.policy() == WaitPolicy::MayWait;
        if charged {
            #[cfg(feature = "introspect")]
            let wait = (state.charged >= self.slots())
                .then(|| pgdt_core::internal::slot_wait_began(self.role));
            // Re-read the ceiling every pass: `set_limits` may raise it while
            // this holder waits, and a wait against a stale number would
            // outlast the condition that caused it.
            while state.charged >= self.slots() {
                state = self.returned.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            state.charged += 1;
            #[cfg(feature = "introspect")]
            {
                if let Some(wait) = wait {
                    wait.ended();
                }
                pgdt_core::internal::slot_charged(self.role, state.charged, self.slots());
            }
        } else {
            #[cfg(feature = "introspect")]
            pgdt_core::internal::slot_uncharged(self.role);
        }
        let buf = self.pick(&mut state, len);
        #[cfg(any(test, feature = "test-support"))]
        {
            state.out += 1;
            state.taken += 1;
            state.most_out = state.most_out.max(state.out);
        }
        drop(state);
        PooledBuffer {
            buf: Some(buf),
            pool: Arc::clone(self),
            charged,
            #[cfg(feature = "introspect")]
            writing: Some(pgdt_core::internal::writing()),
        }
    }

    /// Announce the read length a loop is about to repeat, so a buffer of
    /// that length survives [`POOL_MAX_BYTES`] and the pool's slot size is
    /// the unit that loop retains.
    pub(super) fn hint(&self, len: usize) {
        self.hinted.store(len, Ordering::Relaxed);
    }

    /// Hold a buffer of `len` from now on, the pool's slot size raised to it
    /// where it is longer than every one before: the parcel pool's, whose
    /// streams' parcels are of several widths and which no loop announces to.
    /// The free buffers over the fewer slots are dropped at once.
    ///
    /// **It never narrows**, so the slot count stands under what a retained
    /// parcel holds, whichever stream's it is.
    pub(super) fn widen(&self, len: usize) {
        if self.hinted.fetch_max(len, Ordering::Relaxed) < len {
            self.set_depth(self.depth.load(Ordering::Relaxed));
        }
    }

    /// The pool's slot size: the unit a read loop announced, or
    /// [`POOL_MAX_BYTES`] where nothing has been announced — which is the
    /// largest buffer [`BufferPool::keeps`] will take in that case, so the
    /// two rules bound the same thing.
    pub(super) fn slot_bytes(&self) -> usize {
        match self.hinted.load(Ordering::Relaxed) {
            0 => POOL_MAX_BYTES,
            len => len,
        }
    }

    /// The unit a read loop announced, or `None` where none has — the same
    /// state [`BufferPool::slot_bytes`] reads, with the absence still an
    /// absence.
    ///
    /// A read choosing its *arm* and a pool sizing a *slot* want different
    /// answers to "nobody has said": the pool's own is [`POOL_MAX_BYTES`], and
    /// the arm's is the chunk a scan settles at
    /// (`StreamCharge::charged_chunk_bytes`).
    pub(super) fn announced_bytes(&self) -> Option<usize> {
        match self.hinted.load(Ordering::Relaxed) {
            0 => None,
            len => Some(len),
        }
    }

    /// The budget this pool is sizing itself against, in bytes.
    fn budget(&self) -> usize {
        self.budget.load(Ordering::Relaxed)
    }

    /// What the loop currently reading through this pool permits.
    pub(super) fn policy(&self) -> WaitPolicy {
        match self.policy.load(Ordering::Relaxed) {
            n if n == WaitPolicy::MayWait as usize => WaitPolicy::MayWait,
            _ => WaitPolicy::NeverWait,
        }
    }

    /// State what the read loop about to start permits.
    ///
    /// It governs acquisitions made *after* it: a buffer already out keeps the
    /// charge it was taken with, which is what makes the two policies safe to
    /// alternate across a query's mapping and replay passes.
    pub(super) fn set_policy(&self, policy: WaitPolicy) {
        self.policy.store(policy as usize, Ordering::Relaxed);
    }

    /// State the budget and the slot ceiling this pool is to work inside.
    ///
    /// Both in one call, because they are two halves of one sizing decision;
    /// they are stored apart, so a [`BufferPool::slots`] racing the call may
    /// read the new budget beside the old depth.
    /// A raised ceiling wakes every waiter, since one of them may now fit
    /// under it — the only other thing that can release a waiting acquisition
    /// is a charged buffer coming back.
    ///
    /// **A lowered one is given back at once**: the free buffers over
    /// [`BufferPool::free_slots`] are dropped now rather than left for
    /// acquisitions to drain, so a reader that parks returns its share when
    /// it parks (`docs/design/decisions.md`, "D162"). A buffer a holder has
    /// out is its holder's until it comes back, and is kept then only under
    /// the new ceiling.
    pub(super) fn set_limits(&self, budget: usize, depth: usize) {
        self.budget.store(budget, Ordering::Relaxed);
        self.depth.store(depth.max(1), Ordering::Relaxed);
        let slots = self.free_slots();
        let over = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let keep = slots.min(state.free.len());
            state.free.split_off(keep)
        };
        drop(over);
        self.returned.notify_all();
    }

    /// State the slot ceiling alone, under the budget already stated: a
    /// reader parking or resuming moves the depth a pool seating its readers
    /// takes and nothing else (`docs/design/decisions.md`, "D162").
    pub(super) fn set_depth(&self, depth: usize) {
        self.set_limits(self.budget(), depth);
    }

    /// How many buffers this pool may hold, free and charged: its depth
    /// where the budget affords it, fewer where a slot is large, never zero.
    ///
    /// **This is what makes the pool block-capable.** At the default chunk it
    /// is its depth, [`POOL_DEPTH`] or the readers it seats, where the budget
    /// holds that many; at a decoded xz
    /// block over half the pool's budget, it is one.
    pub(super) fn slots(&self) -> usize {
        let depth = self.depth.load(Ordering::Relaxed).max(1);
        (self.budget() / self.slot_bytes()).clamp(1, depth)
    }

    /// How many of those slots the free list may take: the rest are held by a
    /// reserving holder that accounts for them itself
    /// ([`BufferPool::reserve`]).
    fn free_slots(&self) -> usize {
        self.slots().saturating_sub(self.reserved.load(Ordering::Relaxed))
    }

    /// The most this pool can hold at once, in bytes: its slot count at its
    /// own slot size, counting the free list and whatever a reserving holder
    /// retains **together** — the retained list once its holder has evicted
    /// down to a lowered limit ([`ParcelCache::give_back`](crate::source::compressed::parcels::ParcelCache::give_back)).
    ///
    /// **It is a true bound only because [`BufferPool::keeps`] refuses
    /// anything above a slot — the slot when the buffer came back, so free
    /// buffers longer than one announced since, or more than its slots, are held
    /// until they are taken or the pool is sized again — and [`BufferPool::reserve`] takes the retained
    /// blocks out of the free list's share — and only for one reader**: with
    /// several decoding at once the retention list outgrows its share by up to
    /// their number (`StreamCharge::worker_memory`). This is what a budget of
    /// **two** read units subtracts before handing the remainder to the second
    /// pool.
    ///
    /// **It bounds the two lists and not a buffer a caller is still holding.**
    /// A [`PooledBuffer`] taken by [`BufferPool::obtain`] is on neither list
    /// until it is released, and a [`ParcelCache`](crate::source::compressed::parcels::ParcelCache) parcel evicted while a
    /// [`Bytes`](bytes::Bytes) still views it is on neither list at all — so what this
    /// answers is the pool's own retention, the quantity
    /// [`DecodeBudget::apportion`](crate::source::compressed::parcels::DecodeBudget::apportion) divides (`docs/design/decisions.md`, "D4").
    pub(super) fn held_bytes(&self) -> usize {
        self.slots().saturating_mul(self.slot_bytes())
    }

    /// Whether a released buffer is worth keeping: **anything that fits a
    /// slot**, which is the announced read length or [`POOL_MAX_BYTES`] where
    /// nothing has been announced ([`BufferPool::slot_bytes`]).
    ///
    /// **One rule, so that [`BufferPool::held_bytes`] is true.** A pool
    /// describes one read unit, and a buffer larger than that unit occupying a
    /// slot counted at the unit would make the free list hold
    /// `slots × POOL_MAX_BYTES` while `held_bytes` reported
    /// `slots × slot_bytes`.
    ///
    /// **What it costs is a second *pooled* read unit**, which the plain path
    /// does not have: it reads [`PartitionRead::Chunked`](crate::PartitionRead::Chunked), so every buffer its
    /// read loop takes is the announced length but the one reading to the
    /// source's end, shorter. Reads beside the loops take lengths of their own,
    /// each bounded by what it reads rather than by the hint:
    /// `pgdt_dump::attach_text`'s run of spans, a comment read again, a run's
    /// statement head. This rule drops such a buffer
    /// instead of pooling it wherever it is longer than a slot, as an archive's
    /// framed reads are where the read chunk is under theirs; at the default they
    /// are shorter, and kept. The compressed sources read in two
    /// units, and the `DecodeBudget` they draw from takes a second pool rather
    /// than a second hint.
    fn keeps(&self, len: usize) -> bool {
        len <= self.slot_bytes()
    }

    /// State how many slots a holder outside the free list is accounting for:
    /// [`ParcelCache`](crate::source::compressed::parcels::ParcelCache)'s retained list, whose parcels hold
    /// [`PooledBuffer`]s of this pool's own slot size.
    ///
    /// `Relaxed` for the same reason [`BufferPool::hinted`] is: nothing is
    /// published through it, and a value that arrives a buffer late costs one
    /// keep or one drop.
    pub(super) fn reserve(&self, slots: usize) {
        self.reserved.store(slots, Ordering::Relaxed);
    }

    /// Seed the free list with a buffer nobody took, which only a test has
    /// reason to do: every shipped path releases through [`PooledBuffer`],
    /// whose charge this shape cannot carry.
    #[cfg(test)]
    pub(super) fn give(&self, buf: Vec<u8>) {
        self.release(buf, false);
    }

    /// How many buffers are on the free list.
    #[cfg(test)]
    pub(super) fn free_len(&self) -> usize {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).free.len()
    }

    /// Its lock, held until what this answers drops: every buffer taken or
    /// returned waits on it.
    #[cfg(test)]
    pub(super) fn stopped(&self) -> impl Sized + '_ {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How many buffers taken under a granted wait are out — the term a
    /// waiting acquisition is bounded by.
    #[cfg(test)]
    pub(super) fn charged(&self) -> usize {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).charged
    }

    /// Return a buffer, discharging its slot where it was charged one.
    ///
    /// **The charge is discharged whether or not the buffer is kept**: the
    /// slot is free the moment its holder let go of it, and counting *kept*
    /// buffers would leak a slot per refused release.
    fn release(&self, buf: Vec<u8>, charged: bool) {
        let keeps = self.keeps(buf.len());
        let slots = self.free_slots();
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if keeps && state.free.len() < slots {
            state.free.push(buf);
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            state.out = state.out.saturating_sub(1);
        }
        if charged {
            state.charged = state.charged.saturating_sub(1);
            drop(state);
            self.returned.notify_one();
        }
    }
}

/// Each pool [`BufferPool::chunks`] and [`BufferPool::parcels`] made and no
/// census has found dropped, and whether it pools parcels: what a test's census reads
/// ([`census::pool_census`]).
#[cfg(any(test, feature = "test-support"))]
static MADE: Mutex<Vec<(std::sync::Weak<BufferPool>, bool)>> = Mutex::new(Vec::new());

#[cfg(any(test, feature = "test-support"))]
fn made() -> std::sync::MutexGuard<'static, Vec<(std::sync::Weak<BufferPool>, bool)>> {
    MADE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The owner behind a [`BufferPool`]-backed [`Bytes`](bytes::Bytes): it returns the buffer
/// when the last reference to those bytes is dropped, which is what lets the
/// query path keep a chunk alive for as long as a zero-copy view points into
/// it and still get the buffer back afterwards.
pub(super) struct PooledBuffer {
    /// `None` only between [`Drop`] taking the buffer and the struct going
    /// away, which no `as_ref` can observe.
    buf: Option<Vec<u8>>,
    pool: Arc<BufferPool>,
    /// Whether this buffer counts against [`PoolState::charged`] — set by
    /// [`BufferPool::obtain`] from the [`WaitPolicy`] in force when it was
    /// taken, and carried here rather than re-derived at release so that a
    /// policy granted in between cannot leave the count wrong.
    charged: bool,
    /// The write an instrumented binary hears this buffer filled by, begun
    /// as it was taken, on the thread that fills it, and ended by
    /// [`PooledBuffer::wrote`].
    #[cfg(feature = "introspect")]
    writing: Option<pgdt_core::internal::Writing>,
}

impl PooledBuffer {
    /// The bytes, for a caller that is about to fill them.
    pub(super) fn as_mut(&mut self) -> &mut [u8] {
        self.buf.as_deref_mut().unwrap_or(&mut [])
    }

    /// A write begins on the calling thread, where the buffer was taken on
    /// another: a fetched pallet's decode, handed to the blocking pool.
    #[cfg(feature = "introspect")]
    pub(super) fn begins(&mut self) {
        self.writing = Some(pgdt_core::internal::writing());
    }

    /// Its first `len` bytes were filled as `how` says, on the thread the
    /// write began on, which says so before it hands them on: where an
    /// instrumented binary hears a chunk's write (`pgdt_core::instrument`'s
    /// placement).
    #[cfg(feature = "introspect")]
    pub(super) fn wrote(&mut self, len: usize, how: pgdt_core::internal::Wrote) {
        if let (Some(writing), Some(buf)) = (self.writing.take(), self.buf.as_deref()) {
            writing.wrote(&buf[..len.min(buf.len())], how);
        }
    }
}

impl AsRef<[u8]> for PooledBuffer {
    fn as_ref(&self) -> &[u8] {
        self.buf.as_deref().unwrap_or(&[])
    }
}

impl Drop for PooledBuffer {
    fn drop(&mut self) {
        if let Some(buf) = self.buf.take() {
            #[cfg(feature = "introspect")]
            pgdt_core::internal::released(&buf);
            self.pool.release(buf, self.charged);
        }
    }
}

#[cfg(test)]
mod tests;
