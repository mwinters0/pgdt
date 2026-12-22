//! **The probe** (`docs/design/decisions.md`, "D201"):
//! what the interior split measures of each window of pieces it dispatches
//! that carries its block forward — not one that fails, nor a `COPY` window
//! the file's end leaves nothing to carry — a `COPY` block's rows and an
//! `INSERT` run's alike, and the width it reads the next window at.
//!
//! **It holds no clock.** The dispatch times each window, from its cut to
//! its last piece folded ([`Cut`]), and hands the probe the bytes the window
//! carried the block or the run forward and how long that took ([`Window`]);
//! the probe answers the width of the next. A test therefore hands it any
//! duration it likes, and a test of a whole pass states the dispatch's clock
//! (`windows_timed_by`).
//!
//! **A count stated, or recommended as a count, is read at it**, or at the
//! readers the budget affords where fewer: the probe measures and never
//! steers. **A ceiling is probed**
//! (`pgdt_io::Jobs::Ceiling`): each window's rate is read, and the width is
//! the one [`Climb`] reads, from one up to the readers the budget affords at
//! the ceiling, the readers above it parked (`docs/design/decisions.md`,
//! "D162", "D201"). Either way each window is a `debug` event under
//! [`PROBE_TARGET`], the instrument the probe's margin and window were read
//! off at fixed widths, in the shipped build, which `pgdt` raises to `debug`
//! under `PGDT_LOG` (`docs/design/decisions.md`, "D200").

#[cfg(feature = "test-support")]
use std::sync::Arc;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use pgdt_io::{Arrangement, ByteRangeSource, Holdings, ParkedReader};

/// The target each window's event is emitted under, so a subscriber raises
/// it alone: what `PGDT_LOG` names to read the probe.
pub(crate) const PROBE_TARGET: &str = "pgdt::probe";

/// **The windows a width's rate is read over**: the probe's window, the
/// widest span the probe's window table reads (`docs/design/measurements.md`,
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

/// What a window's pieces read: a `COPY` block's rows or an `INSERT` run's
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

/// One window, as the dispatch measured it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Window {
    /// The pieces it was cut into, fewer than the width only where the file
    /// ends inside the window.
    pub pieces: usize,
    /// How far it carried the block or run forward: from where the window
    /// began to where the next one begins, or to the block's or run's end
    /// where the window holds it.
    pub bytes: u64,
    /// From the cut to its last piece folded, a refuted piece's second read
    /// included.
    pub elapsed: Duration,
    /// Whether it held the block's or run's end, past which its last pieces
    /// read bytes no row of it holds, so its rate is not the width's alone.
    pub closes: bool,
}

/// **When the dispatch cut a window, by the clock that times it**: the wall
/// clock, or the one a test's pass runs under (`windows_timed_by`).
pub(crate) enum Cut {
    Wall(Instant),
    #[cfg(feature = "test-support")]
    Stated {
        clock: StatedClock,
        at: Duration,
    },
}

impl Cut {
    /// A window cut now.
    pub(crate) fn now() -> Self {
        #[cfg(feature = "test-support")]
        if let Ok(clock) = STATED.try_with(Arc::clone) {
            let at = clock();
            return Self::Stated { clock, at };
        }
        Self::Wall(Instant::now())
    }

    /// How long since the window was cut.
    pub(crate) fn elapsed(&self) -> Duration {
        match self {
            Self::Wall(at) => at.elapsed(),
            #[cfg(feature = "test-support")]
            Self::Stated { clock, at } => clock().saturating_sub(*at),
        }
    }
}

/// A clock a test states: the time since an origin it chose.
#[cfg(feature = "test-support")]
pub type StatedClock = Arc<dyn Fn() -> Duration + Send + Sync>;

#[cfg(feature = "test-support")]
tokio::task_local! {
    /// The clock [`windows_timed_by`] scopes.
    static STATED: StatedClock;
}

/// **`future`'s output, every window it dispatches in this task timed by
/// `clock`** rather than the wall clock: so a test's pass climbs on the time
/// its source states, whatever a loaded host adds to each read. A test's
/// seam, never an embedder's.
#[cfg(feature = "test-support")]
pub async fn windows_timed_by<F: std::future::Future>(clock: StatedClock, future: F) -> F::Output {
    STATED.scope(clock, future).await
}

/// **How a pass sets each window's width, and the width it carries from one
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
    probes: bool,
    /// What the pass carries for each shape: `None` until a window of one
    /// is probed.
    carried: Mutex<[Option<Ladder>; 2]>,
}

impl Width {
    /// A pass reading every window at the readers the budget affords at its
    /// count: a stated count, or one recommended as a count.
    pub const fn fixed() -> Self {
        Self { probes: false, carried: Mutex::new([None, None]) }
    }

    /// A pass probing, from one until a block keeps a width, as a ceiling
    /// makes it.
    #[cfg(test)]
    pub(crate) const fn probed() -> Self {
        Self { probes: true, carried: Mutex::new([None, None]) }
    }

