//! The decoded parcels, the standing decoders and the pools every compressed
//! source of a dump draws from: a parcel decoded once into a pooled slot, sliced
//! zero-copy or copied into a read straddling it, and the one budget they are
//! held under, its dump's owner's.

use std::sync::{Arc, Condvar, Mutex, Weak};

use bytes::Bytes;
use tokio::sync::Notify;

use pgdt_core::Result;

use crate::source::WaitPolicy;
use crate::source::pool::{BufferPool, POOL_DEPTH, PooledBuffer};
use crate::source::runs::Seats;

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
    /// A slot at least as long as its stream's *largest* parcel, so one a
    /// stream's parcel leaves fits its next; `len` is what this parcel actually
    /// holds.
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

/// The parcel slot's pool, and the decoded parcels it is currently holding, of
/// every stream of the dump, each keyed by its stream's index and its number
/// there ([`ParcelKey`]).
///
/// **What is dropped first is the least recently used, but for a stream a fold
/// is reading**, whose parcels still wanted are kept past those a piece has
/// gone by ([`Retention::first_dropped`]; `docs/design/decisions.md`, "D342").
///
/// **This is the second pool a budget with two slot sizes takes**, not a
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
/// ([`BufferPool::reserve`]) — so one reader's ceiling is `slots * parcel`, the
/// widest decoded, and `workers` readers decoding at once hold up to `slots − 1
/// + workers` parcels.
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
    /// Its slot size the widest parcel decoded into it so far
    /// ([`ParcelCache::slot`]), which is what lets a slot survive
    /// [`POOL_MAX_BYTES`](crate::source::pool::POOL_MAX_BYTES).
    pub(super) pool: Arc<BufferPool>,
    /// The retained parcels and the decodes in flight, under **one lock**.
    pub(super) retention: Mutex<Retention>,
    /// The readers of the dump, none where no run is reading it.
    seats: Arc<Seats>,
}

/// **Which parcel of the dump**: its stream's index, the very one its source
/// decodes by, and its number in that stream.
///
/// Two streams' parcels of one number are two parcels, and two sources sharing
/// a stream's index share its parcels. **Holding the index is what makes its
/// address a name**: none is freed, and its address given to another, while a
/// parcel is kept under it (`docs/design/decisions.md`, "D332"). *Rejected:*
/// the stream's name, under which two indexes of one stream, their parcels cut
/// apart, answer each other's numbers.
#[derive(Clone)]
pub(super) struct ParcelKey {
    pub(super) index: Arc<dyn Codec>,
    pub(super) parcel: usize,
}

impl ParcelKey {
    pub(super) fn is(&self, other: &ParcelKey) -> bool {
        self.parcel == other.parcel && same_index(&self.index, &other.index)
    }
}

/// Whether `one` and `other` are one stream's index held twice, rather than
/// two that may say the same: what a decoded parcel and a standing decoder of
/// one stream are told from another's by (`docs/design/decisions.md`, "D332").
fn same_index(one: &Arc<dyn Codec>, other: &Arc<dyn Codec>) -> bool {
    std::ptr::addr_eq(Arc::as_ptr(one), Arc::as_ptr(other))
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
    /// Retained parcels, least-recently-used first.
    pub(super) parcels: Vec<Held<Arc<DecodedParcel>>>,
    /// The parcels a reader is decoding now, one flight each. Never a key
    /// [`Retention::parcels`] also holds: a claim decodes only what neither
    /// list has, and its landing moves it from this list to that one.
    decoding: Vec<Held<Arc<Flight>>>,
    /// The parcel a fold has come to, while one reads
    /// ([`ParcelCache::folded`]): the last to say so, where two do.
    folded: Option<ParcelKey>,
    /// The parcels a drain dropped while a reader still viewed them, which a
    /// claim finds for as long as one does: a parcel in memory is not decoded
    /// into a second slot beside the first, past what its readers are billed.
    /// One inside a pallet, dropped ahead of the pallets' first, is often one
    /// being read.
    viewed: Vec<(ParcelKey, Weak<DecodedParcel>)>,
}

