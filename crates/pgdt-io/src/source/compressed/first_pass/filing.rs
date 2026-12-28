//! **What a first pass has filed ahead of its readers, and where the decode filing
//! it stands**: the state `ahead.rs` drives, which the pass holds
//! (`docs/design/decisions.md`, "D295").

use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use pgdt_core::Error;

use crate::source::compressed::parcels::OpenParcels;

/// How far past its parcels' spacing a slot goes, the spacing itself where that
/// is less: a parcel ends with the block that crosses its spacing, and one
/// longer still is filed in pieces.
const OVERRUN: u64 = 4 << 20;

/// **The slot a pass decodes a parcel into**, its parcels beginning `spacing`
/// apart: what is billed for each parcel it files.
pub(crate) const fn parcel_slot(spacing: u64) -> u64 {
    spacing.saturating_add(if spacing < OVERRUN { spacing } else { OVERRUN })
}

/// What a pass has filed and what is filing it.
pub(super) struct Ahead {
    /// The parcels filed, which the cache keeps under this value's address.
    pub(super) parcels: Arc<OpenParcels>,
    /// The slot a parcel is decoded into.
    pub(super) slot: usize,
    driver: Mutex<Driver>,
    /// Told each time a parcel is filed and as the driver rests.
    pub(super) moved: Condvar,
}

/// Where the decode on the kept thread stands.
#[derive(Default)]
pub(super) struct Driver {
    pub(super) run: Run,
    /// What stopped it, for the read that comes to where it did: the text
    /// before it is filed and read first.
    pub(super) refused: Option<Error>,
    /// Whether the pass's source is gone.
    pub(super) over: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Run {
    /// No job of it is out.
    #[default]
    Rests,
    /// A job is queued, behind whatever the thread runs first: **no read waits
    /// for it**, one running on that very thread among them.
    Sent,
    /// A job files, or is about to.
    Files,
}

impl Ahead {
    /// Nothing filed, of a stream whose parcels begin `spacing` apart.
    pub(super) fn new(spacing: u64) -> Self {
        Self {
            parcels: Arc::default(),
            slot: usize::try_from(parcel_slot(spacing)).unwrap_or(usize::MAX),
            driver: Mutex::default(),
            moved: Condvar::new(),
        }
    }

    /// The pass's source is gone: a driver running files no more.
    pub(super) fn end(&self) {
        self.driver().over = true;
    }

    /// The driver's standing, locked.
    pub(super) fn driver(&self) -> MutexGuard<'_, Driver> {
        self.driver.lock().unwrap_or_else(|e| e.into_inner())
    }
}
