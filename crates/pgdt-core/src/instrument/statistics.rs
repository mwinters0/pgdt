//! Statistics attribution: which allocations are statistics, and how the live
//! bytes compare with the account kept of them.
//!
//! **An allocation is a statistic when the thread making it is inside a
//! `StatisticsScope`**, which the gatherer enters for what it gathers —
//! building, observing, closing, folding, finishing and dropping an observer,
//! though not for a check's walks or a streamed field's head —
//! and which a block's statistics are decoded and replaced under, and sealed
//! into their `Arc` under, by a mapping pass and a re-read alike. A free is
//! attributed the same way, so a statistic freed outside every scope reads as
//! still live: the instrument errs towards finding the account short.
//!
//! What it answers is the reconciliation of `pgdt_mapping::statistics`'
//! account against the heap (`docs/design/decisions.md`, "D81"): at every
//! update the live statistics bytes this module counts are compared with the
//! account's total, and with that total less what it carries for allocations
//! charged ahead and for what is being freed — made or not yet, freed or not
//! yet, on any thread — and the worst shortfall of the first and excess of the
//! second are kept, raw and past the allowance the account gives its open
//! observers' uncharged growth then. What the account carried in flight at its
//! last update is kept as well, which is nothing once every announcement is
//! taken back.
//!
//! **Each growth charged ahead is compared with what its own thread allocated
//! for it** (`growth_charged`): the updates read a growth charged past what it
//! allocates as in flight until it is corrected, and no other thread's
//! allocations are in this comparison, so it is exact.

#[cfg(feature = "introspect")]
pub use enabled::{StatisticsReading, allocated, freed, statistics_reading};

/// Attributes every allocation and free the current thread makes to
/// statistics while it is alive. Scopes nest.
pub struct StatisticsScope {
    #[cfg(feature = "introspect")]
    outer: bool,
}

impl StatisticsScope {
    #[inline]
    pub fn enter() -> Self {
        Self::attributing(true)
    }

    /// Attributes nothing to statistics while it is alive, whatever scope it
    /// is inside: for a static built at its first use, which lives as long as
    /// the program and is no statistic, wherever that use falls, and for freeing
    /// what was allocated outside every scope.
    #[inline]
    pub fn leave() -> Self {
        Self::attributing(false)
    }

    #[inline]
    fn attributing(to_statistics: bool) -> Self {
        #[cfg(feature = "introspect")]
        {
            Self { outer: enabled::IN_STATISTICS.replace(to_statistics) }
        }
        #[cfg(not(feature = "introspect"))]
        {
            let _ = to_statistics;
            Self {}
        }
    }
}

#[cfg(feature = "introspect")]
impl Drop for StatisticsScope {
    fn drop(&mut self) {
        enabled::IN_STATISTICS.set(self.outer);
    }
}

/// Record that a cache load handed a pass `bytes` of block statistics — the
/// walk [`pgdt_model::DumpIndex::statistics_heap_bytes`] does. Nothing without the
/// instrument, and the call sites are `cfg`'d, so a shipped build does not walk
/// the index for it.
///
/// **It is the only statistics term a `query` has.** A query loads a cache and
/// keeps no `pgdt_mapping`'s `StatisticsAccount`, so nothing else says what
/// the cache handed it.
#[cfg(feature = "introspect")]
pub fn statistics_loaded(bytes: u64) {
    enabled::statistics_loaded(bytes);
}

/// Compare the account's new `total`, `in_flight` of it charged ahead of
/// allocations or for what is being freed, with the live statistics bytes,
/// keeping the worst difference either way past `allowance`, the uncharged
/// growth its open observers may hold. Nothing without the instrument.
#[inline]
pub fn statistics_account_updated(total: u64, in_flight: u64, allowance: u64) {
    #[cfg(feature = "introspect")]
    enabled::account_updated(total, in_flight, allowance);
    #[cfg(not(feature = "introspect"))]
    let _ = (total, in_flight, allowance);
}

/// Run `allocate`, which makes a growth the account was charged `charged`
/// bytes ahead of, and compare the two: the statistics bytes this thread
/// allocates in it, what it frees not taken off, are the charge exactly.
/// Without the instrument, `allocate` alone.
#[inline]
pub fn growth_charged<R>(charged: u64, allocate: impl FnOnce() -> R) -> R {
    #[cfg(feature = "introspect")]
    {
        let before = enabled::ALLOCATED_HERE.get();
        let made = allocate();
        enabled::growth_made(enabled::ALLOCATED_HERE.get() - before, charged);
        made
    }
    #[cfg(not(feature = "introspect"))]
    {
        let _ = charged;
        allocate()
    }
}

