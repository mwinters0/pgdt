//! The parcel cache and the decode budget every compressed source
//! reads through: a parcel decoded once into a pooled slot, sliced zero-copy or
//! copied into a read straddling it, the decoders standing between a pallet's
//! parcels, what a decoder may hold beside them, and how a range may be cut
//! given which of the two arms a read takes.

use std::ops::Range;
use std::sync::{Arc, Condvar, Mutex};

use bytes::Bytes;
use tokio::sync::Notify;

use pgdt_core::Result;

use crate::parallelism::WorkerMemory;
use crate::partition::{PartitionRead, Partitioning, RetainedUnit};
use crate::source::holdings::{Held, Holdings};
use crate::source::pool::{BufferPool, POOL_DEPTH, PooledBuffer};
use crate::source::runs::Seats;
use crate::source::{SCAN_CHUNK_DEFAULT_SIZE_BYTES, WaitPolicy};

use super::{Codec, piece_of, short_read};

mod standing;

pub(super) use self::standing::{InHand, Standing};

/// One parcel's plaintext, decoded into a pooled slot.
///
/// The slot returns to its pool when the last [`Bytes`](bytes::Bytes) viewing it drops
/// together with the retention list's own reference, which is what lets a
/// read inside this parcel be a zero-copy slice rather than a copy
/// (`docs/design/decisions.md`, "D15").
pub(super) struct DecodedParcel {
    /// A slot sized to the file's *largest* parcel, so every parcel fits every
    /// slot; `len` is what this parcel actually holds.
    pub(super) slot: PooledBuffer,
    pub(super) len: usize,
}

impl DecodedParcel {
    /// This parcel's plaintext — the slot cut down to what the parcel holds.
    fn bytes(&self) -> &[u8] {
        &self.slot.as_ref()[..self.len]
    }

    /// The `len` bytes at uncompressed `offset`, a read lying inside this
    /// parcel, whose first byte is at `base`: a **slice of the parcel**, so the
    /// common case copies nothing.
    ///
    /// The read's covering parcel is the one at or below `offset`, so the
    /// checked subtraction is what keeps an index that says otherwise a refusal
    /// rather than a panic.
    pub(super) fn slice(self: Arc<Self>, base: u64, offset: u64, len: usize) -> Result<Bytes> {
        let start = offset
            .checked_sub(base)
            .and_then(|at| usize::try_from(at).ok())
            .ok_or_else(short_read)?;
        if start + len > self.len {
            return Err(short_read());
        }
        Ok(Bytes::from_owner(ParcelView(self)).slice(start..start + len))
    }

    /// Copy what this parcel, whose first byte is at `base`, answers of the
    /// read `offset..end` into `out`, the read's own buffer, and say how many
    /// bytes that was — none where the two do not overlap. A read straddling
    /// a boundary is assembled from one call a covering parcel.
    pub(super) fn copy_piece(&self, base: u64, offset: u64, end: u64, out: &mut [u8]) -> usize {
        let Some((at, from, n)) = piece_of(base..base + self.len as u64, offset, end) else {
            return 0;
        };
        let within = (from - base) as usize;
        out[at..at + n].copy_from_slice(&self.bytes()[within..within + n]);
        n
    }
}

/// The owner behind a [`Bytes`] sliced out of a decoded parcel: a share of the
/// parcel, so the slot outlives every view into it.
struct ParcelView(Arc<DecodedParcel>);

impl AsRef<[u8]> for ParcelView {
    fn as_ref(&self) -> &[u8] {
        self.0.bytes()
    }
}

/// The parcel slot's pool, and the decoded parcels it is currently holding,
/// keyed by the file's parcel number, on either arm.
///
/// **This is the second pool a source with two slot sizes takes**, not a
/// second size announced into the chunk pool: [`BufferPool::hinted`] is one
/// value driving both [`BufferPool::keeps`] and [`BufferPool::slot_bytes`], so
/// one pool serving both sizes is wrong for one of them either way.
///
/// **Retention is what makes per-call parcel decode affordable**: a parcel
/// decoded afresh per call would repeat its decode once per chunk inside it,
/// where a retained parcel makes the next read a slice. The retained set is
/// drained to [`BufferPool::slots`] less one before each decode takes its
/// slot.
///
/// **A retained parcel occupies a slot rather than adding to the free list**,
/// eviction happening *before* a slot is taken ([`ParcelCache::slot`]) so the
/// evicted buffer is what the next decode reuses. **The retained list and the
/// free list share one count** — this list reserves what it holds
/// ([`BufferPool::reserve`]) — so one reader's ceiling is `slots * parcel`, and
/// `workers` readers decoding at once hold up to `slots − 1 + workers` parcels.
///
/// **A parcel is decoded once however many readers miss on it together**
/// ([`ParcelCache::claim`]): a fused worker's tail read lands in the pallet its
/// successor owns, so on the parallel path two misses on one parcel are the
/// common case rather than a race.
///
/// *Rejected: retaining one parcel on the serial path.* A cap of one makes
/// [`ParcelCache::slot`] keep zero and drain before every decode, so any
/// outstanding view forces a fresh allocation of the parcel slot.
pub(crate) struct ParcelCache {
    /// Slot size: the file's largest parcel. Every slot fits every parcel, a
    /// decode being handed its parcel's own length of it, and it is what the
    /// pool is hinted with so a slot survives
    /// [`POOL_MAX_BYTES`](crate::source::pool::POOL_MAX_BYTES).
    pub(super) parcel: usize,
    pub(super) pool: Arc<BufferPool>,
    /// The retained parcels and the decodes in flight, under **one lock**.
    pub(super) retention: Mutex<Retention>,
    /// The readers of the source this is of, none where no run is reading it.
    seats: Arc<Seats>,
}

