//! **The probe** (`docs/design/decisions.md`, "D201"): what the interior
//! split measures of each **lap** of a block — the pieces folded while one
//! width held, as many as the width — and the width it reads the next at.
//!
//! **A `COPY` block's laps and an `INSERT` run's are cut from its fold**
//! ([`Laps`]), which never drains: one begins where the last ended, its
//! siblings still reading. A lap that fails is none, nor are the pieces folded
//! since the last lap of a block the file ends inside.
//!
//! **The probe holds no clock.** The dispatch times each lap ([`Moment`]),
//! and hands the probe the bytes it carried the block or the run forward and
//! how long that took ([`Lap`]); the probe answers the width of the next. A
//! test therefore hands it any duration it likes, and a test of a whole pass
//! states the dispatch's clock (`laps_timed_by`).
//!
//! **A count stated, or recommended as a count, is read at it**, or at the
//! readers the budget affords where fewer, and at one fewer where a first pass's
//! thread is one of them: the probe measures and never steers. **Under a ceiling**
//! (`pgdt_io::Jobs::Ceiling`) how many read is the source's kind to say
//! ([`Under`]). A plain file's is probed: each lap's rate is read, and the width is
//! the one [`Climb`] reads, from one up to the readers the budget affords at
//! the ceiling, the readers above it parked (`docs/design/decisions.md`,
//! "D162", "D201"). A stream still being indexed is read as wide as its pass has
//! parcels ready, the readers no piece is out for parked. Either way each lap is a
//! `debug` event under
//! [`PROBE_TARGET`], the instrument the probe's margin and span were read
//! off at fixed widths, in the shipped build, which `pgdt` raises to `debug`
//! under `PGDT_LOG` (`docs/design/decisions.md`, "D200").

#[cfg(feature = "test-support")]
use std::sync::Arc;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use pgdt_io::{
    Arrangement, OwnedSource, ParkedReader, PartitionRead, Partitioning, UnseatedReaders,
};

/// The target each lap's event is emitted under, so a subscriber raises
/// it alone: what `PGDT_LOG` names to read the probe.
pub(crate) const PROBE_TARGET: &str = "pgdt::probe";

/// **The laps a width's rate is read over**: the probe's span, the
/// widest the probe's table reads (`docs/design/measurements.md`,
/// "What a second scan worker buys, and where the plain path stops";
/// `docs/design/decisions.md`, "D201").
pub(crate) const PROBE_SPAN: usize = 4;

/// **What a wider width's rate must pass the width kept's by to be kept**:
/// the widest later-over-earlier p90 at spans of [`PROBE_SPAN`], over every
/// probed column and width, read off that table in the sitting that set it
/// and judged by each sitting of it since (`docs/design/measurements.md`,
/// "What a second scan worker buys, and where the plain path stops";
/// `docs/design/decisions.md`, "D202").
pub(crate) const PROBE_MARGIN: f64 = 1.33;

/// What a lap's pieces read: a `COPY` block's rows or an `INSERT` run's
/// tuples, the token the event carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// A `COPY` block's rows (`super::scan_region`).
    Rows,
    /// An `INSERT` run's tuples (`super::run::scan_run`).
    Run,
}

impl Shape {
    fn as_str(self) -> &'static str {
        match self {
            Self::Rows => "rows",
            Self::Run => "run",
        }
    }

    /// Where a pass carries this shape's [`Ladder`].
    const fn carry(self) -> usize {
        match self {
            Self::Rows => 0,
            Self::Run => 1,
        }
    }
}

/// **What a climb keeps, and a pass carries for one shape: its ladder**
/// (`docs/design/decisions.md`, "D201") — every width its climbs kept,
/// narrowest first, each standing on the rung under it, the width whose rate
/// it passed by [`PROBE_MARGIN`]: the width before it after a step, two
/// steps under it after a pass-through. Its top is the width kept, and the
/// rung under that the step narrower a block entered at it reads; one, its
/// foot, has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ladder {
    /// The rungs above one, narrowest first: empty where one alone is kept.
    above_one: Vec<usize>,
}

impl Ladder {
    /// One alone: what a shape's first block is entered at.
    pub(crate) const fn new() -> Self {
        Self { above_one: Vec::new() }
    }

