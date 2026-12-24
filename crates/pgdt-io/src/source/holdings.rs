//! **What the readers of one opened dump hold, and its one owner**: the chunk
//! pools every plain and archive source of the dump reads into, one a read
//! unit, what a compressed source built over it holds, and the runs and parks
//! that size them, which a reader registers and parks with through a source
//! paired with it (`docs/design/decisions.md`, "D324", "D327").

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use crate::parallelism::Parallelism;

use super::pool::BufferPool;
use super::runs::Seats;
use super::{ReadingRun, WaitPolicy};

mod dump;
mod owned;

pub use self::dump::OpenedDump;
pub(crate) use self::owned::sealed::{Readers, Sealed};
pub use self::owned::{BuiltOver, OwnedSource, Ownerless, ParkedReader, RegisteredRun};

/// **The owner of what the readers of one opened dump hold**: made beside the
/// root source by [`open`](crate::open), and every plain and archive source of
/// the dump built over it — the file's, `toc.dat`'s, an entry's file in a
/// directory, an entry's plaintext — so a query over N entries reads into two
/// chunk pools, sized by every run reading any of them, where each had its own
/// (`docs/design/decisions.md`, "D327"). *Rejected:* held by `pgdt-dump`'s
/// `Opened`, the pools and decoders being this crate's ("D68").
///
/// **A pool a read unit**: the stored bytes' —
/// the plain file's reads, `toc.dat`'s, a directory's entry files' and a
/// custom archive's framed reads — and its entries' plaintext, which a reader
/// decoding one holds while it asks for the input, so a wait granted to a
/// file cut beside it never has it wait on a pool holding its own buffer
/// ("D5"). *Rejected:* a wait policy per source over one pool, a charge being
/// the pool's.
///
/// **A clone is the same owner.** Each pool is made by the first source built
/// over it for that unit, the stored bytes' as a `LocalFileSource` is opened
/// and the plaintext's at an entry's first synchronous read, so an owner
/// nothing plain is built over, a compressed file's, holds no stored pool,
/// and a plaintext one only where an archive inside it is read, and a plain
/// file's no plaintext pool.
///
/// **What a compressed source holds is sized from here too** (`Held`): its
/// decode budget's two pools and its standing decoders, and a first pass's
/// chunk pool, each sized by its own rule from the readers this owner seats,
/// so a first pass and the indexed source it hands over to hear one
/// registration, and nothing is replayed.
///
/// **A run registers with it, never with a source** ([`ReadingRun::register`],
/// [`ParkedReader`](crate::ParkedReader)), and a read loop states its read size
/// and its wait to it; no source built over it hears any of that, but for
/// what a compressed source holds, which it tells (`Held`), and what an
/// archive's compressed entry holds for its own readers, its decode, which
/// the guard registering or parking one of them tells beside it.
///
/// **It holds what the dump is beside them** ([`OpenedDump`]), so a source
/// built over it, or paired with it, knows the dump without a source to ask
/// (`docs/design/decisions.md`, "D330").
#[derive(Clone)]
pub struct Holdings {
    owned: Arc<Owned>,
    dump: OpenedDump,
}

/// **What a compressed source built over an owner holds, sized by its own
/// rule** from the readers the owner seats: a decode budget's chunk and parcel
/// pools and its standing decoders, a first pass's chunk pool. Told under the
/// lock a change to the readers is made under, so a run registering as
/// another ends leaves it sized for the runs left; held by the owner weakly,
/// as long as its source lives ([`Holdings::hold`]).
pub(in crate::source) trait Held: Send + Sync {
    /// Size what it holds for the readers `seats` counts and the bytes their
    /// runs may hold, giving back at once what is held past the readers still
    /// reading where `give_back`: as a run registers or ends, a reader parks
    /// or resumes, and as it is first held.
    fn settle(&self, seats: &Seats, give_back: bool);
    /// The read length a loop is about to repeat ([`Holdings::set_read_size`]),
    /// and what follows from it.
    fn read_size(&self, len: usize, seats: &Seats);
    /// What the read loop about to start permits ([`Holdings::set_policy`]).
    fn policy(&self, policy: WaitPolicy);
}

/// What a [`Holdings`] owns.
#[derive(Default)]
struct Owned {
    /// The readers the pools seat ([`Holdings::hear`]), shared with what a
    /// compressed source holds ([`Holdings::seats`]).
    seats: Arc<Seats>,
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
    /// What the compressed sources built over it hold, as long as each lives
    /// ([`Holdings::hold`]).
    held: Mutex<Vec<Weak<dyn Held>>>,
    /// What each test tapping it hears ([`Holdings::tap`]).
    #[cfg(any(test, feature = "test-support"))]
    taps: Mutex<Vec<Tap>>,
}

/// A test's ear on an owner ([`Holdings::tap`]).
#[cfg(any(test, feature = "test-support"))]
type Tap = Arc<dyn Fn(Told) + Send + Sync>;