/// What [`ParcelCache`] holds behind its lock.
///
/// **The decodes in flight sit under the retention list's own mutex**, so
/// the one acquisition a lookup always took answers all three cases of
/// [`ParcelCache::claim`]: a read colliding with no other reader pays nothing
/// for the case where one does. *Rejected:* a map of its own, which puts a
/// second lock in front of every miss.
#[derive(Default)]
pub(super) struct Retention {
    /// Retained parcels by index, least-recently-used first.
    pub(super) parcels: Vec<(usize, Arc<DecodedParcel>)>,
    /// The parcels a reader is decoding now, one flight each. Never an index
    /// [`Retention::parcels`] also holds: a claim decodes only what neither
    /// list has, and its landing moves it from this list to that one.
    decoding: Vec<(usize, Arc<Flight>)>,
}

/// What [`ParcelCache::claim`] answers for one parcel.
pub(super) enum Claim<'a> {
    /// Retained, and promoted to most-recently-used.
    Hit(Arc<DecodedParcel>),
    /// Another reader is decoding it. Wait on the flight rather than decode
    /// it a second time, and claim again if it comes down empty.
    Wait(Arc<Flight>),
    /// Neither retained nor in flight: the caller decodes it, into
    /// [`ParcelCache::slot`], and lands it.
    Decode(Decoding<'a>),
}

/// One parcel a reader is decoding, which every other miss on it waits for.
///
/// It comes down holding the parcel, or **empty** where its decoder failed or
/// was dropped — a fetched read's future cancelled mid-fetch included — and
/// a waiter that sees it empty claims again, so one of them decodes. **An
/// error is not handed to the waiters**: the failure is the decoder's, and a
/// waiter that fails the same way does so on a decode of its own, which keeps
/// the error unshared and the parcel never half-landed.
///
/// **Two ways to wait, because the two sources wait differently**: the local
/// one blocks the thread its read already runs on, a reader's own or a
/// blocking-pool thread
/// ([`Flight::wait`]), the fetched one awaits ([`Flight::landed`]). A landing
/// wakes both.
pub(super) struct Flight {
    state: Mutex<Landing>,
    blocking: Condvar,
    awaiting: Notify,
}

enum Landing {
    Decoding,
    Landed(Arc<DecodedParcel>),
    Abandoned,
}

impl Flight {
    fn new() -> Self {
        Self {
            state: Mutex::new(Landing::Decoding),
            blocking: Condvar::new(),
            awaiting: Notify::new(),
        }
    }

    /// Bring it down, holding `parcel` or empty, and wake every waiter.
    fn land(&self, parcel: Option<Arc<DecodedParcel>>) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = match parcel {
            Some(parcel) => Landing::Landed(parcel),
            None => Landing::Abandoned,
        };
        self.blocking.notify_all();
        self.awaiting.notify_waiters();
    }

    /// `None` while the decode is running; once down, the parcel or `None`.
    fn outcome(&self) -> Option<Option<Arc<DecodedParcel>>> {
        match &*self.state.lock().unwrap_or_else(|e| e.into_inner()) {
            Landing::Decoding => None,
            Landing::Landed(parcel) => Some(Some(Arc::clone(parcel))),
            Landing::Abandoned => Some(None),
        }
    }

    /// The parcel once it is down, blocking this thread until then; `None`
    /// where it came down empty and the caller claims again.
    pub(super) fn wait(&self) -> Option<Arc<DecodedParcel>> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match &*state {
                Landing::Decoding => {
                    state = self.blocking.wait(state).unwrap_or_else(|e| e.into_inner());
                }
                Landing::Landed(parcel) => return Some(Arc::clone(parcel)),
                Landing::Abandoned => return None,
            }
        }
    }

    /// [`Flight::wait`], awaited. The notification is enabled *before* the
    /// state is read, so a landing between the two is not missed.
    pub(super) async fn landed(&self) -> Option<Arc<DecodedParcel>> {
        loop {
            let notified = self.awaiting.notified();
            let mut notified = std::pin::pin!(notified);
            notified.as_mut().enable();
            if let Some(outcome) = self.outcome() {
                return outcome;
            }
            notified.await;
        }
    }
}

