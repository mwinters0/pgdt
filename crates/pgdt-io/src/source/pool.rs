//! The buffer pool every source but the remote one reads into — a source's
//! chunk pool, and the parcel pool a parcel-path source decodes into — and
//! the byte budget a caller's parallelism hands it.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use crate::memory::DEFAULT_MEMORY_BUDGET;
use crate::parallelism::Parallelism;

use super::WaitPolicy;

/// How deep a [`BufferPool`] would like to be, in slots.
///
/// A scan holds one chunk at a time, so one slot would serve it; the query
/// replay path retains chunks past the read that produced them
/// (`pgdt_query::batch::RetainedChunks`), so the buffer of chunk *N* can still be
/// alive when chunk *N+1* is read — and every chunk a batch's views point into
/// is alive until that batch flushes or its reader parks, which this depth
/// does not cover (`KD54`).
///
/// **It is a compressed source's chunk pool's ceiling on the slot count, and
/// a plain one's floor under the readers it seats (`Seats::depth`); the
/// stated budget lowers it**
/// where a slot is large; the two together are what make a slot able to hold a decoded xz block rather
/// than only a read chunk.
///
/// **It is also the floor under a stated worker count**, not a second number
/// beside it ([`Seats::depth`]): a parcel pool of one makes eviction drain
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

/// The readers a pool seats: those its source was announced
/// ([`ByteRangeSource::hint_parallelism`](crate::ByteRangeSource::hint_parallelism)),
/// less those parked now ([`ByteRangeSource::hint_parked`](crate::ByteRangeSource::hint_parked)).
///
/// **A pool whose readers each hold one buffer while they read is that many
/// deep**, [`POOL_DEPTH`] its floor ([`Seats::depth`]): a compressed source's
/// parcel pool, one retained pallet a reader, and a plain source's chunk pool,
/// one chunk a reader scanning it, where a pool held at [`POOL_DEPTH`] would
/// keep the readers past it waiting on a slot the budget paid for
/// (`docs/design/decisions.md`, "D4", "D162").
///
/// The two counts are stored apart and read without a lock, as
/// [`BufferPool::set_limits`]'s two numbers are: a park racing an
/// announcement can seat one reader stale, which costs a wait or a kept
/// buffer and never a hang, the floor being at least one slot and every
/// charged buffer coming back.
#[derive(Debug)]
pub(super) struct Seats {
    /// The readers announced — one until a count is.
    jobs: AtomicUsize,
    /// How many of them are parked now.
    parked: AtomicUsize,
}

impl Default for Seats {
    fn default() -> Self {
        Self { jobs: AtomicUsize::new(1), parked: AtomicUsize::new(0) }
    }
}

impl Seats {
    /// The readers a caller's [`Parallelism`] announces. **A mapping pass
    /// announces the count it was asked** (`interior::granting_wait`), so
    /// where its budget delivers fewer workers the pool seats more than read:
    /// slack a reader never charges, never a wait.
    pub(super) fn announce(&self, parallelism: Parallelism) {
        self.jobs.store(parallelism.jobs(), Ordering::Relaxed);
    }

    /// One reader parks (`true`) or a parked one resumes (`false`); a resume
    /// past every park counts nothing.
    pub(super) fn park(&self, parked: bool) {
        match parked {
            true => self.parked.fetch_add(1, Ordering::Relaxed),
            false => self
                .parked
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| Some(n.saturating_sub(1)))
                .unwrap_or(0),
        };
    }

    /// How many are parked now.
    #[cfg(test)]
    pub(super) fn parked(&self) -> usize {
        self.parked.load(Ordering::Relaxed)
    }

    /// The depth a pool seating them takes: [`POOL_DEPTH`] or the readers
    /// still reading, whichever is more.
    pub(super) fn depth(&self) -> usize {
        POOL_DEPTH.max(self.reading())
    }

    /// The readers still reading: those announced less those parked, and
    /// one at least.
    pub(super) fn reading(&self) -> usize {
        let jobs = self.jobs.load(Ordering::Relaxed);
        jobs.saturating_sub(self.parked.load(Ordering::Relaxed)).max(1)
    }
}

