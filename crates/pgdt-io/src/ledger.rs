//! **The ledger**: what one run's held lines may hold past their chunk term,
//! carved from its allowance by [`Arrangement::resolve`](crate::Arrangement::resolve),
//! and the order a draw it cannot meet waits in
//! (`docs/design/decisions.md`, "D157").
//!
//! A reader whose held line grows past its chunk term draws the line's whole
//! charge here, line by line, through its [`Holder`]. **A draw that cannot be
//! met waits, and the waiting line earliest in the file is admitted first**,
//! by its [`Position`]: no draw growing a line is met while an earlier line
//! waits, so the leftmost line always progresses and no pass deadlocks. **When the earliest waiting line cannot
//! be admitted, the holders of later lines are asked to give theirs up**, the
//! latest in the file first, until it can be; a holder asked gives its draw up
//! only when it next draws, never under it, so a reader suspended mid-line
//! keeps what it holds, and one told [`Admission::GiveUp`] re-reads its line
//! from the line's start, drawing anew.
//!
//! **A pass's statistics draw on the same room, ahead of every line**
//! ([`Ledger::draw_statistics`]): their draw never waits and is never declined
//! for a line, and lines are admitted from what it leaves, so what a block's
//! statistics hold never depends on when a long line was held. A draw passing
//! the room asks the holders of lines to give theirs up, the latest first, as
//! the earliest waiting line does, and the readers after the earliest line to
//! park, as below; the earliest line is never asked.
//!
//! **A line one reader could not hold is refused** ([`Admission::Refused`]):
//! a draw whose charge passes the ledger's [`Floor`] — what the allowance
//! leaves one reader, whatever the worker count — fails at once, wherever
//! the line lies in the file, since one reader could not hold it whatever
//! waited or gave its room up (`docs/design/decisions.md`, "D161"); a holder
//! asked to give its draw up is told [`Admission::GiveUp`] first, and refused
//! as it draws anew.
//!
//! **Lines and statistics past the room park the latest readers**
//! ([`Holder::park`]): the readers later in the file than the earliest line
//! are asked to park, the latest first, until what their parking gives back
//! covers the excess, and resume as it falls. What a parked reader gives
//! back is its term less what it keeps, which it says as it parks, no more
//! than its batch's term coming off, so a
//! reader more is asked where what the parked keep leaves the excess
//! uncovered. Only a line alone is admitted on
//! their parking: where no other line holds and the earliest still does not
//! fit, it is admitted once they have, or once none is left reading to ask
//! (`docs/design/decisions.md`, "D163").
//!
//! **A reader may hold a decode beside its line** ([`Holder::hold_beside`]), one no
//! reader's term was carved for: drawn as part of its line's draw, so given up,
//! waited for and admitted with it, and never behind it — a draw of its own would
//! wait on an earlier line that waits on the line it is drawn beside. The floor is
//! the line's alone: one reader's term, which it is carved past, holds that
//! reader's decode (`docs/design/decisions.md`, "D348").
//!
//! **A ledger without limit** ([`Ledger::unlimited`]) meets every draw at once:
//! where no allowance was found nothing is carved to wait on, and nothing is
//! refused.
//!
//! **One ledger lends to every reader at once.** One reader at a time
//! holding more than its chunk is a ledger of one, wasting the concurrency
//! of lines that cluster in a chunk; refusing a new long line admission while
//! an earlier one waits still wedges on two lines that each began short and
//! grew; and a ledger reserved for one line at the bound in every carve costs
//! readers on every dump holding no long line, where a mapped read's longest
//! line costs nothing. A pass is handed it with its arrangement, never in its
//! options, which are reused across runs where a ledger is one run's state.

use std::collections::BTreeMap;
use std::future::poll_fn;
use std::num::NonZeroU64;
use std::ops::Bound;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

use pgdt_core::{Error, Holding, Position, Result};

mod floor;
mod park;

pub(crate) use self::floor::Refusing;
pub use self::floor::{Floor, RunFloor};
use self::park::Readers;
pub(crate) use self::park::Terms;
use crate::source::{OwnedSource, ParkedReader};

/// One run's ledger: a capacity in bytes, or none, and what its holders hold
/// against it now. A clone is the same ledger, shared by every reader of the
/// run, never a second one carved alike.
#[derive(Debug, Clone)]
pub struct Ledger {
    shared: Option<Arc<Shared>>,
}