/// The claim to decode one parcel ([`Claim::Decode`]). It is landed with the
/// parcel ([`Decoding::land`]); dropped without landing — a failed decode, a
/// cancelled future — it brings its flight down empty, so no waiter is left
/// on a decode nobody is running.
pub(super) struct Decoding<'a> {
    cache: &'a ParcelCache,
    index: usize,
    flight: Option<Arc<Flight>>,
}

impl Decoding<'_> {
    /// Retain `parcel` as most-recently-used and hand it to every reader
    /// waiting on it. [`ParcelCache::slot`] has already made room, so nothing
    /// is evicted here but where no run is left reading: a decode a cancelled
    /// reader left running lands past the drain its run's end made, with no
    /// later decode to make another.
    pub(super) fn land(mut self, parcel: DecodedParcel) -> Arc<DecodedParcel> {
        let parcel = Arc::new(parcel);
        self.settle(Some(Arc::clone(&parcel)));
        parcel
    }

    fn settle(&mut self, parcel: Option<Arc<DecodedParcel>>) {
        let Some(flight) = self.flight.take() else {
            return;
        };
        {
            let mut retention = self.cache.retention.lock().unwrap_or_else(|e| e.into_inner());
            retention.decoding.retain(|(i, _)| *i != self.index);
            if let Some(parcel) = &parcel {
                retention.parcels.push((self.index, Arc::clone(parcel)));
                self.cache.pool.reserve(retention.parcels.len());
            }
        }
        flight.land(parcel);
        if self.cache.seats.reading() == 0 {
            self.cache.give_back();
        }
    }
}

impl Drop for Decoding<'_> {
    fn drop(&mut self) {
        self.settle(None);
    }
}

impl ParcelCache {
    /// The cache for a file whose largest parcel is `parcel` plaintext bytes, or
    /// `None` where there is no parcel slot to build
    /// one around: a file with no parcels at all, or a parcel longer than a
    /// length on this target.
    ///
    /// **Whether the parcel is *affordable* is a separate question and a later
    /// one** ([`ParcelCache::affordable`]): the answer depends on a budget the
    /// caller has not stated yet at construction.
    pub(super) fn for_parcel(parcel: u64, seats: Arc<Seats>) -> Option<ParcelCache> {
        if parcel == 0 {
            return None;
        }
        let parcel = usize::try_from(parcel).ok()?;
        let pool = BufferPool::parcels();
        pool.hint(parcel);
        Some(ParcelCache { parcel, pool, retention: Mutex::new(Retention::default()), seats })
    }

    /// What **one concurrent reader** of this file holds while it decodes
    /// parcels, in bytes: one parcel slot, the chunk buffer a straddling read
    /// is assembled into, and the decoder's own retention — the one decode a
    /// reader keeps standing between a pallet's parcels ([`Standing`]), so no
    /// term grows for keeping it (`docs/design/decisions.md`, "D15").
    ///
    /// **One parcel, because the parcel a reader decodes *becomes* the parcel it
    /// retains**: [`ParcelCache::slot`] drains the retention list to
    /// `slots() - 1` before taking a slot, and [`Decoding::land`] pushes
    /// that same buffer's parcel onto the list it just drained. The rest of the
    /// list is `slots() - 1` parcels shared by every reader, and is
    /// [`WorkerMemory`]'s second term.
    ///
    /// It is one number with three consumers — [`ParcelCache::affordable`],
    /// [`partition_advice`] and [`ParcelCache::worker_memory`]. *Rejected:*
    /// two statements of the one cost, which is how a divisor comes to charge
    /// nothing for the decoder.
    pub(super) fn reader_bytes(&self, chunk_bytes: u64, decode_bytes: u64) -> u64 {
        (self.parcel as u64).saturating_add(chunk_bytes).saturating_add(decode_bytes)
    }

    /// What **the parcel path costs at `workers` concurrent readers**: the
    /// per-reader charge above, plus the retention list those readers share
    /// ([`WorkerMemory`]).
    ///
    /// **The shared term is `(POOL_DEPTH.max(workers) − 1) × parcel`, and it is
    /// arithmetic from this pool rather than a measured term**: the free list
    /// and the retention list share the pool's slots
    /// ([`BufferPool::reserve`]), and [`ParcelCache::slot`] drains to
    /// `slots - 1` before obtaining the buffer [`Decoding::land`] then
    /// pushes onto that same list, so the pool holds `slots - 1 + workers`
    /// parcels while each worker holds one parcel at a time — a reader waiting on
    /// another's decode holding none ([`ParcelCache::claim`]). No test asserts
    /// that bound past one reader. *Rejected:* charging
    /// `2 × workers` plus a decaying floor
    /// (`docs/design/decisions.md`, "D4"; `parallel-peak-rss`).
    fn worker_memory(&self, chunk_bytes: u64, decode_bytes: u64) -> WorkerMemory {
        WorkerMemory::per_worker(self.reader_bytes(chunk_bytes, decode_bytes))
            .pooling(self.parcel as u64, POOL_DEPTH)
    }

