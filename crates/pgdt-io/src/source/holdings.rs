//! **What the readers of one opened dump hold, and its one owner**: the chunk
//! pools every plain and archive source of the dump reads into, one a read
//! unit, the one decode budget its compressed sources draw from, and the runs
//! and parks that size them, which a reader registers and parks with through a
//! source paired with it (`docs/design/decisions.md`, "D324", "D327", "D332").

#[cfg(any(test, feature = "test-support"))]
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use crate::parallelism::{Parallelism, WorkerMemory};
use crate::partition::HeldBack;

use super::compressed::parcels::DecodeBudget;
use super::pool::BufferPool;
use super::runs::Seats;
use super::{ReadingRun, WaitPolicy};

mod division;
mod dump;
mod owned;

use self::division::Division;
pub(crate) use self::division::TaskSeat;
#[cfg(any(test, feature = "test-support"))]
pub use self::division::ThreadsTaken;
pub use self::division::{FoldThreads, Scanning};
pub use self::dump::{EntryCharge, EntryStored, FirstRead, OpenedDump};
pub(crate) use self::owned::sealed::{Readers, Sealed};
pub use self::owned::{
    BuiltOver, OwnedSource, Ownerless, ParkedReader, RegisteredRun, UnseatedReaders,
};

/// **The owner of what the readers of one opened dump hold**: made beside the
/// root source by [`open`](crate::open), and every plain and archive source of
/// the dump built over it — the file's, `toc.dat`'s, an entry's file in a
/// directory, an entry's plaintext — so a query over N entries reads into two
/// chunk pools, sized by every run reading any of them, where each had its own
/// (`docs/design/decisions.md`, "D327"). *Rejected:* held by `pgdt-dump`'s
/// `Opened`, the pools and decoders being this crate's ("D68").
///
/// **A pool a read unit**: the stored bytes' —
/// the plain file's reads, a plain `toc.dat`'s, a directory's entry files' and a
/// custom archive's framed reads — and the plaintext of a custom archive's
/// uncompressed entries, which a reader
/// unframing one holds while it asks for the input, so a wait granted to a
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
/// **And one decode budget** (`DecodeBudget`), every compressed source's of the
/// dump, a first pass's among them: its chunk pool, its parcel cache and its
/// standing decoders, sized by its own rule from the readers this owner seats,
/// so N compressed sources open at once hold what one does, and a first pass
/// and the indexed source it hands over to hear one registration ("D332"). Made
/// by the first of them, so an owner nothing compressed is built over holds
/// none.
///
/// **A run registers with it, never with a source** ([`ReadingRun::register`],
/// [`ParkedReader`](crate::ParkedReader)), and a read loop states its read size
/// and its wait to it; no source built over it hears any of that, but for
/// what an archive's compressed entry holds for its own readers, its decode,
/// which the guard registering or parking one of them tells beside it.
///
/// **It holds what the dump is beside them** ([`OpenedDump`]), so a source
/// built over it, or paired with it, knows the dump without a source to ask
/// (`docs/design/decisions.md`, "D330").
#[derive(Clone)]
pub struct Holdings {
    owned: Arc<Owned>,
    dump: OpenedDump,
}

/// What a [`Holdings`] owns.
#[derive(Default)]
struct Owned {
    /// The readers the pools seat ([`Holdings::hear`]), shared with the decode
    /// budget.
    seats: Arc<Seats>,
    /// The stored bytes' chunk pool, once a source reading them is built
    /// over it.
    stored: OnceLock<Arc<BufferPool>>,
    /// The entries' plaintext pool, once an entry built over it reads.
    plaintext: OnceLock<Arc<BufferPool>>,
    /// The compressed sources' decode budget, once one is built over it.
    decoding: OnceLock<Arc<DecodeBudget>>,
    /// How many first passes run over it ([`Holdings::pass_begun`]).
    passes: Arc<AtomicUsize>,
    /// The threads its readers scanning rows and its passes' tasks take
    /// ([`Holdings::scanning`], [`Holdings::task_seat`]).
    division: Arc<Division>,
    /// The read length last stated, `0` for none ([`Holdings::set_read_size`]).
    read_size: AtomicUsize,
    /// The wait last permitted, as [`WaitPolicy`] encodes it
    /// ([`Holdings::set_policy`]).
    policy: AtomicUsize,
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
    /// How many readers have nothing to read yet
    /// ([`UnseatedReaders`](crate::UnseatedReaders)).
    Unseated(usize),
    /// The read length a loop is about to repeat ([`Holdings::set_read_size`]).
    ReadSize(usize),
    /// What the read loop about to start permits ([`Holdings::set_policy`]).
    Policy(WaitPolicy),
    /// A reader begins scanning rows it gathers or checks ([`Holdings::scanning`]).
    Scanning,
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