/// A limited ledger's state, behind one lock: a draw's admission reads every
/// line at once.
#[derive(Debug)]
struct Shared {
    limits: Limits,
    state: Mutex<State>,
}

/// What a limited ledger was carved with, fixed for its run.
#[derive(Debug)]
struct Limits {
    capacity: u64,
    floor: Floor,
    /// What parking its readers gives back.
    terms: Terms,
    /// What its refusals say of the allowance.
    refusing: Refusing,
}

#[derive(Debug, Default)]
struct State {
    /// What every line holds, summed.
    drawn: u64,
    /// What the statistics' draw holds, beside the lines.
    statistics: u64,
    /// The next [`Holder`]'s identity.
    next_holder: u64,
    /// Each line holding or waiting, in file order.
    lines: BTreeMap<Key, Line>,
    /// Each live holder's reader, by its identity.
    readers: Readers,
}

/// A line's start, and the holder drawing for it, which breaks a tie no two
/// readers of one pass meet.
type Key = (Position, u64);

/// What one holder's line holds and waits for.
#[derive(Debug, Default)]
struct Line {
    held: u64,
    /// The charge it waits to hold in all, while it waits.
    wants: Option<u64>,
    /// What wakes it, while it waits.
    waker: Option<Waker>,
    /// Whether an earlier waiting line, or the statistics' draw, asked it to
    /// give its draw up.
    give_up: bool,
}

/// What a [`Holder::draw`] answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    /// The line holds the charge it drew.
    Held,
    /// The line gave up what it held, an earlier one or the statistics
    /// needing it ([`Ledger::draw_statistics`]): its reader
    /// drops the line and re-reads it from its start, drawing anew.
    GiveUp,
    /// The charge passes the ledger's [`Floor`], so no wait would admit it:
    /// its reader fails with [`Ledger::refusal`], and what the line held is
    /// returned.
    Refused(Floor),
}

impl Ledger {
    /// The ledger where no allowance was found: every draw is met at once.
    pub fn unlimited() -> Self {
        Self { shared: None }
    }

    /// A ledger of `capacity` bytes, refusing a line past `floor`, its
    /// readers' parking giving back `terms`, which only
    /// [`Arrangement::resolve`](crate::Arrangement::resolve) carves, its
    /// refusals saying of the allowance what `refusing` does.
    pub(crate) fn limited(capacity: u64, floor: Floor, terms: Terms, refusing: Refusing) -> Self {
        let state = Mutex::new(State::default());
        let limits = Limits { capacity, floor, terms, refusing };
        Self { shared: Some(Arc::new(Shared { limits, state })) }
    }

    /// **The refusal of a line or run drawing `needs` bytes from `offset`**,
    /// what it holds being `holding`, past `floor` — its own, which a draw
    /// refused hands back ([`Admission::Refused`]): the allowance named by
    /// where it came from, and the least of that kind whose floor holds
    /// `needs` (`docs/design/decisions.md`, "D161", "D211").
    pub fn refusal(&self, floor: Floor, offset: Position, needs: u64, holding: Holding) -> Error {
        let (from, least) = match &self.shared {
            Some(shared) => shared.limits.refusing.said(needs),
            None => Refusing::default().said(needs),
        };
        let Floor { holds, beside, allowance } = floor;
        Error::LineOutgrowsMemory { offset, needs, holds, beside, allowance, holding, from, least }
    }

    /// **What a source sizing a decode as it reads checks it against**: the
    /// floor and how a refusal past it names the allowance, `None` without
    /// limit ([`ByteRangeSource::hint_floor`](crate::ByteRangeSource::hint_floor); `docs/design/decisions.md`,
    /// "D289").
    pub fn run_floor(&self) -> Option<RunFloor> {
        let limits = &self.shared.as_ref()?.limits;
        Some(RunFloor { floor: limits.floor, refusing: limits.refusing.clone() })
    }

    /// [`Self::refusal`] where `needs` passes its floor: what a read over
    /// mapped blocks holds its dearest line against before it reads a byte.
    pub fn check(
        &self,
        offset: Position,
        needs: u64,
        holding: impl FnOnce() -> Holding,
    ) -> Result<()> {
        match self.floor() {
            Some(floor) if needs > floor.holds => {
                Err(self.refusal(floor, offset, needs, holding()))
            }
            _ => Ok(()),
        }
    }

    /// The bytes it may lend, or `None` without limit.
    pub fn capacity(&self) -> Option<u64> {
        self.shared.as_ref().map(|shared| shared.limits.capacity)
    }