/// The largest buffer worth keeping, in bytes, for a length nobody has
/// announced as a read size.
///
/// The read path's steady state is chunk-sized — [`crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES`],
/// tunable through `ReadOptions::chunk_size_bytes`. What can be far larger is
/// `pgdt_dump::attach_text`'s reads of the DDL between data blocks, one per
/// contiguous run, made as a map is built and repeated by no scan; holding one of those for the rest of a process would trade
/// what a scan holds resident (`peak-rss`) for an allocation nothing asks for
/// twice.
///
/// **Size stands in for one-off-ness, and the caller is what overrides it**:
/// [`ByteRangeSource::hint_read_size`](crate::ByteRangeSource::hint_read_size) names the length a read loop is about
/// to repeat, and *becomes* the pool's slot size
/// ([`BufferPool::slot_bytes`]), so a buffer of that length is kept however
/// large it is and this constant governs only a pool nobody has announced to.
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
    /// pool [`DEFAULT_MEMORY_BUDGET`] until a caller states one through
    /// [`ByteRangeSource::hint_parallelism`](crate::ByteRangeSource::hint_parallelism), for a parcel pool what its
    /// source's chunk pool leaves of that (`DecodeBudget::apportion`).
    ///
    /// **The pool is bounded in bytes because a parcel pool cannot be bounded
    /// in slots** ([`POOL_DEPTH`] slots of a decoded xz block can be the whole
    /// of a small cgroup). The byte budget makes the count the consequence
    /// ([`BufferPool::slots`]) and the memory the number a caller states.
    ///
    /// **It bounds the free list at or below its own slot size, and not above
    /// it.** [`BufferPool::slots`] clamps to at least one, so a pallet larger
    /// than the budget still gets a slot at that pallet's size; what keeps that
    /// floor from making the budget a fiction is that a decoded xz block is
    /// refused *before* a slot is asked for ([`ParcelCache::affordable`](crate::source::compressed::parcels::ParcelCache::affordable)).
    ///
    /// `Relaxed` for the same reason [`BufferPool::hinted`] is.
    budget: AtomicUsize,
    /// The ceiling on the free list in slots, whatever the budget affords:
    /// [`POOL_DEPTH`], which a compressed source's chunk pool keeps whatever
    /// count is announced, and which a pool seating its readers raises to one
    /// slot per announced reader still reading above it ([`Seats::depth`]):
    /// a parcel pool ([`DecodeBudget::apportion`](crate::source::compressed::parcels::DecodeBudget::apportion))
    /// and a plain source's chunk pool (`LocalFileSource::hint_parallelism`).
    depth: AtomicUsize,
    /// How many of [`BufferPool::slots`] are held by a holder outside the free
    /// list — `0` for every pool but [`ParcelCache`](crate::source::compressed::parcels::ParcelCache)'s, whose retained pallets
    /// own slots of this pool's own unit ([`BufferPool::reserve`]).
    reserved: AtomicUsize,
    /// The read length a caller announced through
    /// [`ByteRangeSource::hint_read_size`](crate::ByteRangeSource::hint_read_size), or `0` for none — the pool's slot
    /// size, and a buffer of exactly this length is kept past
    /// [`POOL_MAX_BYTES`].
    ///
    /// It is an atomic rather than part of the `Mutex` because
    /// `hint_read_size` takes `&self`: a source is shared, and the
    /// announcement must not have to wait behind a `take` on another task.
    /// `Relaxed` is enough — nothing is published through it, and a hint that
    /// arrives a buffer late costs one allocation.
    ///
    /// **One value, so one pool describes one read unit.** It drives both
    /// [`BufferPool::keeps`] and [`BufferPool::slot_bytes`], and a pool asked
    /// to serve two units is wrong for one of them either way, so a source
    /// with a second read unit takes a second pool rather than a second hint.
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
}

impl Default for BufferPool {
    fn default() -> Self {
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
}

impl BufferPool {
    /// A parcel-path source's parcel pool: the default pool, but for the
    /// kind an instrumented binary counts it under.
    pub(super) fn of_parcels() -> Self {
        #[cfg(feature = "introspect")]
        {
            Self { role: pgdt_core::instrument::SlotPool::Parcel, ..Self::default() }
        }
        #[cfg(not(feature = "introspect"))]
        {
            Self::default()
        }
    }