/// **What an owner is told**, by the guards a reader registers and parks
/// with and by a read loop, as a test tapping it hears it ([`Holdings::tap`]).
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Told {
    /// One reader of a run begins (`true`), or ends ([`ReadingRun::register`]).
    Run(ReadingRun, bool),
    /// One reader parks (`true`), or resumes ([`ParkedReader`](crate::ParkedReader)).
    Parked(bool),
    /// The read length a loop is about to repeat ([`Holdings::set_read_size`]).
    ReadSize(usize),
    /// What the read loop about to start permits ([`Holdings::set_policy`]).
    Policy(WaitPolicy),
}

impl Holdings {
    /// An owner of nothing yet, for `dump` as its root source is made.
    pub(crate) fn of(dump: OpenedDump) -> Self {
        Self { owned: Arc::default(), dump }
    }

    /// The dump whose readers' holdings these are.
    pub fn dump(&self) -> &OpenedDump {
        &self.dump
    }

    /// **The pool every source built over this owner reads its stored bytes
    /// into**, made at the first ask and sized as the runs heard so far have
    /// it, the read size and the wait announced so far stated to it.
    pub(super) fn stored(&self) -> Arc<BufferPool> {
        self.made(&self.owned.stored)
    }

    /// **The pool every entry built over this owner reads its plaintext
    /// into**, made and sized so.
    pub(super) fn plaintext(&self) -> Arc<BufferPool> {
        self.made(&self.owned.plaintext)
    }