    /// Whether `budget` admits one such reader — the line that decides between
    /// parcel decode and the piecewise arm
    /// (`docs/design/decisions.md`, "D15").
    ///
    /// **It is asked of *one* reader and charges that reader's share of the
    /// retention list with it**: a pool serving a single reader still holds
    /// [`POOL_DEPTH`] slots, so admitting the path on the per-reader charge
    /// alone would allow `(POOL_DEPTH − 1)` parcels the caller never granted.
    /// The chunk and the decoder come off the top, both being paid on the
    /// streaming path too, so what a decline saves is the parcel slots.
    ///
    /// **It does not hold on the query path, and `KD23` is that defect.** A
    /// query partition is cut over a whole `Block` rather than through
    /// [`Partitioning::window_end`]'s window, so a held batch can pin several
    /// parcels where this charges one. The decline it draws on a large-parcel
    /// file is accepted rather than worked around: it is reported
    /// (`pgdt_query`'s `compressed_parcel_path_declined`), and a caller who
    /// wants the path back states a budget.
    ///
    /// *Rejected: a fixed refusal line beside a fixed budget*
    /// (`docs/design/decisions.md`, "D15"). Reading the line off the budget
    /// makes the stated number true: a parcel the caller did not allow room for
    /// is never decoded whole.
    ///
    /// **What it declines is memory, not seekability**: a file written with
    /// `xz -T0`'s ordinary blocks or larger is declined under the default
    /// budget and does have parallelism to lose, which
    /// `--memory` or `Parallelism::Workers` reverses.
    pub(super) fn affordable(&self, chunk_bytes: u64, decode_bytes: u64, budget: u64) -> bool {
        self.worker_memory(chunk_bytes, decode_bytes).at(1) <= budget
    }

    /// Parcel `index` retained, in flight, or this caller's to decode — one
    /// acquisition of the lock deciding which ([`Retention`]).
    pub(super) fn claim(&self, index: usize) -> Claim<'_> {
        let mut retention = self.retention.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = retention.parcels.iter().position(|(i, _)| *i == index) {
            let entry = retention.parcels.remove(at);
            let parcel = Arc::clone(&entry.1);
            retention.parcels.push(entry);
            return Claim::Hit(parcel);
        }
        if let Some((_, flight)) = retention.decoding.iter().find(|(i, _)| *i == index) {
            return Claim::Wait(Arc::clone(flight));
        }
        let flight = Arc::new(Flight::new());
        retention.decoding.push((index, Arc::clone(&flight)));
        Claim::Decode(Decoding { cache: self, index, flight: Some(flight) })
    }

    /// A slot to decode into, after making room for it: least-recently-used
    /// parcels are dropped down to one below the slot count *first*, so the
    /// buffer this take reuses is usually the one that eviction just released.
    ///
    /// **Eviction before acquisition is a reuse rule, not a progress
    /// guarantee**: a retained parcel is normally also the parcel some reader is
    /// holding a view into, so the drain may free no slot at all. That is why
    /// the parcel pool is never granted a wait
    /// (`DecodeBudget`'s `Held::policy`, and `docs/design/decisions.md`, "D5").
    /// A parcel evicted while a [`Bytes`](bytes::Bytes) still views it stays alive until that
    /// view drops.
    ///
    /// **The reservation is lowered before the evicted parcels drop**, and the
    /// order is load-bearing: a release seeing the pre-eviction reservation
    /// would find no room and discard the very buffer this take is about to
    /// reuse.
    pub(super) fn slot(&self) -> PooledBuffer {
        self.give_back();
        self.pool.obtain(self.parcel)
    }

    /// Drop least-recently-used parcels down to one below the slot count —
    /// the drain a decode makes before it takes its slot, made **at once**
    /// where a reader parks or a run ends, so its share of the list, counted
    /// and not its own parcels, is returned then rather than at the next
    /// decode (`docs/design/decisions.md`, "D162", "D324").
    ///
    /// What a reader still views stays alive until its view drops, as with
    /// any eviction; what is left is `slots − 1` retained parcels beside the
    /// one each reader still reading holds. A decode in flight lands after
    /// it, so the retained parcels can briefly stand past the drain, until the
    /// next decode drains them.
    pub(super) fn give_back(&self) {
        let keep = self.pool.slots().saturating_sub(1);
        let evicted = {
            let mut retention = self.retention.lock().unwrap_or_else(|e| e.into_inner());
            let over = retention.parcels.len().saturating_sub(keep);
            let evicted: Vec<_> = retention.parcels.drain(..over).collect();
            self.pool.reserve(retention.parcels.len());
            evicted
        };
        drop(evicted);
    }
}

