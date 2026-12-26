//! The account of every statistic a pass holds alive, by term
//! (`docs/design/decisions.md`, "D81"), and the bound a decline reads.

use std::sync::{Arc, Mutex};

use pgdt_core::internal as instrument;
use pgdt_io::Ledger;

/// The growth an observer holds uncharged before it updates the pass's
/// [`StatisticsAccount`], which it does, once past it, before it observes
/// another row — so one wide row can carry it further. A
/// judgement setting how often a wide observer updates, and so how far the
/// instrument lets the account fall short.
pub(crate) const STATISTICS_ACCOUNT_CHARGE_STEP: u64 = 64 << 10;

/// Every statistic a mapping pass holds alive, in bytes of heap, by term
/// (`docs/design/decisions.md`, "D81").
///
/// **An account, not a bound**: each term is the sizes the allocator was asked
/// for, summed as the structures change — a finished block once, as it is
/// retained or loaded; an observer still gathering whenever its uncharged
/// growth passes [`STATISTICS_ACCOUNT_CHARGE_STEP`], at every column it closes a group on and
/// through every piece it folds in; and a vector or an interning map ahead of
/// the allocation it grows into. Shared by every observer of one pass, the
/// leader's pieces on the blocking pool included, so it is one lock over its
/// terms: an update, its peak and the instrument's check are read whole, and
/// no reader sees another thread's update half applied.
///
/// **What it does not see** is bounded by an observer rather than by the dump:
/// each open observer's growth until it passes [`STATISTICS_ACCOUNT_CHARGE_STEP`], a row's own
/// decode scratch while a column observes it, a merge's scratch for the pair
/// of groups it is merging, a finished block's rows per group while its size is
/// chosen, what `finish` builds beside what it replaces — the block's column
/// list, and a clipped group's bounds — the observer's own allocation, its
/// record of the fields an ignoring parse went past, and a strict parse's
/// table of checks.
///
/// **It is also the bound a decline reads** (`docs/design/decisions.md`,
/// "D85"): where [`Self::allowance`] is stated and the terms pass it, the
/// observer whose update saw that declines, bar the close `finish` makes, so
/// what the account sums is what the margin is left against.
///
/// **And it is the statistics' draw on the run's ledger**: every update
/// draws the account's total there, in place of the last
/// ([`Ledger::draw_statistics`]), inside the lock that moved it, so the
/// ledger's held lines are admitted from what the statistics leave
/// (`docs/design/decisions.md`, "D157"). Its first update replaces the
/// `held` the arrangement opened the draw at, so a pass is carved around
/// exactly what its account loads first.
#[derive(Debug)]
pub struct StatisticsAccount {
    state: Mutex<AccountState>,
    /// The bytes every statistic alive may hold between them
    /// ([`pgdt_io::Arrangement::statistics_allowance`]); `None` bounds
    /// nothing and declines nothing.
    allowance: Option<u64>,
    /// The run's ledger, which the account's total is drawn from.
    ledger: Ledger,
}

impl Default for StatisticsAccount {
    fn default() -> Self {
        Self::bounded_by(None)
    }
}

#[derive(Debug, Default)]
struct AccountState {
    terms: [u64; TERMS],
    term_peaks: [u64; TERMS],
    peak: u64,
    /// What the terms carry for allocations charged ahead and not yet made
    /// ([`Charge::ahead`]).
    ahead: u64,
    /// What the terms carry for what is being freed ([`Charge::release`]).
    freeing: u64,
    /// Every [`Charge`] alive: the observers whose uncharged growth the
    /// account may be short of.
    observers: u64,
}

/// What an update of the account changes of what its terms carry in flight.
#[derive(Debug, Clone, Copy)]
enum InFlight {
    Unchanged,
    /// [`AccountState::ahead`] moves by this.
    Ahead(i64),
    /// [`AccountState::freeing`] moves by this.
    Freeing(i64),
}

const TERMS: usize = 5;

/// One of [`StatisticsTerms`]' fields, as [`StatisticsAccount`] indexes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Term {
    Retained,
    Loaded,
    Gathering,
    Pieces,
    Interned,
}

impl StatisticsAccount {
    /// An account bounded by `allowance` — `None` bounding nothing, which is
    /// [`Self::default`] and every caller that states no allowance — drawing
    /// on a ledger without limit.
    pub(crate) fn bounded_by(allowance: Option<u64>) -> Self {
        Self::charging(allowance, Ledger::unlimited())
    }

    /// An account bounded by `allowance`, drawing its total from `ledger`:
    /// both an arrangement's ([`pgdt_io::Arrangement::statistics_allowance`],
    /// [`pgdt_io::Arrangement::ledger`]).
    pub(crate) fn charging(allowance: Option<u64>, ledger: Ledger) -> Self {
        Self { state: Mutex::default(), allowance, ledger }
    }