    /// The width kept: its top.
    pub(crate) fn width(&self) -> usize {
        self.above_one.last().copied().unwrap_or(1)
    }

    /// The rung the top beat, its step narrower: none where it is one.
    fn under(&self) -> Option<usize> {
        match self.above_one.len() {
            0 => None,
            1 => Some(1),
            rungs => Some(self.above_one[rungs - 2]),
        }
    }

    /// Keep `width`, wider than the top, which it beat.
    fn push(&mut self, width: usize) {
        debug_assert!(width > self.width(), "a rung stands on a narrower one");
        self.above_one.push(width);
    }

    /// Step down to the rung under the top, kept at no loss against it.
    fn pop(&mut self) {
        self.above_one.pop();
    }

    /// Drop every rung wider than `ceiling`, leaving the widest under it on
    /// top: one at least.
    fn under_ceiling(&mut self, ceiling: usize) {
        while self.width() > ceiling {
            self.above_one.pop();
        }
    }
}

/// One lap, as the dispatch measured it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lap {
    /// The pieces folded in it: the width it was read at, but for a block's or
    /// run's last, which holds those folded since the lap before, and its first at
    /// another width, which holds the pieces out as the width moved beside its
    /// own, as its opening one holds those it was entered by ([`Laps`]).
    pub pieces: usize,
    /// How far it carried the block or run forward: from where it began to
    /// where the next one begins, or to the block's or run's end where it
    /// holds it.
    pub bytes: u64,
    /// From where the lap before it ended, or its first piece was cut, to its
    /// last piece folded — a run's refuted piece's second read included, and
    /// the wait for the pieces out past a block's end.
    pub elapsed: Duration,
    /// Whether it held the block's or run's end, past which its last pieces
    /// read bytes no row of it holds, so its rate is not the width's alone.
    pub closes: bool,
}

/// **When a lap began, by the clock that times it**: the wall clock, or the
/// one a test's pass runs under (`laps_timed_by`).
pub(crate) enum Moment {
    Wall(Instant),
    #[cfg(feature = "test-support")]
    Stated {
        clock: StatedClock,
        at: Duration,
    },
}

impl Moment {
    /// Now, its block or run folded as far as `through`.
    pub(crate) fn at(through: u64) -> Self {
        #[cfg(feature = "test-support")]
        if let Ok(clock) = STATED.try_with(Arc::clone) {
            let at = clock(through);
            return Self::Stated { clock, at };
        }
        let _ = through;
        Self::Wall(Instant::now())
    }

    /// How long since, its block or run now folded as far as `through`.
    pub(crate) fn elapsed(&self, through: u64) -> Duration {
        let _ = through;
        match self {
            Self::Wall(at) => at.elapsed(),
            #[cfg(feature = "test-support")]
            Self::Stated { clock, at } => clock(through).saturating_sub(*at),
        }
    }
}

/// A clock a test states: the time since an origin it chose at which
/// everything before a file offset had been folded. Told the offset, it can
/// leave out what the pieces still out have read.
#[cfg(feature = "test-support")]
pub type StatedClock = Arc<dyn Fn(u64) -> Duration + Send + Sync>;

#[cfg(feature = "test-support")]
tokio::task_local! {
    /// The clock [`laps_timed_by`] scopes.
    static STATED: StatedClock;
}

/// **`future`'s output, every lap its split reads in this task timed by
/// `clock`** rather than the wall clock: so a test's pass climbs on the time
/// its source states, whatever a loaded host adds to each read. A test's
/// seam, never an embedder's.
#[cfg(feature = "test-support")]
pub async fn laps_timed_by<F: std::future::Future>(clock: StatedClock, future: F) -> F::Output {
    STATED.scope(clock, future).await
}

/// **What a ceiling leaves to the source a block or run is cut of**, by its
/// advice ([`Under::of`]; `docs/design/decisions.md`, "D2", "D201").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Under {
    /// A plain file's, whose best width is its device's and its rows': the climb's.
    Climb,
    /// A stream's still being indexed: a reader for each parcel its pass has ready,
    /// which the fold cuts a piece of as it comes, so no width is tried.
    Parcels,
    /// An indexed stream's, whose every reader decodes for itself: all of them.
    Count,
}