    /// **Hold what a compressed source built over this owner holds**, as long
    /// as that lives: settled now for the runs reading, the read size and the
    /// wait announced so far, and from then on as they change — so a source
    /// built while a run reads, an indexed one a first pass hands over to,
    /// reads as the runs registered have it, nothing replayed.
    pub(in crate::source) fn hold<H: Held + 'static>(&self, held: &Arc<H>) {
        let seats = &*self.owned.seats;
        seats.settle(|| {
            let weak: Weak<dyn Held> = Arc::downgrade(held) as Weak<dyn Held>;
            self.owned.held.lock().unwrap_or_else(|e| e.into_inner()).push(weak);
            if let len @ 1.. = self.owned.read_size.load(Ordering::Relaxed) {
                held.read_size(len, seats);
            }
            held.policy(self.policy());
            held.settle(seats, false);
        });
    }

    /// **The readers this owner seats**, which what a compressed source holds
    /// counts its decoders and its parcels by.
    pub(in crate::source) fn seats(&self) -> Arc<Seats> {
        Arc::clone(&self.owned.seats)
    }

    /// The runs reading as one, their readers inside their bytes, or the
    /// serial path stating nothing where none is: what a first pass's tasks
    /// ahead are afforded by.
    pub(in crate::source) fn together(&self) -> Parallelism {
        self.owned.seats.together()
    }

    fn made(&self, unit: &OnceLock<Arc<BufferPool>>) -> Arc<BufferPool> {
        let pool = Arc::clone(unit.get_or_init(BufferPool::chunks));
        // Settled once it is published, so a change heard meanwhile is
        // settled on it either by that change or here.
        self.owned
            .seats
            .settle(|| pool.set_limits(self.owned.seats.bytes(), self.owned.seats.depth()));
        match self.owned.read_size.load(Ordering::Relaxed) {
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
        #[cfg(any(test, feature = "test-support"))]
        self.told(Told::Run(run, reading));
        self.owned.seats.hear(run, reading, || {
            self.settle_limits();
            self.each_held(|held| held.settle(&self.owned.seats, !reading));
        });
    }

    /// **One of their readers parks (`true`), or a parked one resumes**: its
    /// seat comes off each pool's depth, the free chunks over it dropped at
    /// once (`docs/design/decisions.md`, "D162"). The budget stands. Told by
    /// the guard parking it ([`ParkedReader`](crate::ParkedReader)).
    // Deficiency register: `deficiency: KD203` — the depth is floored at
    // `POOL_DEPTH` for the replay's retained chunks (`Seats::depth`), and the
    // budget a mapping pass is carved holds a chunk a reader, so while no
    // more than `POOL_DEPTH` readers read the slots stay at the lesser of the
    // readers carved and `POOL_DEPTH`, and
    // the chunk a parked reader dropped stays on the free list: the ledger
    // lends what `Terms` credits it, up to `POOL_DEPTH` chunks still
    // resident. **(c) unowned**; promoted by a chunk large beside a ledger's
    // room, or a phase reworking the pool's depth, the fix a floor the
    // replay's retention alone states.
    pub(crate) fn park(&self, parked: bool) {
        #[cfg(any(test, feature = "test-support"))]
        self.told(Told::Parked(parked));
        self.owned.seats.park(parked, || {
            self.each(|pool| pool.set_depth(self.owned.seats.depth()));
            self.each_held(|held| held.settle(&self.owned.seats, parked));
        });
    }

    /// **The read length a loop is about to repeat**, which becomes each
    /// chunk pool's slot, stated by the loop before its first read, and what
    /// a compressed source's budget divides its pools by (`Held`). The last
    /// stated stands.
    ///
    /// **The pools' one non-size rule**: it is what lets a buffer of that
    /// length be kept above `POOL_MAX_BYTES`, so a raised
    /// `ReadOptions::chunk_size_bytes` keeps its pooling instead of paying a
    /// fresh `calloc` per chunk, at a bounded cost and the caller's own number:
    /// `BufferPool::slots` buffers of the size it asked for.
    pub fn set_read_size(&self, len: usize) {
        #[cfg(any(test, feature = "test-support"))]
        self.told(Told::ReadSize(len));
        self.owned.read_size.store(len, Ordering::Relaxed);
        self.each(|pool| pool.hint(len));
        let seats = &*self.owned.seats;
        seats.settle(|| self.each_held(|held| held.read_size(len, seats)));
    }

    /// **What the read loop about to start permits**, each chunk pool's
    /// policy, stated by the loop before its first read, but a fetched file's
    /// and a parcel pool's, which never wait (`Held`): safe under a grant, a
    /// reader holding the plaintext pool's buffer while it asks the stored
    /// bytes' pool, never one's while it asks the same
    /// (`docs/design/decisions.md`, "D5"). The last stated stands. A loop
    /// that permits a wait gets one: its reads block for a free buffer rather
    /// than allocating past the stated budget. One that does not allocates,
    /// the buffers it holds being perhaps the only ones that could free a
    /// slot.
    pub fn set_policy(&self, policy: WaitPolicy) {
        #[cfg(any(test, feature = "test-support"))]
        self.told(Told::Policy(policy));
        self.owned.policy.store(policy as usize, Ordering::Relaxed);
        self.each(|pool| pool.set_policy(policy));
        self.each_held(|held| held.policy(policy));
    }

    /// **`tap` hears everything this owner is told from now on**, as it is
    /// told: what a test recording a run's registrations, its parks, its read
    /// size or its wait reads, none of them reaching a source
    /// (`docs/design/decisions.md`, "D327"). *Rejected:* recording at the
    /// reads what the owner holds, which misses a run registering and reading
    /// nothing, and loses the order of what was told.
    #[cfg(any(test, feature = "test-support"))]
    pub fn tap(&self, tap: impl Fn(Told) + Send + Sync + 'static) {
        self.owned.taps.lock().unwrap_or_else(|e| e.into_inner()).push(Arc::new(tap));
    }

    /// Each tap told `told`.
    #[cfg(any(test, feature = "test-support"))]
    fn told(&self, told: Told) {
        let taps = self.owned.taps.lock().unwrap_or_else(|e| e.into_inner()).clone();
        taps.iter().for_each(|tap| tap(told));
    }

    /// `settle` each pool made so far.
    fn each(&self, settle: impl Fn(&BufferPool)) {
        [&self.owned.stored, &self.owned.plaintext]
            .into_iter()
            .filter_map(OnceLock::get)
            .for_each(|pool| settle(pool));
    }

    /// `settle` what each compressed source still alive holds, forgetting
    /// those gone.
    fn each_held(&self, mut settle: impl FnMut(&dyn Held)) {
        let live: Vec<Arc<dyn Held>> = {
            let mut held = self.owned.held.lock().unwrap_or_else(|e| e.into_inner());
            held.retain(|weak| weak.strong_count() > 0);
            held.iter().filter_map(Weak::upgrade).collect()
        };
        live.iter().for_each(|held| settle(&**held));
    }

    fn policy(&self) -> WaitPolicy {
        match self.owned.policy.load(Ordering::Relaxed) {
            n if n == WaitPolicy::MayWait as usize => WaitPolicy::MayWait,
            _ => WaitPolicy::NeverWait,
        }
    }

    /// Each pool sized for the runs reading now.
    fn settle_limits(&self) {
        self.each(|pool| pool.set_limits(self.owned.seats.bytes(), self.owned.seats.depth()));
    }

    /// The readers still reading.
    #[cfg(test)]
    pub(crate) fn seated(&self) -> usize {
        self.owned.seats.reading()
    }

    /// The readers parked now.
    #[cfg(test)]
    pub(crate) fn parked(&self) -> usize {
        self.owned.seats.parked()
    }

    /// How many compressed sources' holdings it holds, alive.
    #[cfg(test)]
    pub(super) fn held(&self) -> usize {
        let mut count = 0;
        self.each_held(|_| count += 1);
        count
    }
}

impl std::fmt::Debug for Holdings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (stored, plaintext) =
            (self.owned.stored.get().is_some(), self.owned.plaintext.get().is_some());
        f.debug_struct("Holdings").field("stored", &stored).field("plaintext", &plaintext).finish()
    }
}

#[cfg(test)]
mod tests;