    /// The bytes every statistic alive may hold between them, where one was
    /// stated.
    pub(crate) fn allowance(&self) -> Option<u64> {
        self.allowance
    }

    /// Apply every change in `changes` as one update: the peak and the
    /// instrument's check read the account once all of them are in, so a
    /// charge moving from one term to another never reads as both or neither.
    ///
    /// Answers whether the terms now stand **over** [`Self::allowance`], read
    /// inside the same lock as the update that moved them.
    pub(crate) fn apply(&self, changes: &[(Term, i64)]) -> bool {
        self.update(changes, InFlight::Unchanged, 0)
    }

    /// [`Self::apply`], with `in_flight` moving what the terms carry in flight
    /// and `observers` the count of charges alive, in the same update.
    fn update(&self, changes: &[(Term, i64)], in_flight: InFlight, observers: i64) -> bool {
        let mut state = self.lock();
        for &(term, delta) in changes {
            let term = term as usize;
            state.terms[term] = state.terms[term].wrapping_add(delta as u64);
            state.term_peaks[term] = state.term_peaks[term].max(state.terms[term]);
        }
        match in_flight {
            InFlight::Unchanged => {}
            InFlight::Ahead(by) => state.ahead = state.ahead.wrapping_add(by as u64),
            InFlight::Freeing(by) => state.freeing = state.freeing.wrapping_add(by as u64),
        }
        // An observer closing is still open for its own update: what it has
        // not freed yet is freed after.
        let open = state.observers.max(state.observers.wrapping_add(observers as u64));
        state.observers = state.observers.wrapping_add(observers as u64);
        let total = state.terms.iter().sum::<u64>();
        state.peak = state.peak.max(total);
        let tolerance = open * STATISTICS_ACCOUNT_CHARGE_STEP;
        instrument::statistics_account_updated(total, state.ahead, state.freeing, tolerance);
        self.ledger.draw_statistics(total);
        self.allowance.is_some_and(|allowance| total > allowance)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, AccountState> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// What the account holds now, and the most it has held.
    pub(crate) fn held(&self) -> StatisticsHeld {
        let state = self.lock();
        let read = |values: &[u64; TERMS]| {
            let [retained, loaded, gathering, pieces, interned] = *values;
            StatisticsTerms { retained, loaded, gathering, pieces, interned }
        };
        StatisticsHeld {
            now: read(&state.terms),
            term_peaks: read(&state.term_peaks),
            peak: state.peak,
        }
    }
}

/// An in-flight observer's share of a [`StatisticsAccount`], charged to one
/// term and to [`Term::Interned`], and released when it is dropped.
///
/// **Declared last in whatever holds it**, so the release follows the drop of
/// everything it charged for: an account released ahead of its memory reads
/// short of the heap for as long as the drop takes.
pub(crate) struct Charge {
    account: Arc<StatisticsAccount>,
    term: Term,
    structure: u64,
    interned: u64,
}

impl Charge {
    pub(crate) fn new(account: Arc<StatisticsAccount>, term: Term) -> Self {
        account.update(&[], InFlight::Unchanged, 1);
        Self { account, term, structure: 0, interned: 0 }
    }

    /// The account this charge is part of, for a piece of the same pass.
    pub(crate) fn account(&self) -> &Arc<StatisticsAccount> {
        &self.account
    }

    /// What this charge holds now, as its structure and its interned bytes.
    pub(crate) fn charged(&self) -> (u64, u64) {
        (self.structure, self.interned)
    }

    /// The allowance this charge's account bounds every statistic alive by,
    /// where one was stated — what a declining observer records.
    pub(crate) fn allowance(&self) -> Option<u64> {
        self.account.allowance()
    }

    /// Charge `structure` bytes to this charge's term and `interned` to
    /// [`Term::Interned`], in place of what was charged before, and answer
    /// whether the account now stands over its allowance
    /// ([`StatisticsAccount::apply`]).
    pub(crate) fn set(&mut self, structure: u64, interned: u64) -> bool {
        let changes = [
            (self.term, structure as i64 - self.structure as i64),
            (Term::Interned, interned as i64 - self.interned as i64),
        ];
        (self.structure, self.interned) = (structure, interned);
        self.account.apply(&changes)
    }

    /// **Charge `grows` — structure and interned bytes — ahead of the
    /// allocation `allocate` makes, and release `frees` once it has freed
    /// them**: a vector or a table grown while the smaller one is live, or
    /// realloc'd, is charged before any other update can read the heap
    /// holding it. Until the second update, the instrument's check reads the
    /// allocation as made where it judges the account short and as not yet
    /// made where it judges it over (`pgdt_core::instrument`).
    pub(crate) fn ahead<R>(
        &mut self,
        grows: (u64, u64),
        frees: (u64, u64),
        allocate: impl FnOnce() -> R,
    ) -> R {
        self.ahead_freeing(grows, || (allocate(), frees))
    }