impl Under {
    /// What `advice` says of its source.
    pub(crate) fn of(advice: &Partitioning) -> Self {
        match (advice.placing(), advice.partition_read()) {
            (Some(_), _) => Self::Parcels,
            (None, PartitionRead::Chunked) => Self::Climb,
            (None, PartitionRead::Whole { .. } | PartitionRead::Holding) => Self::Count,
        }
    }
}

/// **How a pass sets each lap's width, and the width it carries from one
/// block to the next**: one a pass, which every block and run its interior
/// split reads takes its probe from (`Width::probe`).
///
/// **What it carries is a shape's**: a `COPY` block is entered at what the
/// last `COPY` block's probe kept, a run at what the last run's kept, under
/// its ceiling — one before any has kept one — each the ladder its climbs kept (`Ladder`), and
/// probed a step either way from its top (`Climb`). A width is read off one
/// cost curve, and the shape decides it.
#[derive(Debug)]
pub struct Width {
    /// Whether its count is a ceiling.
    ceiling: bool,
    /// What the pass carries for each shape: `None` until a lap of one is
    /// probed.
    carried: Mutex<[Option<Ladder>; 2]>,
}

impl Width {
    /// A pass reading every lap at the readers the budget affords at its
    /// count: a stated count, or one recommended as a count.
    pub const fn fixed() -> Self {
        Self { ceiling: false, carried: Mutex::new([None, None]) }
    }

    /// A pass under a ceiling, no block having kept a width yet.
    #[cfg(test)]
    pub(crate) const fn probed() -> Self {
        Self { ceiling: true, carried: Mutex::new([None, None]) }
    }

    /// Whether the pass's count is a ceiling.
    pub(crate) fn is_ceiling(&self) -> bool {
        self.ceiling
    }

    /// What the pass carries for `shape`: one alone before any is probed.
    fn carried(&self, shape: Shape) -> Ladder {
        let carried = self.carried.lock().unwrap_or_else(PoisonError::into_inner);
        carried[shape.carry()].clone().unwrap_or_else(Ladder::new)
    }

    /// Carry `kept` for `shape`'s next block.
    fn carry(&self, shape: Shape, kept: &Ladder) {
        let mut carried = self.carried.lock().unwrap_or_else(PoisonError::into_inner);
        match &mut carried[shape.carry()] {
            Some(ladder) => ladder.clone_from(kept),
            slot => *slot = Some(kept.clone()),
        }
    }

    /// **The width the pass settled at for `shape`**, which its closing
    /// status says: the top of the ladder it carries, `None` where it probed
    /// no lap of that shape, a fixed pass probing none.
    pub(crate) fn settled(&self, shape: Shape) -> Option<usize> {
        let carried = self.carried.lock().unwrap_or_else(PoisonError::into_inner);
        carried[shape.carry()].as_ref().map(Ladder::width)
    }

    /// A pass under `arrangement`, its count a ceiling
    /// ([`Arrangement::is_ceiling`]) or fixed.
    pub fn of(arrangement: &Arrangement) -> Self {
        Self { ceiling: arrangement.is_ceiling(), ..Self::fixed() }
    }

    /// **The probe one block or run is read under**, reading at most
    /// `ceiling` pieces at once, the readers its arrangement seats at the
    /// pass's count: at `ceiling` where the pass is fixed. Where that count is a
    /// ceiling, as `under` says: from what the pass carries for `shape`, the
    /// readers of `source` above each lap's width parked while it is read, or at
    /// `ceiling`, those no piece is out for parked ([`Under::Parcels`]) or none
    /// ([`Under::Count`]); a park is the owner's of what its dump's readers hold
    /// ([`ParkedReader`]).
    pub(crate) fn probe<'a>(
        &'a self,
        source: &'a OwnedSource,
        ceiling: usize,
        (shape, under): (Shape, Under),
    ) -> Probe<'a> {
        let ceiling = ceiling.max(1);
        let (width, seats) = match under {
            _ if !self.ceiling => (ceiling, None),
            Under::Count => (ceiling, None),
            Under::Parcels => (ceiling, Some(Seated::ByPiece(UnseatedReaders::none(source)))),
            Under::Climb => {
                let climb = Climb::entered(&self.carried(shape), ceiling);
                (climb.width(), Some(Seated::Climbing { climb, carried: self }))
            }
        };
        let steering = seats.map(|seats| Steering { seats, source, ceiling });
        let mut probe = Probe { shape, width, steering, parked: Vec::new() };
        probe.park(0);
        probe
    }
}