/// **The budget policy both compressed arms hold**: the runs reading the
/// source, the two pools their bytes are divided between, its standing
/// decoders, and the answers derived from them — which arm a read takes
/// ([`DecodeBudget::parcel_path`]), what a reader of this file costs
/// ([`DecodeBudget::parcel_worker_memory`]), and how a range may be cut
/// ([`DecodeBudget::partitions`]).
///
/// **Held by the owner its source is built over** ([`Holdings::hold`]), which
/// sizes it as runs register and end, readers park and resume, and a loop
/// states its read size and its wait: its source hears none of it
/// (`docs/design/decisions.md`, "D327").
///
/// **One value both sources hold, never a branch on the provider.** Nothing
/// this policy *answers* differs by transport, which reaches it as the
/// `decode_bytes` its constructor is handed and as whether a loop's wait
/// reaches its chunk pool; two copies of one charge policy stay right exactly
/// until one of them is edited (`docs/design/decisions.md`, "D15").
pub(crate) struct DecodeBudget {
    /// The chunk pool: what a read spanning more than one parcel is assembled
    /// into, and what a piecewise read fills.
    pub(super) pool: Arc<BufferPool>,
    /// The parcel cache, or `None` where this file has no parcels to decode.
    /// Present does not mean *taken*: [`DecodeBudget::parcel_path`] decides per
    /// read, a parcel the caller's budget cannot hold being streamed.
    pub(super) parcels: Option<Arc<ParcelCache>>,
    /// What one decode of this file retains beyond the slot it writes into:
    /// the backend's own state, and whatever the *provider* holds while it
    /// decodes.
    ///
    /// **It is the one term the transport moves**, so it is stated by whoever
    /// builds this policy rather than derived here — [`CompressedFileSource::over`](crate::CompressedFileSource::over) pays
    /// for a compressed input chunk its source does not lend,
    /// [`FetchedCompressedSource::assembled`](crate::FetchedCompressedSource::assembled) for the window its source lends out of.
    ///
    /// **Read once, at construction**: it is a property of the file and of the
    /// backend, not of a range.
    pub(super) decode_bytes: u64,
    /// **The part of `decode_bytes` one decode holds whatever the budget**: the
    /// codec's [`lending_footprint`](super::Codec::lending_footprint), which no
    /// floor shrinks (`docs/design/decisions.md`, "D288").
    decoder_bytes: u64,
    /// The runs reading the dump, and the readers of theirs still reading,
    /// as its owner seats them: what they may hold together, in bytes, is
    /// what **both** pools share, and the largest of them decides the arm a
    /// read takes. The **parcel** pool's depth is the readers still reading
    /// past [`POOL_DEPTH`], one retained parcel per concurrent reader. The
    /// chunk pool's is not: a chunk buffer here is taken by one read and
    /// returned when its bytes are dropped, and keeps the replay path's depth.
    /// The readers still reading are also how many decoders the parcel path
    /// may hold ([`DecodeBudget::standing`]).
    seats: Arc<Seats>,
    /// The parcel path's decoders, standing between a pallet's parcels or in
    /// a reader's hand, one a reader still reading at most.
    standing: Arc<Standing>,
    /// **Whether a loop's permission to wait reaches the chunk pool**: a local
    /// file's, whose reads take their buffers off the runtime's tasks; never
    /// a fetched one's, which takes its buffer on them
    /// ([`FetchedCompressedSource`](crate::FetchedCompressedSource)). The
    /// parcel pool's holder retains, so it never waits whatever a loop
    /// permits (`docs/design/decisions.md`, "D5").
    waits: bool,
}

impl DecodeBudget {
    /// The policy for a file whose parcel slot is `slot` plaintext bytes —
    /// its largest parcel — over the `decode_bytes` its provider states,
    /// `decoder_bytes` of them one decode's alone.
    ///
    /// The parcel slot is sized from that or refused
    /// ([`ParcelCache::for_parcel`]), and the budget is held by `holdings`,
    /// the owner its source is built over, and divided before this returns:
    /// a source is readable before any run registers with its owner, and one
    /// built while a run reads is sized for it ([`Holdings::hold`]). `waits`
    /// says whether a loop's permission to wait reaches the chunk pool.
    pub(super) fn over(
        slot: u64,
        decode_bytes: u64,
        decoder_bytes: u64,
        waits: bool,
        holdings: &Holdings,
    ) -> Arc<Self> {
        let seats = holdings.seats();
        let budget = Arc::new(Self {
            pool: BufferPool::chunks(),
            parcels: ParcelCache::for_parcel(slot, Arc::clone(&seats)).map(Arc::new),
            decode_bytes,
            decoder_bytes,
            standing: Arc::new(Standing::over(Arc::clone(&seats))),
            seats,
            waits,
        });
        holdings.hold(&budget);
        budget
    }