    /// [`Self::ahead`], for work that learns only as it runs what it frees:
    /// `allocate` answers it, and it is released in the same update as the
    /// allocation is judged made, so the account never reads freed bytes as
    /// held.
    pub(crate) fn ahead_freeing<R>(
        &mut self,
        grows: (u64, u64),
        allocate: impl FnOnce() -> (R, (u64, u64)),
    ) -> R {
        let ahead = (grows.0 + grows.1) as i64;
        self.structure += grows.0;
        self.interned += grows.1;
        let changes = [(self.term, grows.0 as i64), (Term::Interned, grows.1 as i64)];
        self.account.update(&changes, InFlight::Ahead(ahead), 0);
        let (made, frees) = allocate();
        self.structure -= frees.0;
        self.interned -= frees.1;
        let changes = [(self.term, -(frees.0 as i64)), (Term::Interned, -(frees.1 as i64))];
        self.account.update(&changes, InFlight::Ahead(-ahead), 0);
        made
    }

    /// Take `other`'s charge onto this one's term in one update, leaving
    /// `other` charging nothing: a piece whose structures its block is about
    /// to hold.
    pub(crate) fn take_over(&mut self, other: &mut Charge) {
        let changes =
            [(other.term, -(other.structure as i64)), (self.term, other.structure as i64)];
        self.structure += other.structure;
        self.interned += other.interned;
        (other.structure, other.interned) = (0, 0);
        self.account.apply(&changes);
    }

    /// Hand `held` — structure and interned bytes of what this charge carries
    /// — back to `other` in one update: what is left of a folded piece, which
    /// its own charge then releases as the piece is freed.
    pub(crate) fn hand_back(&mut self, other: &mut Charge, held: (u64, u64)) {
        let changes = [(self.term, -(held.0 as i64)), (other.term, held.0 as i64)];
        self.structure -= held.0;
        self.interned -= held.1;
        other.structure += held.0;
        other.interned += held.1;
        self.account.apply(&changes);
    }

    /// **Run `free`, which frees everything this charges, and release it
    /// after**: the total carries it until it is freed, so what a decline
    /// reads and the ledger draws never runs ahead of the heap. The freeing is
    /// announced as a growth is ([`Self::ahead`]): another observer's update
    /// meanwhile reads what is being freed as held where the instrument's
    /// check judges the account short and as freed where it judges it over.
    pub(crate) fn release(&mut self, free: impl FnOnce()) {
        let (structure, interned) = (self.structure as i64, self.interned as i64);
        let freeing = structure + interned;
        self.account.update(&[], InFlight::Freeing(freeing), 0);
        free();
        (self.structure, self.interned) = (0, 0);
        let changes = [(self.term, -structure), (Term::Interned, -interned)];
        self.account.update(&changes, InFlight::Freeing(-freeing), 0);
    }

    /// Release this charge and credit `retained` bytes to [`Term::Retained`]
    /// in one update: an observer that has become its block's statistics.
    pub(crate) fn retain(&mut self, retained: u64) {
        let changes = [
            (self.term, -(self.structure as i64)),
            (Term::Interned, -(self.interned as i64)),
            (Term::Retained, retained as i64),
        ];
        (self.structure, self.interned) = (0, 0);
        self.account.apply(&changes);
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        let changes =
            [(self.term, -(self.structure as i64)), (Term::Interned, -(self.interned as i64))];
        self.account.update(&changes, InFlight::Unchanged, -1);
    }
}

/// What a `StatisticsAccount` held, by term, in bytes of heap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatisticsTerms {
    /// Finished blocks this pass gathered, which the map holds until it is
    /// dropped, less any a back-fill has replaced.
    pub retained: u64,
    /// Blocks' statistics decoded from the cache the pass loaded, less any a
    /// back-fill has replaced.
    pub loaded: u64,
    /// Every block observer still gathering: its closed groups and its open
    /// ones, and a piece it is folding in.
    pub gathering: u64,
    /// Every observer a parallel window made for a piece and has not folded
    /// into its block — a piece past the block's terminator until it is
    /// dropped — charged as a block observer is.
    pub pieces: u64,
    /// Every dictionary's interning map while it gathers, block or piece: the
    /// second copy of each distinct text, and the table holding it.
    pub interned: u64,
}

impl StatisticsTerms {
    /// Every term summed.
    pub fn total(&self) -> u64 {
        self.retained + self.loaded + self.gathering + self.pieces + self.interned
    }
}

/// A `StatisticsAccount` read whole: what one mapping pass's statistics
/// held when it returned, and the most they held
/// ([`crate::MapRun::statistics`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatisticsHeld {
    /// Each term when the account was read.
    pub now: StatisticsTerms,
    /// The largest each term reached, each at its own moment.
    pub term_peaks: StatisticsTerms,
    /// The largest the sum of the terms reached, read at an update.
    pub peak: u64,
}

#[cfg(test)]
mod tests;