/// What a probe under a ceiling parks readers by: which of them are seated, and
/// the source whose others it parks, with its dump's owner.
struct Steering<'a> {
    seats: Seated<'a>,
    source: &'a OwnedSource,
    ceiling: usize,
}

/// Which readers under a ceiling are seated.
enum Seated<'a> {
    /// Those of the width a climb reads at, the pass carrying what it keeps.
    Climbing { climb: Climb, carried: &'a Width },
    /// Those a piece is out for ([`Under::Parcels`]), the others counted.
    ByPiece(UnseatedReaders<'a>),
}

/// The width each lap of one block or run is read at, and what it
/// measured of each ([`Width::probe`]).
pub(crate) struct Probe<'a> {
    shape: Shape,
    width: usize,
    steering: Option<Steering<'a>>,
    parked: Vec<ParkedReader<'a>>,
}

impl Probe<'_> {
    /// A probe reading every lap `width` pieces wide, measuring and never
    /// steering.
    #[cfg(test)]
    pub(crate) fn fixed(width: usize, shape: Shape) -> Self {
        Self { shape, width, steering: None, parked: Vec::new() }
    }

    /// The width the next lap is read at.
    pub(crate) fn width(&self) -> usize {
        self.width
    }

    /// **Take one lap's measurement, `out` pieces still out, and answer the
    /// next one's width**: the event this lap is, at the width it was read
    /// at, then the width the climb answers, the pass carrying the ladder it
    /// keeps, where it probes.
    pub(crate) fn lap(&mut self, lap: Lap, out: usize) -> usize {
        let Lap { pieces, bytes, elapsed, closes } = lap;
        tracing::debug!(
            target: PROBE_TARGET,
            shape = self.shape.as_str(),
            width = self.width,
            pieces,
            bytes,
            nanos = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX),
            closes,
            "scan lap",
        );
        if let Some(Steering { seats: Seated::Climbing { climb, carried }, .. }) =
            &mut self.steering
        {
            self.width = climb.lap(&lap);
            carried.carry(self.shape, climb.kept());
        }
        self.park(out);
        self.width
    }

    /// Hold the readers above the width parked, and no others, but for one
    /// that has a piece of the `out` still out: a narrower width parks each
    /// as its piece is folded, a parked reader holding nothing
    /// (`docs/design/decisions.md`, "D162"). Over a stream still being indexed,
    /// every reader no piece is out for.
    fn park(&mut self, out: usize) {
        let Some(Steering { seats, source, ceiling }) = &mut self.steering else { return };
        let above = |seated: usize| ceiling.saturating_sub(seated);
        match seats {
            Seated::Climbing { .. } => {
                let above = above(self.width.max(out));
                self.parked.truncate(above);
                while self.parked.len() < above {
                    self.parked.push(ParkedReader::park(source));
                }
            }
            Seated::ByPiece(unseated) => unseated.set(above(out)),
        }
    }
}

/// **The laps of a block or run, its pieces folded as they finish**
/// (`super::run_region`), measured for its probe, a block standing for either: each ends as many pieces after the last as the
/// width it was read at.
///
/// **A lap at another width than the last begins with the pieces out as the
/// width moved**, cut at the last one's and folded in it beside its own, so
/// a block's laps tile it and none after that one holds a piece cut at
/// another width. The climb sets that lap aside, as it does the block's first
/// ([`Climb`]): a narrower width's would otherwise read pieces that were read
/// side by side at the wider.
///
/// **A block whose end nothing states is entered one piece wide, whatever the
/// width its probe reads it at, and each piece folded widens that by one**
/// (`docs/design/decisions.md`, "D341"), up to the probe's width. The pieces
/// folded on the way are the first lap's, with those out as the probe's width
/// was reached, so no lap a climb counts holds one, and a block of fewer pieces
/// than that is one lap, its closing one. One whose end is stated is entered at
/// the probe's width, its first lap as many pieces as any.
pub(crate) struct Laps<'a> {
    probe: Probe<'a>,
    /// How wide the block may be read by the pieces folded of it: one, and one
    /// more by each, or no bound where its end is stated.
    entered: usize,
    /// How far the block was folded as the lap began, and when.
    from: u64,
    began: Moment,
    /// The pieces folded since, and how many the lap ends at: none known
    /// before the block has been read at its probe's width.
    folded: usize,
    ends_at: Option<usize>,
}