    /// The most one line may hold, or `None` without limit: what a read over
    /// mapped blocks holds its longest line against before it reads a byte.
    pub fn floor(&self) -> Option<Floor> {
        self.shared.as_ref().map(|shared| shared.limits.floor)
    }

    /// What `parked` of its readers give back as they park, keeping
    /// nothing, nothing without limit: what a test of the carve reads its
    /// credit off.
    #[cfg(test)]
    pub(crate) fn credit(&self, parked: usize) -> u64 {
        self.shared.as_ref().map_or(0, |shared| shared.limits.terms.of_parked(parked))
    }

    /// **What its parked readers give back now**: their terms less what
    /// each keeps ([`Holder::park`]), nothing without limit.
    pub fn returned(&self) -> u64 {
        self.shared
            .as_ref()
            .map_or(0, |shared| shared.lock().readers.returned(&shared.limits.terms))
    }

    /// What its lines and its statistics hold now: zero without limit, which
    /// keeps no account.
    pub fn drawn(&self) -> u64 {
        self.shared.as_ref().map_or(0, |shared| {
            let state = shared.lock();
            state.drawn + state.statistics
        })
    }

    /// What the statistics' draw holds now: zero without limit.
    pub fn statistics(&self) -> u64 {
        self.shared.as_ref().map_or(0, |shared| shared.lock().statistics)
    }

    /// **Hold `total` bytes in all for the run's statistics**, in place of
    /// what their draw held — admitted at once, ahead of every line, and
    /// never waiting or declined for one: what statistics may hold is bounded
    /// by their own allowance, which a block that does not fit declines
    /// against ([`Arrangement::statistics_allowance`](crate::Arrangement::statistics_allowance)).
    ///
    /// **A draw passing the capacity asks the holders of lines to give theirs
    /// up**, the latest in the file first, until what passes it is asked for,
    /// each when it next draws; **the earliest line is never asked**, being
    /// admitted past the capacity where no other line holds, so asking it
    /// would buy a re-read and no room (`docs/design/decisions.md`, "D157").
    /// The readers after the earliest line are asked to park meanwhile, as
    /// the lines give theirs up only when they next draw
    /// (`docs/design/decisions.md`, "D163"). A draw falling wakes every
    /// waiting line, which may now be admitted.
    pub fn draw_statistics(&self, total: u64) {
        let Some(shared) = &self.shared else { return };
        let mut woken = Vec::new();
        {
            let mut state = shared.lock();
            let fell = total < state.statistics;
            state.statistics = total;
            let short = state.drawn.saturating_add(total).saturating_sub(shared.limits.capacity);
            if let Some(earliest) = state.lines.keys().next().cloned() {
                state.ask_later(&earliest, short, &mut woken);
            }
            if fell {
                state.wake_waiters(&mut woken);
            }
            state.rebalance(&shared.limits, &mut woken);
        }
        woken.into_iter().for_each(Waker::wake);
    }

    /// A holder for one reader, drawing for one line at a time.
    pub fn holder(&self) -> Holder {
        let id = self.shared.as_ref().map_or(0, |shared| {
            let mut state = shared.lock();
            state.next_holder += 1;
            let id = state.next_holder;
            state.readers.join(id);
            id
        });
        Holder { ledger: self.clone(), id, line: None, held: 0, beside: 0 }
    }

    /// How many of its readers are parked now: none without limit.
    pub fn parked(&self) -> usize {
        self.shared.as_ref().map_or(0, |shared| shared.lock().readers.parked())
    }

    /// **Where each line waiting now starts**, in file order, none without
    /// limit: what a test pins a draw's wait by, its line waiting under its
    /// key from the job that found it pending to the runtime that answers
    /// it. A test's seam, never an embedder's.
    #[cfg(any(test, feature = "test-support"))]
    pub fn waiting(&self) -> Vec<Position> {
        self.shared.as_ref().map_or_else(Vec::new, |shared| {
            let state = shared.lock();
            state
                .lines
                .iter()
                .filter(|(_, line)| line.wants.is_some())
                .map(|((at, _), _)| at.clone())
                .collect()
        })
    }
}