/// A parcel [`Retention`] holds, decoded or being decoded.
#[derive(Clone)]
pub(super) struct Held<T> {
    pub(super) key: ParcelKey,
    pub(super) what: T,
    /// **Whether every read its fold foresees has come for it**: a second read
    /// since it was decoded — a piece's own and the last line of the piece
    /// before, in either order — or, where the fold stands in it, any read since
    /// it came to. Set as a claim is answered
    /// ([`ParcelCache::claim`]), unset where a fold comes strictly inside it,
    /// whose next reader has yet to claim it ([`ParcelCache::folded`]). A last
    /// line longer than a read claims it twice, and sets it early: a parcel
    /// then dropped too soon is decoded again.
    taken: bool,
}

impl Retention {
    /// **Which retained parcel a drain drops first**, by its place in the list
    /// (`docs/design/decisions.md`, "D342"):
    ///
    /// 1. by use, one no fold is still to come to — behind the parcel it has
    ///    come to, or another stream's;
    /// 2. by use, one ahead that nobody wants: inside a pallet, which a piece has
    ///    gone by, or the first of several in its pallet that its own piece and
    ///    the last line of the piece before have both come for ([`Held::taken`])
    ///    and nobody views;
    /// 3. any other pallet's first, the furthest first.
    ///
    /// **A pallet's only parcel is kept though both have come for it**: where
    /// each pallet is one parcel, those past a block's end have been read by
    /// pieces of a block that is over, and the next block reads them again from
    /// the nearest on.
    ///
    /// **A first still viewed is kept though both have come for it**: dropped,
    /// it frees no slot, and the decode it makes room for is one parcel more
    /// than the readers are billed. The list's own reference is the one an
    /// unviewed parcel has left.
    ///
    /// **The parcel the fold stands in is wanted until it is taken**, and is then
    /// dropped last, being the nearest; taken, it is one a piece has gone by,
    /// viewed or not. A block ending inside it is read on from
    /// there by the next, and a block entered one piece wide reads it for a last
    /// line before the piece it begins is cut ("D341").
    fn first_dropped(&self) -> usize {
        let Some(folded) = &self.folded else { return 0 };
        let order = |(at, held): &(usize, &Held<Arc<DecodedParcel>>)| {
            let Held { key: ParcelKey { index, parcel }, what, taken } = held;
            if *parcel < folded.parcel || !same_index(index, &folded.index) {
                return (0, *at);
            }
            let (stood_in, parcels) = (*parcel == folded.parcel, index.parcels());
            let (pallet, nth) = parcels.place(*parcel);
            let gone_by = || parcels.in_pallet(pallet) > 1 && Arc::strong_count(what) == 1;
            let done = *taken && (stood_in || gone_by());
            let wanted = !done && (stood_in || nth == 0);
            if wanted { (2, usize::MAX - parcel) } else { (1, *at) }
        };
        self.parcels.iter().enumerate().min_by_key(order).map_or(0, |(at, _)| at)
    }
}