    /// Divide what the runs reading may hold together between the two pools,
    /// **chunks first**.
    ///
    /// One number bounds the source, not each of its pools, so the
    /// parcel pool is given what is left after the chunk pool's own ceiling
    /// (`BufferPool::held_bytes`), its slot count at its slot size — up to
    /// [`POOL_DEPTH`] slots, fewer where the budget affords fewer. Chunks
    /// come first because that pool is the one every read path uses and the
    /// one the pool-miss cost was measured through (`chunk-size`).
    ///
    /// Recomputed whole as a run registers or ends and as a chunk is
    /// announced, under the seats' lock ([`Seats::hear`]), rather than
    /// composed incrementally, so a read size and a run may arrive in either
    /// order and a source whose owner is never told either still holds a
    /// coherent split ([`Held`]).
    ///
    /// **The parcel pool's depth counts the readers still reading**: a parked
    /// one's share of the retention list is no longer kept for it.
    fn apportion(&self) {
        let budget = self.seats.bytes();
        self.pool.set_limits(budget, POOL_DEPTH);
        if let Some(parcels) = &self.parcels {
            // One retained parcel per concurrent reader, and never fewer than
            // the pool's own depth: a parcel pool of one drains before every
            // decode, so it stops pooling exactly when a caller is holding a
            // parcel. That argues for a shallower floor; this is
            // `POOL_DEPTH`'s, inherited.
            //
            // **The count seated is the one each run was *carved*, not the count
            // `worker_count` then delivers.** They agree under
            // discovery and diverge where a stated `--jobs` outruns a stated
            // budget.
            //
            // Deficiency register: `deficiency: KD21` — the slot count is then
            // bounded by the pool's byte budget rather than by the delivered
            // count, and the lists fill to it while each delivered reader
            // decodes into a buffer besides, so the source holds more than the
            // stated budget. **(c) unowned**; closing it means telling the
            // pool the *delivered* count, or [`BufferPool::slots`] reserving
            // for the decodes in flight — either reworks a pool's sizing rule.
            // A reader parking there lowers no slot count either: its
            // depth comes off the count registered, under which the budget
            // still binds — so the ledger credits a park only the budget's
            // fall (`Terms`), nothing until the readers left reading are
            // fewer than it affords.
            parcels
                .pool
                .set_limits(budget.saturating_sub(self.pool.held_bytes()), self.seats.depth());
        }
    }

    /// The chunk the arm a read takes is decided at
    /// ([`DecodeBudget::parcel_path`]): the length a read loop announced
    /// ([`Holdings::set_read_size`]), or
    /// [`crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES`] where none has yet. What a
    /// plan prices it at is the chunk its question states
    /// (`docs/design/decisions.md`, "D7").
    ///
    /// **The fallback is the chunk a scan settles at, not
    /// [`POOL_MAX_BYTES`](crate::source::pool::POOL_MAX_BYTES)**, which would decline the
    /// parcel path on files that fit (`docs/design/decisions.md`, "D4").
    ///
    /// **It is charged once a reader, and the chunk pool's free list beside it
    /// is charged nowhere** (`docs/design/decisions.md`, "D4").
    // Deficiency register: `deficiency: KD24` — that free list is a different
    // population from the per-reader buffer this bills, so a stated budget is
    // short by `⌊budget/chunk⌋.clamp(1, POOL_DEPTH)` chunks: flat in the
    // count, since the depth is a constant, and linear in whatever chunk the
    // caller announced. It is never *above* the stated budget unless one
    // chunk is. **(c)
    // unowned**; closing it means a count-independent term, which
    // [`WorkerMemory`] does not have.
    fn charged_chunk_bytes(&self) -> u64 {
        match self.pool.announced_bytes() {
            Some(len) => len as u64,
            None => SCAN_CHUNK_DEFAULT_SIZE_BYTES as u64,
        }
    }

    /// What concurrent parcel-path readers of this file, each reading `chunk`
    /// bytes at a time, would cost, whether or not the budget admits one:
    /// [`ParcelCache::worker_memory`] over that chunk and this source's decoder
    /// charge — the per-reader charge and the retention list shared beside
    /// it, as one shape, the decoder's own footprint stated as the decode no
    /// floor shrinks (`docs/design/decisions.md`, "D288").
    ///
    /// It composes the recommendation's shape
    /// ([`ByteRangeSource::default_worker_memory`](crate::ByteRangeSource::default_worker_memory)); the gate
    /// ([`ParcelCache::affordable`]) reads [`ParcelCache::worker_memory`] itself
    /// and the advice ([`partition_advice`]) builds the same shape from
    /// [`ParcelCache::reader_bytes`], which
    /// `the_recommendation_an_allowance_is_solved_against_is_the_scans_own_charge`
    /// holds alike.
    pub(super) fn parcel_worker_memory(&self, chunk: usize) -> Option<WorkerMemory> {
        let cache = self.parcels.as_ref()?;
        let memory = cache.worker_memory(chunk as u64, self.decode_bytes);
        Some(memory.decoding(self.decoder_bytes))
    }

    /// The parcel path, or `None` where a read goes through the
    /// piecewise arm: no parcels at all, or a reader the largest budget of the
    /// runs reading cannot afford ([`ParcelCache::affordable`]) — that of one
    /// run and never their sum, under which two runs each planned for the
    /// piecewise arm would both leave it (`docs/design/decisions.md`, "D324").
    ///
    /// **The piecewise arm is not free of the budget either** — it holds the
    /// decoder, whatever its provider decodes out of, and the caller's chunk,
    /// which is [`ParcelCache::reader_bytes`] less the parcel slot. So what
    /// declining saves is the plaintext, and a budget below even that
    /// remainder is exceeded rather than honoured.
    pub(super) fn parcel_path(&self) -> Option<&Arc<ParcelCache>> {
        self.parcel_path_under(self.charged_chunk_bytes(), self.seats.largest() as u64)
    }

