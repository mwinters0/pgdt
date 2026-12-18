//! How a pooled read came by its buffer: taken without the wait permitted, or
//! charged a slot under it, and whether every slot was charged when it asked,
//! how long it then waited, and how many waited beside it.
//!
//! What it answers is whether `pgdt_io`'s chunk pool seats the readers its
//! arrangement bills (`docs/design/decisions.md`, "D4"): a reader of a
//! plain source holds its chunk while it scans it, so above the pool's slots
//! the rest wait in `BufferPool::obtain`, and the time they wait, over the span
//! the pool was charged in, is how many readers stood idle on average.
//!
//! **Only with the instrument**: a shipped build neither reads a clock nor
//! keeps a count, the pool's calls being behind the same feature. **The counts
//! are the process's, per kind of pool**, not a reader's: a slot is counted
//! on whichever thread takes it — a reader's own, a kept thread, the blocking
//! pool's — with no reader named, so a reader's share is the pool's count over
//! the readers the run reported.

#[cfg(feature = "introspect")]
pub use enabled::{
    SlotPool, SlotReading, SlotWait, slot_charged, slot_reading, slot_uncharged, slot_wait_began,
};

#[cfg(feature = "introspect")]
mod enabled {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    /// Which kind of `BufferPool` a reading is of.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum SlotPool {
        /// A source's read chunks: a plain file's whole pool, and a compressed
        /// source's chunk half.
        Chunk,
        /// A parcel-path source's decoded pallets.
        Parcel,
    }

    impl SlotPool {
        /// Every kind, in the order a report lists them.
        pub const ALL: [SlotPool; 2] = [SlotPool::Chunk, SlotPool::Parcel];

        /// Its name in a report's keys.
        pub fn name(self) -> &'static str {
            match self {
                SlotPool::Chunk => "chunk",
                SlotPool::Parcel => "parcel",
            }
        }

        fn counts(self) -> &'static Counts {
            &COUNTS[self as usize]
        }
    }

    /// What one kind of pool's acquisitions came to.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct SlotReading {
        /// Buffers taken where the read loop did not permit a wait: never
        /// charged a slot, so never waited.
        pub uncharged: u64,
        /// Buffers charged a slot under a permitted wait.
        pub charged: u64,
        /// Of those, how many found every slot charged and waited.
        pub waited: u64,
        /// Their waits summed, in nanoseconds.
        pub waited_ns: u64,
        /// The most acquisitions waiting at once.
        pub waiting_peak: u64,
        /// The most slots charged at once.
        pub charged_peak: u64,
        /// The most slots the pool seated at any charged acquisition.
        pub slots_peak: u64,
        /// From the first charged acquisition to the last, in nanoseconds:
        /// `waited_ns` over it is how many acquisitions stood waiting on
        /// average while the pool was charged.
        pub span_ns: u64,
    }

    /// The counters behind a [`SlotReading`]. `Relaxed` throughout: they
    /// guard no other memory, and a reading is taken once the reads are done.
    struct Counts {
        uncharged: AtomicU64,
        charged: AtomicU64,
        waited: AtomicU64,
        waited_ns: AtomicU64,
        waiting: AtomicU64,
        waiting_peak: AtomicU64,
        charged_peak: AtomicU64,
        slots_peak: AtomicU64,
        /// Nanoseconds past [`EPOCH`]: `u64::MAX` until a charge.
        first_ns: AtomicU64,
        last_ns: AtomicU64,
    }

    impl Counts {
        const fn new() -> Self {
            Self {
                uncharged: AtomicU64::new(0),
                charged: AtomicU64::new(0),
                waited: AtomicU64::new(0),
                waited_ns: AtomicU64::new(0),
                waiting: AtomicU64::new(0),
                waiting_peak: AtomicU64::new(0),
                charged_peak: AtomicU64::new(0),
                slots_peak: AtomicU64::new(0),
                first_ns: AtomicU64::new(u64::MAX),
                last_ns: AtomicU64::new(0),
            }
        }
    }

    static COUNTS: [Counts; 2] = [Counts::new(), Counts::new()];

    /// What a charge's moment is measured from.
    static EPOCH: OnceLock<Instant> = OnceLock::new();

    fn since_epoch() -> u64 {
        let epoch = *EPOCH.get_or_init(Instant::now);
        u64::try_from(epoch.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    /// A buffer was taken from `pool` without a permitted wait.
    #[inline]
    pub fn slot_uncharged(pool: SlotPool) {
        pool.counts().uncharged.fetch_add(1, Ordering::Relaxed);
    }

    /// An acquisition from `pool` found every slot charged and is about to
    /// wait; [`SlotWait::ended`] once it is through.
    pub fn slot_wait_began(pool: SlotPool) -> SlotWait {
        let counts = pool.counts();
        let waiting = counts.waiting.fetch_add(1, Ordering::Relaxed) + 1;
        counts.waiting_peak.fetch_max(waiting, Ordering::Relaxed);
        SlotWait { pool, began: Instant::now() }
    }

    /// One acquisition's wait, begun.
    #[must_use = "a wait is counted when it ends"]
    pub struct SlotWait {
        pool: SlotPool,
        began: Instant,
    }

    impl SlotWait {
        /// The wait is through: a slot came free or the ceiling rose.
        pub fn ended(self) {
            let counts = self.pool.counts();
            let ns = u64::try_from(self.began.elapsed().as_nanos()).unwrap_or(u64::MAX);
            counts.waiting.fetch_sub(1, Ordering::Relaxed);
            counts.waited.fetch_add(1, Ordering::Relaxed);
            counts.waited_ns.fetch_add(ns, Ordering::Relaxed);
        }
    }

    /// A buffer from `pool` was charged a slot, leaving `charged` of its
    /// `slots` charged.
    pub fn slot_charged(pool: SlotPool, charged: usize, slots: usize) {
        let counts = pool.counts();
        let now = since_epoch();
        counts.charged.fetch_add(1, Ordering::Relaxed);
        counts.charged_peak.fetch_max(charged as u64, Ordering::Relaxed);
        counts.slots_peak.fetch_max(slots as u64, Ordering::Relaxed);
        counts.first_ns.fetch_min(now, Ordering::Relaxed);
        counts.last_ns.fetch_max(now, Ordering::Relaxed);
    }

    /// What `pool`'s acquisitions have come to so far. Racy against a read
    /// still running, which the caller avoids by reading once the run is done.
    pub fn slot_reading(pool: SlotPool) -> SlotReading {
        let c = pool.counts();
        let load = |a: &AtomicU64| a.load(Ordering::Relaxed);
        let (first, last) = (load(&c.first_ns), load(&c.last_ns));
        SlotReading {
            uncharged: load(&c.uncharged),
            charged: load(&c.charged),
            waited: load(&c.waited),
            waited_ns: load(&c.waited_ns),
            waiting_peak: load(&c.waiting_peak),
            charged_peak: load(&c.charged_peak),
            slots_peak: load(&c.slots_peak),
            span_ns: last.saturating_sub(first),
        }
    }
}

#[cfg(all(test, feature = "introspect"))]
mod tests {
    use super::*;

    #[test]
    fn a_wait_is_counted_with_its_peak_and_a_charge_with_its_span() {
        // One process-wide reading, so one test walks every transition, and
        // over the parcel pool, which no other test in this crate touches.
        let pool = SlotPool::Parcel;
        assert_eq!(slot_reading(pool), SlotReading::default());
        slot_uncharged(pool);
        slot_charged(pool, 1, 4);
        let first = slot_wait_began(pool);
        let second = slot_wait_began(pool);
        std::thread::sleep(std::time::Duration::from_millis(2));
        first.ended();
        second.ended();
        slot_charged(pool, 4, 4);
        let reading = slot_reading(pool);
        assert_eq!((reading.uncharged, reading.charged, reading.waited), (1, 2, 2), "{reading:?}");
        assert_eq!((reading.waiting_peak, reading.charged_peak, reading.slots_peak), (2, 4, 4));
        assert!(reading.waited_ns >= 4_000_000, "{reading:?}");
        assert!(reading.span_ns >= 2_000_000, "{reading:?}");
    }
}