    /// The smallest free buffer that fits `len`, or a fresh allocation —
    /// taken under the guard [`BufferPool::obtain`] is already holding, so
    /// that a waiting acquisition's wait and its take are one critical
    /// section.
    fn pick(state: &mut PoolState, len: usize) -> Vec<u8> {
        let pick = state
            .free
            .iter()
            .enumerate()
            .filter(|(_, buf)| buf.len() >= len)
            .min_by_key(|(_, buf)| buf.len())
            .map(|(i, _)| i);
        match pick {
            Some(i) => state.free.swap_remove(i),
            None => vec![0u8; len],
        }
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
    /// the promise [`ByteRangeSource::hint_wait_policy`](crate::ByteRangeSource::hint_wait_policy) documents.
    ///
    /// An instrumented binary counts each acquisition, each wait and its
    /// length (`pgdt_core::instrument::SlotReading`).
    pub(super) fn obtain(self: &Arc<Self>, len: usize) -> PooledBuffer {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let charged = self.policy() == WaitPolicy::MayWait;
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
        let buf = Self::pick(&mut state, len);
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
    /// A caller pricing a *reader* and a pool sizing a *slot* want different
    /// answers to "nobody has said": the pool's own is [`POOL_MAX_BYTES`], and
    /// a charge divided into a memory allowance wants the chunk the scan is
    /// about to announce ([`DecodeBudget::charged_chunk_bytes`](crate::source::compressed::parcels::DecodeBudget::charged_chunk_bytes)).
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

    /// How many free buffers this pool holds: its depth where the budget
    /// affords it, fewer where a slot is large, never zero.
    ///
    /// **This is what makes the pool block-capable.** At the default chunk it
    /// is its depth, [`POOL_DEPTH`] or the readers it seats; at a decoded xz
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
    /// anything above a slot — the slot when the buffer came back, so a
    /// smaller one announced since holds larger free buffers until they are
    /// taken — and [`BufferPool::reserve`] takes the retained
    /// blocks out of the free list's share — and only for one reader**: with
    /// several decoding at once the retention list outgrows its share by up to
    /// their number ([`ParcelCache::worker_memory`](crate::source::compressed::parcels::ParcelCache::worker_memory)). This is what a source with
    /// **two** read units subtracts before handing the remainder to the second
    /// pool.
    ///
    /// **It bounds the two lists and not a buffer a caller is still holding.**
    /// A [`PooledBuffer`] taken by [`BufferPool::obtain`] is on neither list
    /// until it is released, and a [`ParcelCache`](crate::source::compressed::parcels::ParcelCache) pallet evicted while a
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
    /// source's end, shorter. It does take one other length
    /// — `pgdt_dump::attach_text`'s run read, which is bounded by the spans
    /// it is filling rather than by the hint — and this rule drops that buffer
    /// instead of pooling it wherever it is longer than a slot. The two-unit sources are the
    /// compressed ones, [`CompressedFileSource`](crate::CompressedFileSource) and
    /// [`FetchedCompressedSource`](crate::FetchedCompressedSource), whose `DecodeBudget` takes
    /// a second pool rather than a second hint.
    fn keeps(&self, len: usize) -> bool {
        len <= self.slot_bytes()
    }

    /// State how many slots a holder outside the free list is accounting for.
    ///
    /// The only one is [`ParcelCache`](crate::source::compressed::parcels::ParcelCache)'s retained list, whose pallets hold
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
        if charged {
            state.charged = state.charged.saturating_sub(1);
            drop(state);
            self.returned.notify_one();
        }
    }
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

/// The byte budget a caller's [`Parallelism`] states, as a `usize`, falling
/// back to [`DEFAULT_MEMORY_BUDGET`] where it states none — which is
/// [`Parallelism::default`], and also a `u64` too large to be a length on this
/// target, where the default is the smaller and therefore the safe answer.
pub(super) fn budget_bytes(parallelism: Parallelism) -> usize {
    parallelism
        .memory_bytes()
        .and_then(|bytes| usize::try_from(bytes).ok())
        .unwrap_or(DEFAULT_MEMORY_BUDGET as usize)
}

#[cfg(test)]
mod tests;