    /// **The pool a custom archive's uncompressed entry reads its plaintext
    /// into**, made and sized so.
    pub(super) fn plaintext(&self) -> Arc<BufferPool> {
        self.made(&self.owned.plaintext)
    }

    /// **The decode budget every compressed source built over this owner draws
    /// from**, made at the first ask, and sized as the runs heard so far have
    /// it, the read size and the wait announced so far stated to it: a source
    /// built while a run reads, an indexed one a first pass hands over to,
    /// reads as the runs registered have it, nothing replayed
    /// (`docs/design/decisions.md`, "D332").
    pub(in crate::source) fn decoding(&self) -> Arc<DecodeBudget> {
        let made = || Arc::new(DecodeBudget::over(Arc::clone(&self.owned.seats)));
        let budget = Arc::clone(self.owned.decoding.get_or_init(made));
        // Settled once it is published, as a chunk pool is (`made`).
        self.owned.seats.settle(|| {
            if let len @ 1.. = self.owned.read_size.load(Ordering::Relaxed) {
                budget.read_size(len);
            }
            budget.policy(self.policy());
            budget.settle(false);
        });
        budget
    }

    /// The runs reading as one, their readers inside their bytes, or the
    /// serial path stating nothing where none is: what a first pass's tasks
    /// ahead are afforded by.
    pub(in crate::source) fn together(&self) -> Parallelism {
        self.owned.seats.together()
    }

    /// **A first pass begins over this owner**, until what it is answered is
    /// dropped: how many run at once is what divides the tasks ahead the runs
    /// registered afford (`docs/design/decisions.md`, "D333").
    pub(in crate::source) fn pass_begun(&self) -> PassUnderway {
        self.owned.passes.fetch_add(1, Ordering::Relaxed);
        PassUnderway(Arc::clone(&self.owned.passes))
    }

    /// **A reader begins scanning rows it gathers or checks**, until what it is
    /// answered is dropped: a scan dearer than a read, which a first pass decodes
    /// ahead of where the runs registered count a thread for each
    /// (`docs/design/decisions.md`, "D295"). Told to the owner and not to a
    /// source, the reader's source being another built over it, an entry or a
    /// member of the file the pass reads ("D327").
    pub fn scanning(&self) -> Scanning {
        #[cfg(any(test, feature = "test-support"))]
        self.told(Told::Scanning);
        Scanning::begin(&self.owned.division)
    }

    /// The most threads its readers scanning rows and its passes' tasks have
    /// taken at once.
    #[cfg(any(test, feature = "test-support"))]
    pub fn threads_taken(&self) -> ThreadsTaken {
        self.owned.division.most()
    }

    /// How many readers are counted as scanning rows so.
    pub(in crate::source) fn scanned_by(&self) -> usize {
        self.owned.division.seated()
    }

    /// **A thread for a first pass's task, of the `among` that tasks and the
    /// readers scanning at this moment have between them**, or `None` where they
    /// are taken (`docs/design/decisions.md`, "D346").
    pub(in crate::source) fn task_seat(&self, among: usize) -> Option<TaskSeat> {
        self.owned.division.task(among)
    }

    /// How many readers scan the text each of `passes` first passes decodes.
    pub(in crate::source) fn scanned_each(&self, passes: usize) -> usize {
        self.scanned_by().div_ceil(passes).max(1)
    }

    /// How many threads the runs registered count beside their readers scanning
    /// rows, for each of `passes` first passes, `None` where none scans.
    pub(in crate::source) fn spare_threads(&self, passes: usize) -> Option<usize> {
        let scanning = self.scanned_by();
        (scanning > 0).then(|| self.together().jobs().saturating_sub(scanning) / passes)
    }

