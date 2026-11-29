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
//! **It measures and never steers**: every width is the arrangement's, which
//! a stated `--jobs` fixes and a source's recommendation answers today, so
//! [`Probe::window`] answers the width it was made at. What it measures is a
//! `debug` event a window under [`PROBE_TARGET`], the instrument the
//! probe's margin and window are read off at fixed widths, in the shipped
//! build, which `pgdt` raises to `debug` under `PGDT_LOG`
//! (`docs/design/decisions.md`, "D200").

use std::time::Duration;

/// The target each window's event is emitted under, so a subscriber raises
/// it alone: what `PGDT_LOG` names to read the probe.
pub(crate) const PROBE_TARGET: &str = "pgdt::probe";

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

/// The width each window of a pass's interior split is read at, and what
/// it measured of each.
#[derive(Debug)]
pub(crate) struct Probe {
    width: usize,
    shape: Shape,
}

impl Probe {
    /// A probe reading every window `width` pieces wide, measuring and never
    /// steering.
    pub(crate) fn fixed(width: usize, shape: Shape) -> Self {
        Self { width, shape }
    }

    /// The width the next window is read at.
    pub(crate) fn width(&self) -> usize {
        self.width
    }

    /// **Take one window's measurement, and answer the next one's width**:
    /// the event this window is, and the width it was read at.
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
        self.width
    }
}

#[cfg(test)]
mod tests;