/// What [`ParcelCache::claim`] answers for one parcel.
pub(super) enum Claim<'a> {
    /// Retained, and promoted to most-recently-used; or dropped and still
    /// viewed by another reader ([`Retention::viewed`]), and left dropped.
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
    key: ParcelKey,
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
            let at = retention.decoding.iter().position(|held| held.key.is(&self.key));
            let taken = at.is_some_and(|at| retention.decoding.remove(at).taken);
            if let Some(parcel) = &parcel {
                let (key, what) = (self.key.clone(), Arc::clone(parcel));
                retention.parcels.push(Held { key, what, taken });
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
    /// None retained and none in flight, over the readers `seats` counts.
    fn over(seats: Arc<Seats>) -> Self {
        Self { pool: BufferPool::parcels(), retention: Mutex::default(), seats }
    }

    /// Parcel `parcel` of the stream `index` is of, retained, in flight, or this
    /// caller's to decode — one acquisition of the lock deciding which
    /// ([`Retention`]).
    pub(super) fn claim(&self, index: &Arc<dyn Codec>, parcel: usize) -> Claim<'_> {
        let key = ParcelKey { index: Arc::clone(index), parcel };
        let mut retention = self.retention.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = retention.parcels.iter().position(|held| held.key.is(&key)) {
            let held = retention.parcels.remove(at);
            let parcel = Arc::clone(&held.what);
            retention.parcels.push(Held { taken: true, ..held });
            return Claim::Hit(parcel);
        }
        let viewed = retention.viewed.iter().find(|(dropped, _)| dropped.is(&key));
        if let Some(parcel) = viewed.and_then(|(_, parcel)| parcel.upgrade()) {
            return Claim::Hit(parcel);
        }
        if let Some(held) = retention.decoding.iter_mut().find(|held| held.key.is(&key)) {
            held.taken = true;
            return Claim::Wait(Arc::clone(&held.what));
        }
        let flight = Arc::new(Flight::new());
        let taken = retention.folded.as_ref().is_some_and(|folded| folded.is(&key));
        retention.decoding.push(Held { key: key.clone(), what: Arc::clone(&flight), taken });
        Claim::Decode(Decoding { cache: self, key, flight: Some(flight) })
    }

    /// **A fold over the stream `index` is of has come to its byte `through`**,
    /// or has ended ([`ByteRangeSource::hint_folded`](crate::ByteRangeSource::hint_folded)):
    /// what a drain drops first is read off it ([`Retention::first_dropped`]).
    /// One ending leaves another stream's as it was.
    pub(super) fn folded(&self, index: &Arc<dyn Codec>, through: Option<u64>) {
        let mut retention = self.retention.lock().unwrap_or_else(|e| e.into_inner());
        match through {
            Some(through) => {
                let parcels = index.parcels();
                let parcel = parcels.within(through..through.saturating_add(1)).start;
                let key = ParcelKey { index: Arc::clone(index), parcel };
                if parcels.plaintext(parcel).is_some_and(|within| within.start < through) {
                    let Retention { parcels, decoding, .. } = &mut *retention;
                    let decoded = parcels.iter_mut().map(|held| (&held.key, &mut held.taken));
                    let flying = decoding.iter_mut().map(|held| (&held.key, &mut held.taken));
                    let standing = decoded.chain(flying).filter(|(held, _)| held.is(&key));
                    standing.for_each(|(_, taken)| *taken = false);
                }
                retention.folded = Some(key);
            }
            None => {
                retention.folded =
                    retention.folded.take().filter(|at| !same_index(&at.index, index))
            }
        }
    }

    /// A slot of `len` bytes to decode into, its stream's largest parcel, after
    /// making room for it: parcels are dropped down to one below the slot count
    /// *first*, so the buffer this take reuses is usually the one that eviction
    /// just released.
    ///
    /// **The pool counts its slots at the widest parcel decoded into it**, so a
    /// dump of streams cut at several widths holds no more than its budget
    /// whichever it retains. It widens here and not as a source is built: a
    /// stream whose parcels no budget affords is read in pieces, and costs the
    /// narrower ones no slot (`docs/design/decisions.md`, "D332").
    ///
    /// **Eviction before acquisition is a reuse rule, not a progress
    /// guarantee**: a retained parcel is normally also the parcel some reader is
    /// holding a view into, so the drain may free no slot at all. That is why
    /// the parcel pool is never granted a wait
    /// ([`DecodeBudget::policy`], and `docs/design/decisions.md`, "D5").
    /// A parcel evicted while a [`Bytes`](bytes::Bytes) still views it stays alive until that
    /// view drops.
    ///
    /// **The reservation is lowered before the evicted parcels drop**, and the
    /// order is load-bearing: a release seeing the pre-eviction reservation
    /// would find no room and discard the very buffer this take is about to
    /// reuse. **They drop before the lock is released** ([`give_back`](Self::give_back)).
    // Deficiency register: `deficiency: KD258` — the slots kept are what the
    // seated runs' budgets afford together, and a scan planned once others drew
    // the session's allowance brings its readers and next to no budget (`KD38`).
    // Where such scans are many the readers outnumber the slots, so the drain
    // drops a parcel that a sibling reader of the same block, finishing its last
    // line in it or beginning there, has yet to read, and that reader decodes it
    // again. **A parse splitting one block does it too**, its readers no more
    // than its slots: where a piece scans for longer than its siblings decode,
    // the parcel its last line ends in is the least recently used by then.
    // A fold saying where it has come to keeps the parcels still wanted, which
    // spares most of these and not all. That the parcels are decoded again is
    // counted for both (`slots_parcel_*` on an `introspect` build); that this
    // drain is why is read off the code, and no test holds it. **(c) unowned**,
    // closing it an allowance divided among the scans that share it, or a
    // retention that knows which of a query's parcels are still to be read.
    pub(super) fn slot(&self, len: usize) -> PooledBuffer {
        self.pool.widen(len);
        self.give_back();
        self.pool.obtain(len)
    }

    /// Drop parcels down to one below the slot count, the least recently used
    /// first but for a fold's ([`Retention::first_dropped`]) — the drain a
    /// decode makes before it takes its slot, made **at once** where a reader
    /// parks or a run ends, so its share of the list, counted and not its own
    /// parcels, is returned then rather than at the next decode (`docs/design/decisions.md`, "D162", "D324").
    ///
    /// What a reader still views stays alive until its view drops, as with
    /// any eviction, and is found by a claim until then; what is left is `slots − 1` retained parcels beside the
    /// one each reader still reading holds. A decode in flight lands after
    /// it, so the retained parcels can briefly stand past the drain, until the
    /// next decode drains them.
    ///
    /// **The evicted parcels drop under the lock**: out of the list and not yet
    /// dropped, they are parcels a sibling's drain cannot count, and it takes a
    /// buffer beside them, past what [`WorkerMemory`](crate::WorkerMemory) bills.
    pub(super) fn give_back(&self) {
        let keep = self.pool.slots().saturating_sub(1);
        let mut retention = self.retention.lock().unwrap_or_else(|e| e.into_inner());
        let over = retention.parcels.len().saturating_sub(keep);
        let mut evicted = Vec::with_capacity(over);
        for _ in 0..over {
            let at = retention.first_dropped();
            let Held { key, what: parcel, .. } = retention.parcels.remove(at);
            retention.viewed.push((key, Arc::downgrade(&parcel)));
            evicted.push(parcel);
        }
        self.pool.reserve(retention.parcels.len());
        drop(evicted);
        retention.viewed.retain(|(_, parcel)| parcel.strong_count() > 0);
    }
}