/// **`reading`, a reader's future, ends its job on a draw that waits, its
/// line waiting at `line`** under its key while nothing runs on its thread
/// ([`crate::internal::settled_poll`]), and reads on once `earlier`, the
/// line it waits behind, is done (`docs/design/decisions.md`, "D281"): its
/// output, and the jobs it sent to kept threads. A test's seam, never an
/// embedder's.
#[cfg(feature = "test-support")]
pub async fn waits_behind<F: Future>(
    reading: F,
    ledger: &Ledger,
    earlier: Holder,
    line: Position,
    arm: &str,
) -> (F::Output, usize) {
    use crate::kept::{counting_jobs, settled_poll};

    let mut counted = Box::pin(counting_jobs(reading));
    assert!(settled_poll(counted.as_mut()).is_pending(), "{arm}: it waits on its draw");
    assert_eq!(ledger.waiting(), [line], "{arm}: its line waits under its key");
    drop(earlier);
    counted.await
}

/// **One reader's draws**, for one line at a time: a draw for another line
/// returns the last one's first, and dropping the holder returns what it
/// holds. A reader that stands where it reads ([`Holder::stand`]) may be
/// asked to park ([`Holder::park`]).
#[derive(Debug)]
pub struct Holder {
    ledger: Ledger,
    id: u64,
    /// The start of the line it draws for.
    line: Option<Position>,
    held: u64,
    /// What each of its draws is for besides its line
    /// ([`Holder::hold_beside`]).
    beside: u64,
}

impl Holder {
    /// Its ledger's [`Ledger::refusal`] of a draw refused past `floor`.
    pub fn refusal(&self, floor: Floor, offset: Position, needs: u64, holding: Holding) -> Error {
        self.ledger.refusal(floor, offset, needs, holding)
    }

    /// **Hold `charge` bytes in all for the line starting at `start`**,
    /// waiting until it is admitted ([`Ledger`]'s order) — the line's whole
    /// charge, never its growth, so a draw no larger than what it holds is
    /// met at once, unless its holder has been asked to give it up.
    ///
    /// **The earliest line is admitted past the capacity where no other line
    /// holds**, whatever the statistics' draw holds, and never waits on
    /// statistics, which give nothing up (`docs/design/decisions.md`,
    /// "D157") — once the readers later in the file it asks to park have,
    /// or have left (`docs/design/decisions.md`, "D163"). **A charge past
    /// the ledger's [`Floor`] is refused** at once, wherever its line lies,
    /// what it held returned, unless its holder was asked to give its draw
    /// up, which it is told first (`docs/design/decisions.md`, "D161").
    ///
    /// **A charge is never zero**, so no draw admitted leaves a line holding
    /// nothing, which [`Ledger::draw_statistics`] would read as the earliest
    /// and ask the real one to give its draw up: a reader holding nothing
    /// past its chunk releases its draw ([`Holder::release`]). Rejected: such
    /// lines kept, and skipped wherever the earliest line is read.
    ///
    /// Dropped while it waits, the line keeps what it held and waits for
    /// nothing.
    pub async fn draw(&mut self, start: Position, charge: NonZeroU64) -> Admission {
        let mut draw = self.begin(start, charge);
        let admission = (&mut draw).await;
        self.settle(&draw, admission);
        admission
    }

    /// **[`draw`](Self::draw)'s wait, owning what it waits under**, so a
    /// draw found pending where its reader's job polled it reaches the
    /// runtime still registered, its line waiting under its key throughout
    /// (`docs/design/decisions.md`, "D281"): its answer is handed to
    /// [`settle`](Self::settle) before the holder draws again.
    pub fn begin(&mut self, start: Position, charge: NonZeroU64) -> Draw {
        self.begin_for(start, charge.get(), charge.saturating_add(self.beside))
    }

    /// [`begin`](Self::begin) for what it holds beside a line
    /// ([`hold_beside`](Self::hold_beside)), its line at `start` holding nothing
    /// past its chunk: `None` where it holds nothing beside one either.
    pub fn begin_beside(&mut self, start: Position) -> Option<Draw> {
        let beside = NonZeroU64::new(self.beside)?;
        Some(self.begin_for(start, 0, beside))
    }

    /// **From its next draw on, hold `bytes` beside its line**, whichever line that
    /// is, until it is dropped: what a decode of its reader's own holds, which no
    /// reader's term does, drawn before the decode is begun. A reader holding it
    /// draws for each chunk, one of no line past it too
    /// ([`begin_beside`](Self::begin_beside)), so a line earlier in the file has it
    /// given up as a line is.
    pub fn hold_beside(&mut self, bytes: u64) {
        self.beside = bytes;
    }