    /// [`DecodeBudget::parcel_path`] as a run reading `chunk_bytes` at a time
    /// under `budget` would find it, reading alone.
    fn parcel_path_under(&self, chunk_bytes: u64, budget: u64) -> Option<&Arc<ParcelCache>> {
        self.parcels
            .as_ref()
            .filter(|cache| cache.affordable(chunk_bytes, self.decode_bytes, budget))
    }

    /// [`DecodeBudget::parcel_worker_memory`] evaluated at one reader: one
    /// statement of what the parcel path costs
    /// ([`ByteRangeSource::parcel_decode_bytes`](crate::ByteRangeSource::parcel_decode_bytes)).
    pub(super) fn parcel_decode_bytes(&self, chunk: usize) -> Option<u64> {
        Some(self.parcel_worker_memory(chunk)?.at(1))
    }

    /// How a range over `codec`'s file may be cut, read off the arm a read
    /// would actually take in a run reading `chunk` bytes at a time under
    /// `budget` ([`partition_advice`]), moving neither pool.
    ///
    /// The codec is passed in rather than held: the cut points are a property
    /// of the file, which each source already holds, and what this policy
    /// decides is which arm they are priced for.
    pub(super) fn partitions(
        &self,
        codec: &dyn Codec,
        range: Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> Partitioning {
        let chunk_bytes = chunk as u64;
        partition_advice(
            || Starts {
                parcels: codec.parcels().starts_inside(&range).to_vec(),
                pallets: pallet_starts_inside(codec, range),
            },
            self.parcel_path_under(chunk_bytes, budget).map(|cache| &**cache),
            chunk_bytes,
            self.decode_bytes,
        )
    }

    /// Drop the retained parcels over what the readers still reading keep.
    fn give_back(&self) {
        if let Some(parcels) = &self.parcels {
            parcels.give_back();
        }
    }

    /// The decoders of the source this budget is of: one a reader still
    /// reading at most — those of every run registered with its owner less
    /// those parked — each a reader's decode its charge already holds
    /// ([`Standing`]).
    pub(super) fn standing(&self) -> &Arc<Standing> {
        &self.standing
    }
}

/// **What the owner tells a decode budget**, under the lock its readers
/// change under.
impl Held for DecodeBudget {
    /// **What the runs reading may hold, divided between two pools**, as one
    /// registers or ends and a reader parks or resumes. The chunk pool takes
    /// its own ceiling and the parcel pool takes the rest, so the bytes a run
    /// states bound the source rather than each of its pools; the runs'
    /// readers less those parked are the parcel pool's depth past
    /// [`POOL_DEPTH`], one retained parcel per concurrent reader. A run ending
    /// or a reader parking drops at once the least-recently-used retained
    /// parcels over what the readers still reading keep
    /// ([`ParcelCache::give_back`]) and the decoders standing past them
    /// ([`Standing::trim`]); a reader resuming puts the depth back, and the
    /// list regrows as decodes land.
    ///
    /// A budget too small for a whole parcel sends a run reading alone through
    /// the piecewise arm ([`ParcelCache::affordable`]) — the budget is
    /// honoured rather than exceeded by a slot the pool floors at one.
    ///
    /// **A park moves only the pools**: the runs' budgets are untouched, so
    /// which arm a read takes ([`DecodeBudget::parcel_path`]) and how a range
    /// is cut are what they were, a parked reader resuming into the
    /// arrangement it was carved in (`docs/design/decisions.md`, "D162"). The
    /// chunk pool keeps its depth, which no reader count sizes; a parked
    /// reader's chunk is the read it dropped.
    fn settle(&self, _seats: &Seats, give_back: bool) {
        self.apportion();
        if give_back {
            self.give_back();
            self.standing.trim();
        }
    }

    /// The chunk size is announced to the chunk pool, and the split between
    /// the two pools is re-derived: the chunk pool's share is its own ceiling,
    /// which this number is what sizes ([`DecodeBudget::apportion`]).
    fn read_size(&self, len: usize, _seats: &Seats) {
        self.pool.hint(len);
        self.apportion();
    }