impl<'a> Laps<'a> {
    /// The laps of a block read under `probe`, its rows beginning at `from` and
    /// its end `stated` before it is read, or not.
    pub(crate) fn new(probe: Probe<'a>, from: u64, stated: bool) -> Self {
        let entered = if stated { usize::MAX } else { 1 };
        let ends_at = (probe.width() <= entered).then_some(probe.width());
        Self { probe, entered, from, began: Moment::at(from), folded: 0, ends_at }
    }

    /// How many pieces may be out: the readers seated, or fewer where the
    /// block was entered too few pieces ago.
    pub(crate) fn width(&self) -> usize {
        self.entered.min(self.seated())
    }

    /// How many readers are seated: the width the probe reads at.
    pub(crate) fn seated(&self) -> usize {
        self.probe.width()
    }

    /// **A piece is cut, `out` then out with it**: a reader is seated for it where
    /// they are seated by the piece.
    pub(crate) fn cut(&mut self, out: usize) {
        self.probe.park(out);
    }

    /// **A piece is folded, carrying the block to `through`, `out` more still
    /// out**, which ends a lap where it is its last, and seats the readers the
    /// next is read by.
    pub(crate) fn folded(&mut self, through: u64, out: usize) {
        self.folded += 1;
        self.entered = self.entered.saturating_add(1);
        if self.ends_at.is_none() && self.entered >= self.seated() {
            self.ends_at = Some(self.folded + out + self.seated());
        }
        if self.ends_at.is_none_or(|ends_at| self.folded < ends_at) {
            return self.probe.park(out);
        }
        let (read_at, lap) = (self.probe.width(), self.measured(through, false));
        let width = self.probe.lap(lap, out);
        let left = if width == read_at { 0 } else { out };
        (self.from, self.began) = (through, Moment::at(through));
        (self.folded, self.ends_at) = (0, Some(left + width));
    }

    /// **The block ended at `end` in the piece folded last, none still out**:
    /// its last lap, whatever pieces it holds.
    pub(crate) fn closed(mut self, end: u64) {
        self.folded += 1;
        let lap = self.measured(end, true);
        self.probe.lap(lap, 0);
    }

    fn measured(&self, through: u64, closes: bool) -> Lap {
        let bytes = through.saturating_sub(self.from);
        Lap { pieces: self.folded, bytes, elapsed: self.began.elapsed(through), closes }
    }
}

/// What a climb is reading its current width for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The width it was entered at, whose rate its first step is set against.
    Entered,
    /// A step wider than the width kept; `through` where it passed through
    /// the one before it.
    Wider { through: bool },
    /// The step narrower than the width it was entered at: the rung under it
    /// on the ladder, the width it beat.
    Narrower,
    /// The width kept, read to the block's end.
    Settled,
}

/// **The climb one block's probe steers by** (`docs/design/decisions.md`,
/// "D201"): pure, handed each lap, answering the next one's width.
///
/// Entered at the widest rung of the ladder the pass carries for its shape
/// under its ceiling, the rungs above dropped, it reads that width's rate,
/// then a step wider — double the width kept, at most the ceiling —
/// **kept only where its rate passes the kept one's by [`PROBE_MARGIN`]**,
/// pushed onto the ladder, and climbs on from it. **A step under the margin
/// that is no loss is passed through once** to the next, which is set against
/// the width kept, not the step passed. A step lost, or a second short of the
/// margin, settles at the width kept. **Where no wider step is kept, the step
/// narrower is the rung under the width entered at, the one it beat**, **kept
/// where its rate is no loss against it**, popped to, so a width carried past
/// what this block's read needs comes back down, while one noisy read cannot
/// take a width the pass holds, which beat that step by the margin; nor can
/// it take the one popped to, which beat the rung under it.
///
/// **A rate is [`PROBE_SPAN`] laps' bytes over their summed time**, and
/// the laps it reads are each width's steady ones: **the first lap read at
/// a width** — a block's opening one, whose pieces all start at once and
/// which reads slow on a `COPY` block, or a step's, which holds the pieces
/// out as the width moved ([`Laps`]) and reads slow climbing — and its closing
/// one, whose pieces read past its end, are read and counted for nothing, so a
/// span reads the laps the margin is read off.
/// A block ending mid-step leaves the width kept to be carried. **The
/// climb's rungs, paid once a pass for each shape bar a rung a step down
/// pops, and a step gaining under the margin, the ceiling's included, are the margin's price**
/// (`docs/design/decisions.md`, "D202").
#[derive(Debug, Clone)]
pub(crate) struct Climb {
    ceiling: usize,
    entered: usize,
    kept: Ladder,
    width: usize,
    phase: Phase,
    /// The width kept's rate, in bytes a nanosecond, once read; a step down
    /// popping it settles the climb, which reads it no more.
    kept_rate: f64,
    /// The steady laps read at the current width so far: their count,
    /// bytes and time.
    span: (usize, u64, u128),
    /// Whether the current width has read its first lap, which is set
    /// aside.
    opened: bool,
}