    /// What each of its draws is for besides its line.
    pub fn beside(&self) -> u64 {
        self.beside
    }

    /// A draw of `charge` for the line at `start`, `line` of it what the floor
    /// holds.
    fn begin_for(&mut self, start: Position, line: u64, charge: NonZeroU64) -> Draw {
        if self.line.as_ref() != Some(&start) {
            self.release();
            self.line = Some(start.clone());
        }
        Draw {
            #[cfg(feature = "introspect")]
            start: start.clone(),
            wait: self.ledger.shared.clone().map(|shared| Wait {
                shared,
                key: (start, self.id),
                line,
                settled: false,
            }),
            charge,
        }
    }

    /// **Take `draw`'s answer, `admission`**, the draw [`begin`](Self::begin)
    /// made: what its line holds from now on.
    pub fn settle(&mut self, draw: &Draw, admission: Admission) {
        let charge = draw.charge;
        #[cfg(feature = "introspect")]
        let (start, before) = (draw.start.clone(), self.held);
        match admission {
            Admission::Held => self.held = self.held.max(charge.get()),
            Admission::GiveUp => (self.line, self.held) = (None, 0),
            Admission::Refused(_) => self.release(),
        }
        // The moments an instrumented binary reads its heap at
        // (`pgdt_core::instrument::LineMoment`).
        #[cfg(feature = "introspect")]
        match admission {
            Admission::Held if before == 0 => {
                self.told(pgdt_core::instrument::LineMoment::Admitted, start, charge.get());
            }
            Admission::GiveUp if before > 0 => {
                self.told(pgdt_core::instrument::LineMoment::Returned, start, before);
            }
            _ => {}
        }
    }

    /// Tell an instrumented binary `moment` of the line at `start`, holding
    /// `charge`, with what the ledger holds now.
    #[cfg(feature = "introspect")]
    fn told(&self, moment: pgdt_core::instrument::LineMoment, start: Position, charge: u64) {
        let drawn = self.ledger.capacity().map(|_| self.ledger.drawn());
        pgdt_core::internal::line_moment(pgdt_core::instrument::LineEvent {
            moment,
            start,
            charge,
            drawn,
        });
    }

    /// Return what the line holds: its row was emitted, or its reader drops
    /// it.
    pub fn release(&mut self) {
        #[cfg(feature = "introspect")]
        let returned = self.line.clone().filter(|_| self.held > 0).map(|start| (start, self.held));
        if let (Some(start), Some(shared)) = (self.line.take(), &self.ledger.shared) {
            let mut woken = Vec::new();
            {
                let mut state = shared.lock();
                if let Some(line) = state.lines.remove(&(start, self.id)) {
                    state.drawn -= line.held;
                }
                state.wake_waiters(&mut woken);
                state.rebalance(&shared.limits, &mut woken);
            }
            woken.into_iter().for_each(Waker::wake);
        }
        self.held = 0;
        #[cfg(feature = "introspect")]
        if let Some((start, held)) = returned {
            self.told(pgdt_core::instrument::LineMoment::Returned, start, held);
        }
    }

    /// What its line holds, and what is beside it.
    pub fn held(&self) -> u64 {
        self.held
    }

    /// The start of the line it draws for and what that holds, where it
    /// holds anything: what a reader returning its draw early draws again.
    pub fn drawn(&self) -> Option<(Position, NonZeroU64)> {
        Some((self.line.clone()?, NonZeroU64::new(self.held)?))
    }

    /// **Say that its reader reads from `at`**, before it reads there, and
    /// whether it is asked to park ([`Holder::park`]): a reader that never
    /// stands is never asked. Never asked without limit.
    pub fn stand(&mut self, at: Position) -> bool {
        let Some(shared) = &self.ledger.shared else { return false };
        let mut woken = Vec::new();
        let asked = {
            let mut state = shared.lock();
            state.readers.stand(self.id, at);
            state.rebalance(&shared.limits, &mut woken);
            state.readers.asked(self.id)
        };
        woken.into_iter().for_each(Waker::wake);
        asked
    }

    /// **Say that its reader reads nothing until it next stands**, as it is
    /// suspended at a yield: no park is asked of it meanwhile, and a line it
    /// was asked for waits on it no longer, so a caller holding its stream
    /// back stalls no line (`docs/design/decisions.md`, "D163"). Nothing
    /// without limit.
    pub fn stand_aside(&mut self) {
        let Some(shared) = &self.ledger.shared else { return };
        let mut woken = Vec::new();
        {
            let mut state = shared.lock();
            state.readers.stand_aside(self.id);
            state.rebalance(&shared.limits, &mut woken);
        }
        woken.into_iter().for_each(Waker::wake);
    }