    /// **The permission reaches the chunk pool only, and only where its
    /// source takes its buffers off the runtime's tasks.** A chunk buffer is taken by one
    /// read and returned when its bytes are dropped, so a loop releasing each
    /// chunk before its next read holds one of them — the discipline
    /// `BufferPool::obtain` documents. The **parcel** pool's holder is
    /// `ParcelCache`, which *retains*: it is the exempt class, exactly as the
    /// replay loop is, so it is left at [`WaitPolicy::NeverWait`] whatever a
    /// loop permits (`docs/design/decisions.md`, "D5").
    ///
    /// A read that needs both takes the **chunk** slot first and the parcel
    /// slot inside it (`CompressedFileSource::read_by_parcels`), never the
    /// other way round, so a waiting reader holds no parcel slot at all.
    fn policy(&self, policy: WaitPolicy) {
        if self.waits {
            self.pool.set_policy(policy);
        }
    }
}

/// The plaintext offsets at which a pallet of `codec`'s file starts strictly
/// inside `range`: where a parcel-path partition may be cut.
fn pallet_starts_inside(codec: &dyn Codec, range: Range<u64>) -> Vec<u64> {
    codec
        .pallets_in(range.clone())
        .filter_map(|pallet| codec.plaintext(pallet))
        .map(|pallet| pallet.start)
        .filter(|start| *start > range.start && *start < range.end)
        .collect()
}

/// The plaintext offsets strictly inside a range asked of at which a file's
/// pallets start, where it may be cut, and at which its parcels do, where a
/// piece's first read ends.
struct Starts {
    pallets: Vec<u64>,
    parcels: Vec<u64>,
}

/// A compressed source's partitioning advice, read off the **read path it
/// took** rather than off its index.
///
/// Two answers, and which one applies is `parcels`:
///
/// **Parcel-path** — the boundaries are the pallet starts `starts` answers,
/// so a partition is a whole number of pallets, readers cut apart where a
/// decode may begin and a pallet's parcels read by one. A partition costs
/// what one concurrent reader holds — [`ParcelCache::reader_bytes`], the
/// per-reader term of the [`ParcelCache::worker_memory`] whose `at(1)`
/// [`ParcelCache::affordable`] compares a budget against.
///
/// **Piecewise** — one partition, whatever the index says: one live
/// [`PalletRead`](super::PalletRead) goes forward only, so two workers on
/// different partitions would each force the other's pallet to be left and
/// begun again. That is true of both providers: the local one holds one
/// handle behind one mutex ([`LivePallet`](super::LivePallet)), and the fetched
/// one takes its held pallet for a read's duration, so a concurrent read begins
/// a pallet of its own (`docs/design/decisions.md`, "D15").
///
/// Taken as a free function over the pieces of state it reads, the starts
/// asked for only on the arm that cuts, so the piecewise arm is
/// assertable against a file that *does* have pallets.
fn partition_advice(
    starts: impl FnOnce() -> Starts,
    parcels: Option<&ParcelCache>,
    chunk_bytes: u64,
    decode_bytes: u64,
) -> Partitioning {
    let Some(cache) = parcels else {
        // **The piecewise arm charges the chunk buffer and the decode**: the
        // decoder and whatever its provider decodes out of — a local file's
        // input chunk, a fetched parcel's window — which is `decode_bytes`
        // on either arm, the parcel path's own term less its slot
        // (`docs/design/decisions.md`, "D15", "D323").
        //
        // Deficiency register: `deficiency: KD35` — one partition is not
        // what the budget affords: a decoder retains far less than a decoded
        // parcel, so several would fit where the parcels they decode do not,
        // and the budget that sends a file down this arm is exactly the one
        // that would benefit. **What pins the count at one is not the
        // budget**: one live pallet goes forward only on both providers — the
        // local one's [`LivePallet`] behind one mutex, the fetched one's held
        // pallet taken by a read — so two readers would force each other's
        // restarts. The
        // fetched arm's statelessness would have let it serve N partitions
        // for want of cut points alone, and was spent to stop it re-decoding
        // a pallet a scan sits inside ([`HeldPallet`]) — this is where that
        // option went. **(c) unowned**;
        // closing it means a handle per reader — the decoder a parcel-path
        // reader keeps standing ([`Standing`]) is one — and a figure
        // over the count, and the figure is the half this cannot skip.
        return Partitioning::single(chunk_bytes.saturating_add(decode_bytes));
    };
    let Starts { pallets, parcels } = starts();
    // Three statements the piecewise arm above does not make, each
    // because a read inside a decoded parcel is a zero-copy slice of it:
    //
    // - **the retained parcel is the partition, not the chunk**, so a caller
    //   adding its span allowance on top would count the partition's
    //   already-charged bytes twice ([`RetainedUnit`]) — true where a
    //   partition is one parcel, and `KD23` where it is several;
    // - **a worker reads to the end of the parcel its piece begins in, in one
    //   call**, which at the shipped cut width is the whole piece of a pallet
    //   of one ([`PartitionRead::Whole`]);
    // - **the parcel pool's retention list is stated beside the per-reader
    //   charge**, which is what lets `worker_count` solve
    //   for a count rather than divide by one
    //   ([`ParcelCache::worker_memory`]).
    Partitioning::at(pallets, cache.reader_bytes(chunk_bytes, decode_bytes))
        .pooling(cache.parcel as u64, POOL_DEPTH)
        .retaining(RetainedUnit::Partition)
        .reading(PartitionRead::Whole { starts: parcels })
}

#[cfg(test)]
mod tests;
