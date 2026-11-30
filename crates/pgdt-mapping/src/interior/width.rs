//! **The probe** (the P8 spec, "A run is held to the device-bound target"):
//! what the interior split measures of each window of pieces it dispatches
//! that carries its block forward — not one that fails, nor a `COPY` window
//! the file's end leaves nothing to carry — a `COPY` block's rows and an
//! `INSERT` run's alike, and the width it reads the next window at.
//!
//! **It holds no clock.** The dispatch times each window, from its cut to
//! its last piece folded, and hands the probe the bytes the window carried
//! the block or the run forward and how long that took ([`Window`]); the
//! probe answers the width of the next. A test therefore hands it any
//! duration it likes.
//!
//! **A count stated, or recommended as a count, is read at that count**: the
//! probe measures and never steers. **A ceiling is probed**
//! (`pgdt_io::Jobs::Ceiling`): each window's rate is read, and the width is
//! the one [`Climb`] keeps, from one up to the readers the budget affords at
//! the ceiling, the readers above it parked (`docs/design/decisions.md`,
//! "D162", "D201"). Either way each window is a `debug` event under
//! [`PROBE_TARGET`], the instrument the probe's margin and window were read
//! off at fixed widths, in the shipped build, which `pgdt` raises to `debug`
//! under `PGDT_LOG` (`docs/design/decisions.md`, "D200").

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use pgdt_io::{Arrangement, ByteRangeSource, ParkedReader};

/// The target each window's event is emitted under, so a subscriber raises
/// it alone: what `PGDT_LOG` names to read the probe.
pub(crate) const PROBE_TARGET: &str = "pgdt::probe";

/// **The windows a width's rate is read over**: the probe's window, the
/// widest span the probe's window table reads (`docs/design/measurements.md`,
/// "What a second scan worker buys, and where the plain path stops";
/// `docs/design/decisions.md`, "D201").
pub(crate) const PROBE_SPAN: usize = 4;

/// **What a wider width's rate must pass the width kept's by to be kept**:
/// the widest later-over-earlier p90 that table reads at spans of
/// [`PROBE_SPAN`], over every probed column and width
/// (`docs/design/measurements.md`, "What a second scan worker buys, and where
/// the plain path stops"; `docs/design/decisions.md`, "D201").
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

    /// Where a pass carries this shape's [`Kept`].
    const fn carry(self) -> usize {
        match self {
            Self::Rows => 0,
            Self::Run => 1,
        }
    }
}

/// **What a climb keeps, and a pass carries for one shape**: the width kept,
/// and the width it was set against — the one whose rate it passed by
/// [`PROBE_MARGIN`] — which is the step narrower the next block reads it
/// against (`docs/design/decisions.md`, "D201").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kept {
    /// The width kept.
    pub width: usize,
    /// The width it was set against: half it after a step past the margin, a
    /// quarter after a pass-through, and half it where it beat none, zero at
    /// one, which has no step narrower.
    pub against: usize,
}

impl Kept {
    /// A width beating no narrower one past the margin, its step narrower
    /// half it.
    const fn unset(width: usize) -> Self {
        Self { width, against: width / 2 }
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

/// **How a pass sets each window's width, and the width it carries from one
/// block to the next**: one a pass, which every block and run its interior
/// split reads takes its probe from (`Width::probe`).
///
/// **What it carries is a shape's**: a `COPY` block is entered at what the
/// last `COPY` block's probe kept, a run at what the last run's kept — one
/// before any has kept one — each a width and the one it was set against
/// (`Kept`), and probed a step either way from there (`Climb`). A width is
/// read off one cost curve, and the shape decides it.
#[derive(Debug)]
pub struct Width {
    probes: bool,
    carried: Mutex<[Kept; 2]>,
}

impl Width {
    /// A pass reading every window at the readers the budget affords at its
    /// count: a stated count, or one recommended as a count.
    pub const fn fixed() -> Self {
        Self { probes: false, carried: Mutex::new([Kept::unset(1); 2]) }
    }

    /// What the pass carries for `shape`.
    fn carried(&self, shape: Shape) -> Kept {
        self.carried.lock().unwrap_or_else(PoisonError::into_inner)[shape.carry()]
    }

    /// Carry `kept` for `shape`'s next block.
    fn carry(&self, shape: Shape, kept: Kept) {
        self.carried.lock().unwrap_or_else(PoisonError::into_inner)[shape.carry()] = kept;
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
    /// above each window's width parked while it is read ([`ParkedReader`]).
    pub(crate) fn probe<'a>(
        &'a self,
        source: &'a dyn ByteRangeSource,
        ceiling: usize,
        shape: Shape,
    ) -> Probe<'a> {
        let ceiling = ceiling.max(1);
        if !self.probes {
            return Probe { shape, width: ceiling, steering: None, parked: Vec::new() };
        }
        let climb = Climb::entered(self.carried(shape), ceiling);
        let mut probe = Probe {
            shape,
            width: climb.width(),
            steering: Some(Steering { climb, carried: self, source, ceiling }),
            parked: Vec::new(),
        };
        probe.park();
        probe
    }
}

/// What a probed pass's probe steers by: its climb, the pass carrying what it
/// keeps, and the source whose readers above the width it parks.
struct Steering<'a> {
    climb: Climb,
    carried: &'a Width,
    source: &'a dyn ByteRangeSource,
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
    /// the climb answers, which the pass carries, where it probes.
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
            self.parked.push(ParkedReader::park(steering.source));
        }
    }
}