    /// **Park its reader until the ledger no longer asks it to**, holding
    /// no read of `source` meanwhile and keeping `kept` bytes of what its
    /// term was carved for — a sub-stream's batch, its views re-owned —
    /// which come off what its park gives back up to its batch's term
    /// (`Terms`' `batch`): the park is announced to `source` and the owner of
    /// what its dump's readers hold ([`ParkedReader`]), so
    /// their pools give back the reader's share, and a line waiting on the park is woken, a reader more asked
    /// where what it keeps leaves the excess uncovered. Returns at once where
    /// it is not asked — on a limited ledger the park announced and withdrawn,
    /// on an unlimited one announcing nothing; dropped, the reader resumes
    /// (`docs/design/decisions.md`, "D163").
    pub async fn park(&mut self, source: &OwnedSource, kept: u64) {
        let Some(shared) = self.ledger.shared.clone() else { return };
        let _parked = ParkedReader::giving(source, shared.limits.terms.passes);
        let mut parking = Parking { shared: &shared, id: self.id, kept };
        poll_fn(|cx| parking.poll(cx)).await;
    }

    /// Leave the ledger's readers, as its holder drops: a line waiting on
    /// its park waits for it no longer.
    fn leave(&mut self) {
        let Some(shared) = &self.ledger.shared else { return };
        let mut woken = Vec::new();
        {
            let mut state = shared.lock();
            state.readers.leave(self.id);
            state.wake_waiters(&mut woken);
            state.rebalance(&shared.limits, &mut woken);
        }
        woken.into_iter().for_each(Waker::wake);
    }
}

/// One reader's park on a limited ledger: dropped, the reader is parked no
/// longer.
struct Parking<'a> {
    shared: &'a Shared,
    id: u64,
    /// What the reader keeps while it is parked.
    kept: u64,
}

impl Parking<'_> {
    fn poll(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        let mut woken = Vec::new();
        let poll = {
            let mut state = self.shared.lock();
            match state.readers.park(self.id, cx.waker(), self.kept) {
                // What it gave back may admit the line that asked it, and
                // what it kept may ask a reader more.
                Some(true) => {
                    state.wake_waiters(&mut woken);
                    state.rebalance(&self.shared.limits, &mut woken);
                    Poll::Pending
                }
                Some(false) => Poll::Pending,
                None => Poll::Ready(()),
            }
        };
        woken.into_iter().for_each(Waker::wake);
        poll
    }
}

impl Drop for Parking<'_> {
    fn drop(&mut self) {
        self.shared.lock().readers.resume(self.id);
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        self.release();
        self.leave();
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic under the lock leaves counts no later draw can trust, as it
        // leaves the reader that held it.
        self.state.lock().expect("a ledger's lock is never poisoned")
    }
}

/// **One draw of a [`Holder`]'s** ([`Holder::begin`]), answering its
/// [`Admission`] once polled to it: on a limited ledger its line waits under
/// its key from its first poll until it is answered or dropped, wherever it
/// is polled from. Dropped unanswered, its line keeps what it held and waits
/// for nothing.
#[derive(Debug)]
pub struct Draw {
    /// Its wait, `None` on a ledger without limit, which meets it at once.
    wait: Option<Wait>,
    /// The start of its line, which an instrumented binary hears it at.
    #[cfg(feature = "introspect")]
    start: Position,
    charge: NonZeroU64,
}

impl std::future::Future for Draw {
    type Output = Admission;

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Admission> {
        let Self { wait, charge, .. } = self.get_mut();
        match wait {
            None => Poll::Ready(Admission::Held),
            Some(wait) => wait.poll(*charge, cx),
        }
    }
}

/// One draw's wait on a limited ledger: dropped unsettled, its line stops
/// waiting.
#[derive(Debug)]
struct Wait {
    shared: Arc<Shared>,
    key: Key,
    /// What of its charge is the line's own, which the floor bounds.
    line: u64,
    settled: bool,
}

impl Wait {
    fn poll(&mut self, charge: NonZeroU64, cx: &mut Context<'_>) -> Poll<Admission> {
        let mut woken = Vec::new();
        let poll = self.shared.lock().poll_draw(
            &self.shared.limits,
            &self.key,
            (self.line, charge),
            cx.waker(),
            &mut woken,
        );
        woken.into_iter().for_each(Waker::wake);
        self.settled = poll.is_ready();
        poll
    }
}