/// **The one decode budget of a dump, its owner's**: the chunk pool and the
/// parcel cache its bytes are divided between, and its standing decoders, which
/// every compressed source built over the owner draws from
/// (`Holdings::decoding`; `docs/design/decisions.md`, "D332").
///
/// **The owner sizes it** as runs register and end, readers park and resume,
/// and a loop states its read size and its wait: no source hears any of it
/// ("D327"). What a reader of one stream is charged, and which arm its reads
/// take, is that stream's own ([`StreamCharge`](super::charge::StreamCharge)).
///
/// *Rejected:* a budget a source, which N sources open at once each fill to
/// every seated run's bytes; the runs' bytes divided among the sources alive,
/// which starves the one being read.
pub(crate) struct DecodeBudget {
    /// The chunk pool: what a read spanning more than one parcel is assembled
    /// into, what a piecewise read fills, and what a first pass answers its
    /// reads in.
    pub(super) pool: Arc<BufferPool>,
    /// The parcel cache. A read decodes into it only where its stream's reader
    /// is affordable, and is streamed where not
    /// ([`StreamCharge::parcel_path`](super::charge::StreamCharge::parcel_path)).
    pub(super) parcels: Arc<ParcelCache>,
    /// The parcel path's decoders, standing between a pallet's parcels or in
    /// a reader's hand: one a reader still reading at most, those of every run
    /// registered with the owner less those parked, whichever streams they
    /// read, each a reader's decode its charge already holds.
    pub(super) standing: Arc<Standing>,
    /// The runs reading the dump, and the readers of theirs still reading,
    /// as its owner seats them: what they may hold together, in bytes, is
    /// what **both** pools share, and the largest of them decides the arm a
    /// read takes. The **parcel** pool's depth is the readers still reading
    /// past [`POOL_DEPTH`], one retained parcel per concurrent reader. The
    /// chunk pool's is not: a chunk buffer here is taken by one read and
    /// returned when its bytes are dropped, and keeps the replay path's depth.
    pub(super) seats: Arc<Seats>,
}

impl DecodeBudget {
    /// The budget of the dump whose readers `seats` counts, its pools empty
    /// and unsized until the owner settles it.
    pub(in crate::source) fn over(seats: Arc<Seats>) -> Self {
        Self {
            pool: BufferPool::chunks(),
            parcels: Arc::new(ParcelCache::over(Arc::clone(&seats))),
            standing: Arc::new(Standing::over(Arc::clone(&seats))),
            seats,
        }
    }

