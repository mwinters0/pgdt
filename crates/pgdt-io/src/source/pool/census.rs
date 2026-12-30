//! **Every pool alive in this process and what each may hold**: a test's
//! census of who holds a run's buffers, never an embedder's. Exact under
//! nextest, which runs each test in its own process; a test taking it under
//! libtest serialises itself against its siblings, or tells its pools apart
//! by a slot no sibling states. Kept in production files because a pool is
//! made inside this crate, by an owner or the decode budget it makes, and
//! reached by no caller: one is read only by being counted where it is made.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::made;

/// What a pool's slots hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PoolKind {
    /// Read chunks: an opened dump's owner's, which its plain file and its
    /// archive's entries read into, and its decode budget's, which every
    /// compressed source and first pass of it reads into.
    Chunk,
    /// A parcel-path source's decoded parcels.
    Parcel,
}

/// **What one pool may hold now**, as it was last sized: a bound, not
/// what is on its free list, which a read in flight moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct PoolReading {
    pub kind: PoolKind,
    /// Its slot: the read length announced to it, the widest parcel a parcel
    /// pool has held, or the ceiling on a buffer it keeps unannounced.
    pub slot_bytes: usize,
    /// The slots its free list may take.
    pub free_slots: usize,
    /// The slots a parcel pool's retained parcels hold; none of a chunk
    /// pool's.
    pub retained: usize,
}

impl PoolReading {
    /// The most it may hold at once, in bytes: its free list's slots and its
    /// retained parcels', at its slot.
    pub fn bound(&self) -> usize {
        (self.free_slots + self.retained).saturating_mul(self.slot_bytes)
    }
}

/// **What every pool alive now may hold**, in the order they were made; a
/// dropped one is passed over and forgotten.
pub fn pool_census() -> Vec<PoolReading> {
    let mut made = made();
    made.retain(|(pool, _)| pool.strong_count() > 0);
    let read = |(pool, parcels): &(std::sync::Weak<super::BufferPool>, bool)| {
        let pool = pool.upgrade()?;
        let kind = if *parcels { PoolKind::Parcel } else { PoolKind::Chunk };
        let retained = match kind {
            PoolKind::Chunk => 0,
            PoolKind::Parcel => pool.reserved.load(Ordering::Relaxed).min(pool.slots()),
        };
        Some(PoolReading {
            kind,
            slot_bytes: pool.slot_bytes(),
            free_slots: pool.free_slots(),
            retained,
        })
    };
    made.iter().filter_map(read).collect()
}

/// **The most parcels each parcel pool alive now has had alive at once**, in
/// the order the pools were made: those retained, those being decoded, and
/// those dropped from the retained list and still viewed, which no slot count
/// holds, each keeping its buffer until its last view goes.
pub fn most_parcels_alive() -> Vec<usize> {
    of_parcel_pools(|state| state.most_out)
}

/// **How many parcels each parcel pool alive now has had decoded into it**, in
/// the order the pools were made: past what a file holds, those decoded again.
pub fn parcels_decoded() -> Vec<usize> {
    of_parcel_pools(|state| state.taken)
}

fn of_parcel_pools(read: impl Fn(&super::PoolState) -> usize) -> Vec<usize> {
    let read =
        |pool: Arc<super::BufferPool>| read(&pool.state.lock().unwrap_or_else(|e| e.into_inner()));
    let made = made();
    let parcels = made.iter().filter(|(_, parcels)| *parcels);
    parcels.filter_map(|(pool, _)| pool.upgrade()).map(read).collect()
}