impl Climb {
    /// A climb entered at `carried`'s widest rung under `ceiling`, the
    /// rungs above it dropped, so every width it keeps was read; its step
    /// wider at most the ceiling.
    pub(crate) fn entered(carried: &Ladder, ceiling: usize) -> Self {
        let ceiling = ceiling.max(1);
        let mut kept = carried.clone();
        kept.under_ceiling(ceiling);
        let width = kept.width();
        Self {
            ceiling,
            entered: width,
            kept,
            width,
            phase: Phase::Entered,
            kept_rate: 0.0,
            span: (0, 0, 0),
            opened: false,
        }
    }

    /// The width the next lap is read at.
    pub(crate) fn width(&self) -> usize {
        self.width
    }

    /// The ladder kept so far: what the pass carries.
    pub(crate) fn kept(&self) -> &Ladder {
        &self.kept
    }

    /// Take one lap's measurement, and answer the next one's width, whose
    /// first lap, where it is another, is set aside.
    pub(crate) fn lap(&mut self, lap: &Lap) -> usize {
        let read_at = self.width;
        self.measure(lap);
        self.opened = self.width == read_at;
        self.width
    }

    /// Count `lap` toward the current width's span where it is steady,
    /// stepping once the span is full.
    fn measure(&mut self, lap: &Lap) {
        let steady = self.opened && !lap.closes && lap.pieces >= self.width;
        if !steady || self.phase == Phase::Settled || lap.elapsed.is_zero() {
            return;
        }
        let (laps, bytes, nanos) = &mut self.span;
        *laps += 1;
        *bytes = bytes.saturating_add(lap.bytes);
        *nanos = nanos.saturating_add(lap.elapsed.as_nanos());
        if *laps < PROBE_SPAN {
            return;
        }
        let rate = *bytes as f64 / *nanos as f64;
        self.span = (0, 0, 0);
        match self.phase {
            Phase::Entered => {
                self.kept_rate = rate;
                self.wider();
            }
            Phase::Wider { through } => {
                if rate > self.kept_rate * PROBE_MARGIN {
                    self.kept.push(self.width);
                    self.kept_rate = rate;
                    self.wider();
                } else if !through && rate >= self.kept_rate && self.width < self.ceiling {
                    self.width = self.width.saturating_mul(2).min(self.ceiling);
                    self.phase = Phase::Wider { through: true };
                } else {
                    self.unwidened();
                }
            }
            Phase::Narrower => {
                if rate >= self.kept_rate {
                    self.kept.pop();
                }
                self.settle();
            }
            Phase::Settled => {}
        }
    }

    /// A step wider than the width kept, or none past the ceiling.
    fn wider(&mut self) {
        if self.kept.width() >= self.ceiling {
            return self.unwidened();
        }
        self.width = self.kept.width().saturating_mul(2).min(self.ceiling);
        self.phase = Phase::Wider { through: false };
    }

    /// No wider step kept from here: the step narrower where none was kept
    /// in this block, settled at the width kept otherwise.
    fn unwidened(&mut self) {
        match self.kept.under() {
            Some(under) if self.kept.width() == self.entered => {
                self.width = under;
                self.phase = Phase::Narrower;
            }
            _ => self.settle(),
        }
    }

    fn settle(&mut self) {
        self.width = self.kept.width();
        self.phase = Phase::Settled;
    }
}

#[cfg(test)]
mod tests;