    /// Divide what the runs reading may hold together between the two pools,
    /// **chunks first**.
    ///
    /// One number bounds the dump's compressed sources, not each of them nor
    /// each pool, so the parcel pool is given what is left after the chunk
    /// pool's own ceiling (`BufferPool::held_bytes`), its slot count at its
    /// slot size — up to [`POOL_DEPTH`] slots, fewer where the budget affords
    /// fewer. Chunks come first because that pool is the one every read path
    /// uses and the one the pool-miss cost was measured through (`chunk-size`).
    ///
    /// Recomputed whole as a run registers or ends and as a chunk is
    /// announced, under the seats' lock ([`Seats::hear`]), rather than
    /// composed incrementally, so a read size and a run may arrive in either
    /// order and a source whose owner is never told either still holds a
    /// coherent split.
    ///
    /// **The parcel pool's depth counts the readers still reading**: a parked
    /// one's share of the retention list is no longer kept for it.
    fn apportion(&self) {
        let budget = self.seats.bytes();
        self.pool.set_limits(budget, POOL_DEPTH);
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
        let left = budget.saturating_sub(self.pool.held_bytes());
        self.parcels.pool.set_limits(left, self.seats.depth());
    }

    /// **What the runs reading may hold, divided between two pools**, as one
    /// registers or ends and a reader parks or resumes. The chunk pool takes
    /// its own ceiling and the parcel pool takes the rest, so the bytes a run
    /// states bound the dump's sources together rather than each of its pools;
    /// the runs' readers less those parked are the parcel pool's depth past
    /// [`POOL_DEPTH`], one retained parcel per concurrent reader. A run ending
    /// or a reader parking drops at once the least-recently-used retained
    /// parcels over what the readers still reading keep
    /// ([`ParcelCache::give_back`]) and the decoders standing past them
    /// ([`Standing::trim`]); a reader resuming puts the depth back, and the
    /// list regrows as decodes land.
    ///
    /// A budget too small for a whole parcel sends a run reading alone through
    /// the piecewise arm
    /// ([`StreamCharge::affordable`](super::charge::StreamCharge::affordable))
    /// — the budget is honoured rather than exceeded by a slot the pool floors
    /// at one.
    ///
    /// **A park moves only the pools**: the runs' budgets are untouched, so
    /// which arm a read takes
    /// ([`StreamCharge::parcel_path`](super::charge::StreamCharge::parcel_path))
    /// and how a range is cut are what they were, a parked reader resuming into
    /// the arrangement it was carved in (`docs/design/decisions.md`, "D162").
    /// The chunk pool keeps its depth, which no reader count sizes; a parked
    /// reader's chunk is the read it dropped.
    pub(in crate::source) fn settle(&self, give_back: bool) {
        self.apportion();
        if give_back {
            self.parcels.give_back();
            self.standing.trim();
        }
    }

    /// The chunk size is announced to the chunk pool, and the split between
    /// the two pools is re-derived: the chunk pool's share is its own ceiling,
    /// which this number is what sizes ([`DecodeBudget::apportion`]).
    pub(in crate::source) fn read_size(&self, len: usize) {
        self.pool.hint(len);
        self.apportion();
    }

    /// **The permission reaches the chunk pool only.** A chunk buffer is taken by
    /// one read and returned when its bytes are dropped, so a loop releasing each
    /// chunk before its next read holds one of them — the discipline
    /// `BufferPool::obtain` documents. The **parcel** pool's holder is
    /// `ParcelCache`, which *retains*: it is the exempt class, exactly as the
    /// replay loop is, so it is left at [`WaitPolicy::NeverWait`] whatever a
    /// loop permits (`docs/design/decisions.md`, "D5").
    ///
    /// A read that needs both takes the **chunk** slot first and the parcel
    /// slot inside it (`CompressedFileSource::read_by_parcels`), so a waiting
    /// reader holds no parcel slot but the one a [`ParcelHold`](crate::ParcelHold) keeps between its
    /// reads, on which nobody waits, the parcel pool never being waited on. A
    /// fetched source takes its chunk without the wait permitted
    /// ([`BufferPool::obtain_now`]).
    pub(in crate::source) fn policy(&self, policy: WaitPolicy) {
        self.pool.set_policy(policy);
    }
}

#[cfg(test)]
mod tests;