impl Drop for Wait {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        let mut woken = Vec::new();
        {
            let mut state = self.shared.lock();
            if let Some(line) = state.lines.get_mut(&self.key) {
                line.wants = None;
                line.waker = None;
                if line.held == 0 {
                    state.lines.remove(&self.key);
                }
            }
            // A later line may have waited behind this one.
            state.wake_waiters(&mut woken);
            state.rebalance(&self.shared.limits, &mut woken);
        }
        woken.into_iter().for_each(Waker::wake);
    }
}

impl State {
    /// Admit `key`'s line to `charge` in all, `own` of it the line's, give its draw up where it was
    /// asked to, or leave it waiting — asking later lines to give theirs up
    /// where it is the earliest waiting, and the latest readers to park where
    /// it is alone past the capacity — gathering into `woken` the waiters
    /// whose answer may have moved.
    fn poll_draw(
        &mut self,
        limits: &Limits,
        key: &Key,
        (own, charge): (u64, NonZeroU64),
        waker: &Waker,
        woken: &mut Vec<Waker>,
    ) -> Poll<Admission> {
        let charge = charge.get();
        let earliest = self.earlier(key).all(|line| line.wants.is_none());
        let line = self.lines.entry(key.clone()).or_default();
        if line.give_up {
            let held = line.held;
            self.lines.remove(key);
            self.drawn -= held;
            self.wake_waiters(woken);
            self.rebalance(limits, woken);
            return Poll::Ready(Admission::GiveUp);
        }
        if charge <= line.held {
            (line.wants, line.waker) = (None, None);
            return Poll::Ready(Admission::Held);
        }
        if own > limits.floor.holds {
            // Never admitted, however long it waited: what it holds is its
            // holder's to return, and a later line may have waited on it.
            (line.wants, line.waker) = (None, None);
            self.wake_waiters(woken);
            return Poll::Ready(Admission::Refused(limits.floor));
        }
        let held = line.held;
        let others = self.drawn - held;
        let beside = others.saturating_add(self.statistics);
        let fits = beside.saturating_add(charge) <= limits.capacity;
        // Alone past the capacity, it is admitted once the readers asked to
        // park have (`docs/design/decisions.md`, "D163").
        line.wants = Some(charge);
        let admitted = match earliest {
            true if fits => Some(line),
            true if others == 0 && self.parked_enough(limits, woken) => self.lines.get_mut(key),
            _ => None,
        };
        if let Some(line) = admitted {
            (line.held, line.wants, line.waker) = (charge, None, None);
            self.drawn += charge - held;
            // What is left may hold the next waiting line.
            self.wake_waiters(woken);
            self.rebalance(limits, woken);
            return Poll::Ready(Admission::Held);
        }
        let line = self.lines.get_mut(key).expect("the line was entered above");
        if !line.waker.as_ref().is_some_and(|known| known.will_wake(waker)) {
            line.waker = Some(waker.clone());
        }
        if earliest && others > 0 {
            self.ask_later(
                key,
                beside.saturating_add(charge).saturating_sub(limits.capacity),
                woken,
            );
        }
        // A reader whose line waits reads nothing, and is asked nothing.
        self.rebalance(limits, woken);
        Poll::Pending
    }

    /// The lines before `key`.
    fn earlier(&self, key: &Key) -> impl Iterator<Item = &Line> {
        let before = (Bound::Unbounded, Bound::Excluded(key));
        self.lines.range::<Key, _>(before).map(|(_, line)| line)
    }

    /// Ask the lines after `key` to give up what they hold, the latest
    /// first, until `short` bytes are asked for or none is left; one asked
    /// already counts.
    fn ask_later(&mut self, key: &Key, mut short: u64, woken: &mut Vec<Waker>) {
        let later = self.lines.range_mut::<Key, _>((Bound::Excluded(key), Bound::Unbounded));
        for (_, line) in later.rev() {
            if short == 0 {
                break;
            }
            if line.held == 0 {
                continue;
            }
            if !line.give_up {
                line.give_up = true;
                woken.extend(line.waker.take());
            }
            short = short.saturating_sub(line.held);
        }
    }

