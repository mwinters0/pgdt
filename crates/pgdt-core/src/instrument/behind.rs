//! How many decodes a compressed first pass began behind its frontier, and
//! how many of those it began while still holding the decode it left.
//!
//! What it answers is whether a run ever built a third decode a pass's
//! charge leaves out: a pass is charged its frontier and one decode behind
//! it, and drops the one it leaves before beginning the next (`pgdt-io`'s
//! `Sizing::pass_bytes`), so the second count is zero. Each codec's tests,
//! and a resident reading of decodes behind the frontier, fail where it is
//! not, or where too few are begun (`docs/design/roadmap-P18-zstd.md`, "What
//! a resident reading must show").
//!
//! **One hook, called where a codec's pass begins a decode behind its
//! frontier, before anything of the decode is built**, so one that then
//! fails is counted. **The counts are the process's**, every pass and codec
//! summed: a run reads one file. Nothing without the instrument: the hook
//! compiles to nothing, and the reading is absent.

/// A first pass is about to begin a decode behind its frontier, `holding`
/// whether a decode behind is still held as it does. Nothing without the
/// instrument.
#[inline]
pub fn behind_begun(holding: bool) {
    #[cfg(feature = "introspect")]
    enabled::begun(holding);
    #[cfg(not(feature = "introspect"))]
    let _ = holding;
}

#[cfg(feature = "introspect")]
pub use enabled::{BehindReading, behind_reading};

#[cfg(feature = "introspect")]
mod enabled {
    use std::sync::atomic::{AtomicU64, Ordering};

    /// What the first passes of a process began behind their frontiers.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct BehindReading {
        /// Every decode begun behind a frontier.
        pub begun: u64,
        /// Of those, how many were begun with the decode they replace still
        /// held: each a moment three decodes were alive.
        pub holding: u64,
    }

    /// `Relaxed` throughout: the counts guard no other memory, and a reading
    /// is taken once the reads are done.
    static BEGUN: AtomicU64 = AtomicU64::new(0);
    static HOLDING: AtomicU64 = AtomicU64::new(0);

    pub(super) fn begun(holding: bool) {
        BEGUN.fetch_add(1, Ordering::Relaxed);
        if holding {
            HOLDING.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// What the process's first passes have begun behind their frontiers so
    /// far. Racy against a read still running, which the caller avoids by
    /// reading once the run is done.
    pub fn behind_reading() -> BehindReading {
        BehindReading {
            begun: BEGUN.load(Ordering::Relaxed),
            holding: HOLDING.load(Ordering::Relaxed),
        }
    }
}

#[cfg(all(test, feature = "introspect"))]
mod tests {
    use super::*;

    #[test]
    fn a_decode_begun_holding_another_is_counted_apart() {
        // One process-wide reading, which no other test in this crate moves.
        assert_eq!(behind_reading(), BehindReading::default());
        behind_begun(false);
        assert_eq!(behind_reading(), BehindReading { begun: 1, holding: 0 });
        behind_begun(true);
        behind_begun(true);
        assert_eq!(behind_reading(), BehindReading { begun: 3, holding: 2 });
    }
}