#[cfg(feature = "introspect")]
mod enabled {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicU64, Ordering};

    thread_local! {
        /// Whether this thread is inside a [`super::StatisticsScope`]. `const`
        /// and without a destructor, so reading it from inside an allocator
        /// allocates nothing and is sound on a thread being torn down.
        pub(super) static IN_STATISTICS: Cell<bool> = const { Cell::new(false) };
        /// The statistics bytes this thread has allocated, what it freed not
        /// taken off. `const` for the same reason.
        pub(super) static ALLOCATED_HERE: Cell<u64> = const { Cell::new(0) };
    }

    /// Statistics bytes allocated and not yet freed.
    static LIVE: AtomicU64 = AtomicU64::new(0);
    /// The largest [`LIVE`] reached.
    static LIVE_PEAK: AtomicU64 = AtomicU64::new(0);
    /// How many times the account was updated, and so compared.
    static CHECKS: AtomicU64 = AtomicU64::new(0);
    /// The largest allowance any update was given.
    static ALLOWANCE_PEAK: AtomicU64 = AtomicU64::new(0);
    /// How many growths were charged ahead, and so compared.
    static GROWTHS: AtomicU64 = AtomicU64::new(0);
    /// The most any growth's charge differed from what it allocated, either
    /// way.
    static GROWTH_MISCHARGED: AtomicU64 = AtomicU64::new(0);
    /// What the account carried in flight at the last update.
    static IN_FLIGHT: AtomicU64 = AtomicU64::new(0);
    /// The largest `live − total` and `total − in flight − live` any update
    /// read, and each past the allowance then — the second being the total
    /// less what it carries for allocations charged ahead and what is being
    /// freed.
    static SHORT: AtomicU64 = AtomicU64::new(0);
    static SHORT_PAST_ALLOWANCE: AtomicU64 = AtomicU64::new(0);
    static OVER: AtomicU64 = AtomicU64::new(0);
    static OVER_PAST_ALLOWANCE: AtomicU64 = AtomicU64::new(0);
    /// The most statistics heap any cache load handed a pass.
    static LOADED: AtomicU64 = AtomicU64::new(0);

    /// The binary's allocator reports `bytes` allocated on this thread.
    #[inline]
    pub fn allocated(bytes: usize) {
        if IN_STATISTICS.get() {
            ALLOCATED_HERE.set(ALLOCATED_HERE.get() + bytes as u64);
            let live = LIVE.fetch_add(bytes as u64, Ordering::Relaxed) + bytes as u64;
            LIVE_PEAK.fetch_max(live, Ordering::Relaxed);
        }
    }

    /// The binary's allocator reports `bytes` freed on this thread.
    #[inline]
    pub fn freed(bytes: usize) {
        if IN_STATISTICS.get() {
            LIVE.fetch_sub(bytes as u64, Ordering::Relaxed);
        }
    }

    pub(super) fn account_updated(total: u64, in_flight: u64, allowance: u64) {
        CHECKS.fetch_add(1, Ordering::Relaxed);
        ALLOWANCE_PEAK.fetch_max(allowance, Ordering::Relaxed);
        let live = LIVE.load(Ordering::Relaxed);
        // An allocation charged ahead may or may not have been made yet, and
        // what is being freed may or may not be gone, on this thread or
        // another: short of the total, over what it leaves.
        let short = live.saturating_sub(total);
        SHORT.fetch_max(short, Ordering::Relaxed);
        SHORT_PAST_ALLOWANCE.fetch_max(short.saturating_sub(allowance), Ordering::Relaxed);
        IN_FLIGHT.store(in_flight, Ordering::Relaxed);
        let over = total.saturating_sub(in_flight).saturating_sub(live);
        OVER.fetch_max(over, Ordering::Relaxed);
        OVER_PAST_ALLOWANCE.fetch_max(over.saturating_sub(allowance), Ordering::Relaxed);
    }

    /// A growth charged `charged` bytes ahead allocated `allocated`.
    pub(super) fn growth_made(allocated: u64, charged: u64) {
        GROWTHS.fetch_add(1, Ordering::Relaxed);
        GROWTH_MISCHARGED.fetch_max(allocated.abs_diff(charged), Ordering::Relaxed);
    }

    /// A cache load handed a pass `bytes` of block statistics.
    pub(super) fn statistics_loaded(bytes: u64) {
        LOADED.fetch_max(bytes, Ordering::Relaxed);
    }

    /// What the instrument has counted so far.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct StatisticsReading {
        /// The most block-statistics heap a cache load handed a pass
        /// ([`super::statistics_loaded`]).
        pub loaded: u64,
        /// Statistics bytes live now.
        pub live: u64,
        /// The most statistics bytes ever live at once.
        pub live_peak: u64,
        /// Account updates compared.
        pub checks: u64,
        /// The largest allowance any update was given.
        pub allowance_peak: u64,
        /// Growths charged ahead and compared with what they allocated.
        pub growths: u64,
        /// The most any growth's charge differed from what it allocated,
        /// either way.
        pub growth_mischarged: u64,
        /// What the account carried at its last update for allocations charged
        /// ahead and what was being freed.
        pub in_flight: u64,
        /// The largest amount any update found the account short of live.
        pub short: u64,
        /// The largest amount any update found it short past its allowance.
        pub short_past_allowance: u64,
        /// The largest amount any update found the account, less what it
        /// carried in flight, over live.
        pub over: u64,
        /// The largest amount any update found it over past its allowance.
        pub over_past_allowance: u64,
    }

    /// Read the counters. Racy against a thread still allocating, which the
    /// caller avoids by reading once the pass has returned.
    pub fn statistics_reading() -> StatisticsReading {
        StatisticsReading {
            loaded: LOADED.load(Ordering::Relaxed),
            live: LIVE.load(Ordering::Relaxed),
            live_peak: LIVE_PEAK.load(Ordering::Relaxed),
            checks: CHECKS.load(Ordering::Relaxed),
            allowance_peak: ALLOWANCE_PEAK.load(Ordering::Relaxed),
            growths: GROWTHS.load(Ordering::Relaxed),
            growth_mischarged: GROWTH_MISCHARGED.load(Ordering::Relaxed),
            in_flight: IN_FLIGHT.load(Ordering::Relaxed),
            short: SHORT.load(Ordering::Relaxed),
            short_past_allowance: SHORT_PAST_ALLOWANCE.load(Ordering::Relaxed),
            over: OVER.load(Ordering::Relaxed),
            over_past_allowance: OVER_PAST_ALLOWANCE.load(Ordering::Relaxed),
        }
    }
}