    /// Gather every waiting line's waker: what it waited on may have moved
    /// (`docs/design/decisions.md`, "D157").
    fn wake_waiters(&mut self, woken: &mut Vec<Waker>) {
        woken.extend(self.lines.values_mut().filter_map(|line| line.waker.take()));
    }

    /// **Ask the readers after the earliest busy line to park as the lines
    /// and statistics pass the capacity**, the latest in the file first, as
    /// many as the excess and what the parked keep need, and let every other
    /// reader resume — gathering into `woken` the parked readers let go and,
    /// where any reader's ask moved, every waiting line — and answer what
    /// they hold past the capacity, the earliest line's waiting charge
    /// included where it is alone (`docs/design/decisions.md`, "D163").
    fn rebalance(&mut self, limits: &Limits, woken: &mut Vec<Waker>) -> u64 {
        let busy = |line: &Line| line.held > 0 || line.wants.is_some();
        let first = self.lines.iter().find(|(_, line)| busy(line));
        let (short, asked) = match first {
            None => (0, Vec::new()),
            Some(((start, _), line)) => {
                let alone = self.drawn == line.held;
                let waiting = match (alone, line.wants) {
                    (true, Some(wants)) => wants.saturating_sub(line.held),
                    _ => 0,
                };
                let holds = self.drawn.saturating_add(self.statistics).saturating_add(waiting);
                let short = holds.saturating_sub(limits.capacity);
                // What the parked keep is short of their schedule, which a
                // reader more parked covers, `Terms` the bound; nothing past
                // the capacity asks none, and compares no reader's position:
                // every stand, and every draw past what its line holds, comes here.
                let asked = match short {
                    0 => Vec::new(),
                    short => {
                        let parks = self.readers.parks_for(&limits.terms, short);
                        // The line's own reader, and every reader whose line
                        // holds or waits.
                        let lines = self.lines.iter().filter(|(_, line)| busy(line));
                        let skip: Vec<u64> = lines.map(|((_, id), _)| *id).collect();
                        self.readers.latest(start, &skip, parks)
                    }
                };
                (short, asked)
            }
        };
        if self.readers.ask(&asked, woken) {
            self.wake_waiters(woken);
        }
        short
    }

    /// Whether the line alone past the capacity may be admitted: what the
    /// parked readers give back, less what they keep, covers it, or every
    /// reader asked has parked, none being left to ask.
    fn parked_enough(&mut self, limits: &Limits, woken: &mut Vec<Waker>) -> bool {
        let short = self.rebalance(limits, woken);
        self.readers.returned(&limits.terms) >= short || self.readers.settled()
    }
}

/// **A reader out past the count its ledger's arrangement was carved for**
/// ([`Ledger::past_the_count`]), until this is dropped.
#[derive(Debug)]
pub struct PastCount(Option<Arc<Shared>>);

impl Ledger {
    /// **Say that one reader more is out than the count this ledger's
    /// arrangement was carved for**, until what is answered is dropped: a
    /// block's or a run's piece holding no reader's term, only its last line left
    /// to read, having freed its reader for another, or one read again waiting
    /// for that (`docs/design/decisions.md`, "D199", "D340").
    ///
    /// The terms parking gives back are the count's, so the first reader to
    /// park gives back nothing, and a line alone past the room asks one more
    /// than they schedule: unsaid, a line the oldest reader holds would be
    /// admitted with a reader after it left reading. Nothing without limit.
    pub fn past_the_count(&self) -> PastCount {
        let past = PastCount(self.shared.clone());
        past.count(|past| past + 1);
        past
    }

    /// How many readers are out past the count now
    /// ([`Self::past_the_count`]): what a test pins who says so by.
    #[cfg(any(test, feature = "test-support"))]
    pub fn past(&self) -> usize {
        self.shared.as_ref().map_or(0, |shared| shared.lock().readers.past)
    }
}

impl PastCount {
    fn count(&self, count: impl FnOnce(usize) -> usize) {
        let Some(shared) = &self.0 else { return };
        let mut woken = Vec::new();
        {
            let mut state = shared.lock();
            state.readers.past = count(state.readers.past);
            // What a park gives back moved, so a line waiting on one may be
            // admitted.
            state.wake_waiters(&mut woken);
            state.rebalance(&shared.limits, &mut woken);
        }
        woken.into_iter().for_each(Waker::wake);
    }
}

impl Drop for PastCount {
    fn drop(&mut self) {
        self.count(|past| past - 1);
    }
}

#[cfg(test)]
mod tests;