    /// **Whether a first pass goes ahead of its readers**, `passes` running over
    /// this owner, it among them: rows are scanned, a thread is spare beside those
    /// scanning them, and its share of the budget holds `bill`, what it and its
    /// readers hold then, whatever tasks it runs ([`WorkerMemory::filing`];
    /// `docs/design/decisions.md`, "D295", "D344"). Asked by the pass, and ahead
    /// of one begun over an archive's entry ("D345").
    pub(in crate::source) fn decodes_ahead(&self, bill: WorkerMemory, passes: usize) -> bool {
        self.spare_threads(passes).is_some_and(|spare| spare > 0)
            && self.holds_a_decode(bill, passes)
    }

    /// **What alone keeps a first pass from going ahead of its readers**, where
    /// [`Self::decodes_ahead`] says it does not: no reader scanning rows, or the
    /// budget, which does not hold `bill`; and `None` where no thread is spare for it.
    /// Its advice then says so
    /// ([`Partitioning::held_back`](crate::Partitioning::held_back)).
    pub(in crate::source) fn held_back(
        &self,
        bill: WorkerMemory,
        passes: usize,
    ) -> Option<HeldBack> {
        match self.spare_threads(passes) {
            None => Some(HeldBack::RowsPassed),
            Some(0) => None,
            Some(_) => (!self.holds_a_decode(bill, passes)).then_some(HeldBack::Budget(bill)),
        }
    }

    /// Whether the share of the budget each of `passes` first passes has holds
    /// `bill`, at the readers scanning what it decodes.
    fn holds_a_decode(&self, bill: WorkerMemory, passes: usize) -> bool {
        let budget = self.together().memory_bytes().map(|budget| budget / passes as u64);
        budget.is_some_and(|budget| bill.at(self.scanned_each(passes) + 1) <= budget)
    }

    /// How many first passes run over this owner now.
    pub(in crate::source) fn passes(&self) -> usize {
        self.owned.passes.load(Ordering::Relaxed)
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
            self.budgeted(|budget| budget.settle(!reading));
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
        self.owned.seats.park(parked, || self.reseat(parked));
    }

    /// **How many of their readers have nothing to read yet goes `from` one count
    /// `to` another**, told by the guard counting them
    /// ([`UnseatedReaders`](crate::UnseatedReaders)): each off its seat as a parked
    /// one is, but that it held no parcel to give back, so none its siblings are
    /// still to read is dropped.
    pub(crate) fn unseat(&self, from: usize, to: usize) {
        #[cfg(any(test, feature = "test-support"))]
        self.told(Told::Unseated(to));
        self.owned.seats.unseat(from, to, || self.reseat(false));
    }

    /// Each pool's depth as deep as the readers seated now, the parcels retained
    /// past it dropped where one `gives_back` its own.
    fn reseat(&self, gives_back: bool) {
        self.each(|pool| pool.set_depth(self.owned.seats.depth()));
        self.budgeted(|budget| budget.settle(gives_back));
    }

    /// **The read length a loop is about to repeat**, which becomes each
    /// chunk pool's slot, stated by the loop before its first read, and what
    /// the decode budget divides its pools by. The last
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
        self.owned.seats.settle(|| self.budgeted(|budget| budget.read_size(len)));
    }

    /// **What the read loop about to start permits**, each chunk pool's
    /// policy, stated by the loop before its first read, but the parcel
    /// pool's, which never waits, as no fetched file's read does, none being
    /// permitted to: safe under
    /// a grant, a reader holding the plaintext pool's buffer while it asks the stored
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
        self.budgeted(|budget| budget.policy(policy));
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

    /// `settle` the decode budget, once there is one.
    fn budgeted(&self, settle: impl Fn(&DecodeBudget)) {
        self.owned.decoding.get().into_iter().for_each(|budget| settle(budget));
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
}

/// A first pass running over an owner ([`Holdings::pass_begun`]).
pub(in crate::source) struct PassUnderway(Arc<AtomicUsize>);

impl Drop for PassUnderway {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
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