    /// Whether the pass probes: its count a ceiling.
    pub(crate) fn probes(&self) -> bool {
        self.probes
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
    /// no window of that shape, a fixed pass probing none.
    pub(crate) fn settled(&self, shape: Shape) -> Option<usize> {
        let carried = self.carried.lock().unwrap_or_else(PoisonError::into_inner);
        carried[shape.carry()].as_ref().map(Ladder::width)
    }

    /// A pass under `arrangement`: probed where its count is a ceiling
    /// ([`Arrangement::probes`]), fixed otherwise.
    pub fn of(arrangement: &Arrangement) -> Self {
        Self { probes: arrangement.probes(), ..Self::fixed() }
    }

    /// **The probe one block or run is read under**, reading at most
    /// `ceiling` pieces a window, the readers the budget affords at the
    /// pass's count: at `ceiling` where the pass is fixed, and from what the
    /// pass carries for `shape` where it probes, the readers of `source`
    /// above each window's width parked while it is read, with `holdings`, the
    /// owner of what its dump's readers hold ([`ParkedReader`]).
    pub(crate) fn probe<'a>(
        &'a self,
        source: &'a dyn ByteRangeSource,
        holdings: &'a Holdings,
        ceiling: usize,
        shape: Shape,
    ) -> Probe<'a> {
        let ceiling = ceiling.max(1);
        if !self.probes {
            return Probe { shape, width: ceiling, steering: None, parked: Vec::new() };
        }
        let climb = Climb::entered(&self.carried(shape), ceiling);
        let mut probe = Probe {
            shape,
            width: climb.width(),
            steering: Some(Steering { climb, carried: self, source, holdings, ceiling }),
            parked: Vec::new(),
        };
        probe.park();
        probe
    }
}

/// What a probed pass's probe steers by: its climb, the pass carrying what it
/// keeps, and the source whose readers above the width it parks, and its
/// dump's owner.
struct Steering<'a> {
    climb: Climb,
    carried: &'a Width,
    source: &'a dyn ByteRangeSource,
    holdings: &'a Holdings,
    ceiling: usize,
}

/// The width each window of one block or run is read at, and what it
/// measured of each ([`Width::probe`]).
pub(crate) struct Probe<'a> {
    shape: Shape,
    width: usize,
    steering: Option<Steering<'a>>,
    parked: Vec<ParkedReader<'a>>,
}

impl Probe<'_> {
    /// A probe reading every window `width` pieces wide, measuring and never
    /// steering.
    #[cfg(test)]
    pub(crate) fn fixed(width: usize, shape: Shape) -> Self {
        Self { shape, width, steering: None, parked: Vec::new() }
    }

    /// The width the next window is read at.
    pub(crate) fn width(&self) -> usize {
        self.width
    }

    /// **Take one window's measurement, and answer the next one's width**:
    /// the event this window is, at the width it was read at, then the width
    /// the climb answers, the pass carrying the ladder it keeps, where it
    /// probes.
    pub(crate) fn window(&mut self, window: Window) -> usize {
        let Window { pieces, bytes, elapsed, closes } = window;
        tracing::debug!(
            target: PROBE_TARGET,
            shape = self.shape.as_str(),
            width = self.width,
            pieces,
            bytes,
            nanos = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX),
            closes,
            "scan window",
        );
        if let Some(steering) = &mut self.steering {
            self.width = steering.climb.window(&window);
            steering.carried.carry(self.shape, steering.climb.kept());
        }
        self.park();
        self.width
    }

    /// Hold the readers above the width parked, and no others.
    fn park(&mut self) {
        let Some(steering) = &self.steering else { return };
        let above = steering.ceiling.saturating_sub(self.width);
        self.parked.truncate(above);
        while self.parked.len() < above {
            self.parked.push(ParkedReader::park(steering.holdings, steering.source));
        }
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
/// "D201"): pure, handed each window, answering the next one's width.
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
/// **A rate is [`PROBE_SPAN`] windows' bytes over their summed time**, and
/// the windows it reads are each width's steady ones: **the first window
/// read at a width** — a block's opening one, which reads slow on a `COPY`
/// block, or a step's, which reads slow climbing — its closing one, whose
/// pieces read past its end, and one the file's end cut short are read and
/// counted for nothing, so a span reads the windows the margin was read off.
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
    /// The steady windows read at the current width so far: their count,
    /// bytes and time.
    span: (usize, u64, u128),
    /// Whether the current width has read its first window, which is set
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

    /// The width the next window is read at.
    pub(crate) fn width(&self) -> usize {
        self.width
    }

    /// The ladder kept so far: what the pass carries.
    pub(crate) fn kept(&self) -> &Ladder {
        &self.kept
    }

    /// Take one window's measurement, and answer the next one's width, whose
    /// first window, where it is another, is set aside.
    pub(crate) fn window(&mut self, window: &Window) -> usize {
        let read_at = self.width;
        self.measure(window);
        self.opened = self.width == read_at;
        self.width
    }

    /// Count `window` toward the current width's span where it is steady,
    /// stepping once the span is full.
    fn measure(&mut self, window: &Window) {
        let steady = self.opened && !window.closes && window.pieces >= self.width;
        if !steady || self.phase == Phase::Settled || window.elapsed.is_zero() {
            return;
        }
        let (windows, bytes, nanos) = &mut self.span;
        *windows += 1;
        *bytes = bytes.saturating_add(window.bytes);
        *nanos = nanos.saturating_add(window.elapsed.as_nanos());
        if *windows < PROBE_SPAN {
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
