//! How many decodes a compressed first pass began behind its frontier, how
//! many of those it began while still holding the decode it left, and how
//! many pallet ends a decode behind the frontier crossed.
//!
//! The second answers whether a run ever built a third decode a pass's
//! charge leaves out: a pass is charged its frontier and one decode behind
//! it, and drops the one it leaves before beginning the next (`pgdt-io`'s
//! `Sizing::pass_bytes`), so it is zero. The third answers whether a run
//! read between pallets behind its frontier, which the first cannot, counting
//! too whatever a scan's restart or a read landing elsewhere begins. Each
//! codec's tests, and a resident reading of decodes behind the frontier,
//! fail where the second is not zero, or where too few ends are crossed
//! (`zstd-resident`). `mise run check` lints this build and runs none of
//! those tests: `release.py run -- cargo nextest run -p pgdt-io -p pgdt-core
//! --features pgdt-io/introspect,pgdt-core/introspect -E 'test(behind) |
//! test(an_instrumented_pass)'` does, and `pgdt`'s with `--features
//! introspect --bin pgdt`.
//!
//! **Two hooks**: one called where a codec's pass begins a decode behind its
//! frontier, before anything of the decode is built, so one that then fails
//! is counted; one where a closed pallet's decode reaches its pallet's end inside
//! a read and the read goes on into the next pallet, before that pallet's decode
//! is begun. A closed pallet decoded to its end only to compare its check, the
//! read having landed elsewhere, is no crossing. **The counts are the
//! process's**, every pass and codec summed: a run reads one file. Nothing
//! without the instrument: each hook compiles to nothing, and the reading is
//! absent.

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

/// A read behind a first pass's frontier ran its closed pallet's decode to the
/// pallet's end and goes on into the next pallet. Nothing without the instrument.
#[inline]
pub fn behind_crossed() {
    #[cfg(feature = "introspect")]
    enabled::crossed();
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
        /// How many pallet ends a read behind a frontier crossed, from a closed
        /// pallet into the next.
        pub crossed: u64,
    }

    /// `Relaxed` throughout: the counts guard no other memory, and a reading
    /// is taken once the reads are done.
    static BEGUN: AtomicU64 = AtomicU64::new(0);
    static HOLDING: AtomicU64 = AtomicU64::new(0);
    static CROSSED: AtomicU64 = AtomicU64::new(0);

    pub(super) fn begun(holding: bool) {
        BEGUN.fetch_add(1, Ordering::Relaxed);
        if holding {
            HOLDING.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(super) fn crossed() {
        CROSSED.fetch_add(1, Ordering::Relaxed);
    }

    /// What the process's first passes have begun behind their frontiers so
    /// far. Racy against a read still running, which the caller avoids by
    /// reading once the run is done.
    pub fn behind_reading() -> BehindReading {
        BehindReading {
            begun: BEGUN.load(Ordering::Relaxed),
            holding: HOLDING.load(Ordering::Relaxed),
            crossed: CROSSED.load(Ordering::Relaxed),
        }
    }
}

#[cfg(all(test, feature = "introspect"))]
mod tests {
    use super::*;

    #[test]
    fn a_decode_begun_holding_another_and_a_crossing_are_counted_apart() {
        // One process-wide reading, which no other test in this crate moves.
        assert_eq!(behind_reading(), BehindReading::default());
        behind_begun(false);
        assert_eq!(behind_reading(), BehindReading { begun: 1, holding: 0, crossed: 0 });
        behind_begun(true);
        behind_begun(true);
        behind_crossed();
        assert_eq!(behind_reading(), BehindReading { begun: 3, holding: 2, crossed: 1 });
    }
}