/// What a climb is reading its current width for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The width it was entered at, whose rate every step is set against.
    Entered,
    /// A step wider than the width kept; `through` where it passed through
    /// the one before it.
    Wider { through: bool },
    /// The step narrower than the width it was entered at: the width that
    /// one was set against.
    Narrower,
    /// The width kept, read to the block's end.
    Settled,
}

/// **The climb one block's probe steers by** (`docs/design/decisions.md`,
/// "D201"): pure, handed each window, answering the next one's width.
///
/// Entered at what the pass carries for its shape, it reads that width's
/// rate, then a step wider — double the width kept, at most the ceiling —
/// **kept only where its rate passes the kept one's by [`PROBE_MARGIN`]**,
/// and climbs on from it. **A step under the margin that is no loss is
/// passed through once** to the next, which is set against the width kept,
/// not the step passed. A step lost, or a second short of the margin, settles
/// at the width kept. **Where no wider step is kept, the step narrower is the
/// width the one entered at was set against** — half it after a step past the
/// margin, a quarter after a pass-through — **kept where its rate is no loss
/// against it**, so a width carried past what this block's read needs comes
/// back down, while one noisy read cannot take a width the pass holds, which
/// beat that step by the margin. A step narrower kept beat nothing narrower,
/// so its own step narrower is half it.
///
/// **A rate is [`PROBE_SPAN`] windows' bytes over their summed time**, and
/// the windows it reads are a block's steady ones: its opening window, which
/// reads slow on a `COPY` block, its closing one, whose pieces read past its
/// end, and one the file's end cut short are read and counted for nothing.
/// A block ending mid-step leaves the width kept to be carried.
#[derive(Debug, Clone)]
pub(crate) struct Climb {
    ceiling: usize,
    entered: usize,
    kept: Kept,
    width: usize,
    phase: Phase,
    /// The width kept's rate, in bytes a nanosecond, once read.
    kept_rate: f64,
    /// The steady windows read at the current width so far: their count,
    /// bytes and time.
    span: (usize, u64, u128),
    opened: bool,
}

impl Climb {
    /// A climb entered at `carried`, its width at most `ceiling`: a width
    /// the ceiling lowers is set against half it, unless what it carried was
    /// set against less.
    pub(crate) fn entered(carried: Kept, ceiling: usize) -> Self {
        let ceiling = ceiling.max(1);
        let width = carried.width.clamp(1, ceiling);
        let kept = match carried.against < width {
            true => Kept { width, against: carried.against },
            false => Kept::unset(width),
        };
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

    /// The width kept so far, and what it was set against: what the pass
    /// carries.
    pub(crate) fn kept(&self) -> Kept {
        self.kept
    }

    /// Take one window's measurement, and answer the next one's width.
    pub(crate) fn window(&mut self, window: &Window) -> usize {
        let steady = self.opened && !window.closes && window.pieces >= self.width;
        self.opened = true;
        if !steady || self.phase == Phase::Settled || window.elapsed.is_zero() {
            return self.width;
        }
        let (windows, bytes, nanos) = &mut self.span;
        *windows += 1;
        *bytes = bytes.saturating_add(window.bytes);
        *nanos = nanos.saturating_add(window.elapsed.as_nanos());
        if *windows < PROBE_SPAN {
            return self.width;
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
                    self.kept = Kept { width: self.width, against: self.kept.width };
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
                    self.kept = Kept::unset(self.width);
                }
                self.settle();
            }
            Phase::Settled => {}
        }
        self.width
    }

    /// A step wider than the width kept, or none past the ceiling.
    fn wider(&mut self) {
        if self.kept.width >= self.ceiling {
            return self.unwidened();
        }
        self.width = self.kept.width.saturating_mul(2).min(self.ceiling);
        self.phase = Phase::Wider { through: false };
    }

    /// No wider step kept from here: the step narrower where none was kept
    /// in this block, settled at the width kept otherwise.
    fn unwidened(&mut self) {
        if self.kept.width == self.entered && self.kept.against >= 1 {
            self.width = self.kept.against;
            self.phase = Phase::Narrower;
        } else {
            self.settle();
        }
    }

    fn settle(&mut self) {
        self.width = self.kept.width;
        self.phase = Phase::Settled;
    }
}

#[cfg(test)]
mod tests;
