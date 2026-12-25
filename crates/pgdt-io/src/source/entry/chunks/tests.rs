//! Which of the chunks a first pass reads it keeps the places of.

use super::*;

/// The place `offset` bytes into the stream, its chunks 1,000 bytes long.
fn place(offset: u64) -> ChunkPlace {
    ChunkPlace { offset, at: offset + 5 * (offset / 1000) }
}

/// Each `at` told a pass reading chunks of `chunk` bytes, 64 KiB a read, as soon
/// as it is read, and where the parcels kept begin; `lag` bytes later if any.
fn kept(chunk: u64, parcels: &[u64], lag: u64) -> (Vec<u64>, usize) {
    let (mut passing, mut most) = (Passing::default(), 0);
    let (mut parcels, mut met) = (parcels.iter().peekable(), 0);
    for from in (0..4 << 20).step_by(64 << 10) {
        passing.read_from(from);
        while met < from + (64 << 10) {
            passing.met(place(met));
            met += chunk;
        }
        most = most.max(passing.recent.len());
        while let Some(at) = parcels.next_if(|at| **at + lag < from + (64 << 10)) {
            passing.parcel_begins(*at);
        }
    }
    (passing.parcels.iter().map(|place| place.offset).collect(), most)
}

/// **A parcel's place is the chunk it begins in**, said as late as a block
/// later, once however many begin there, and none for the entry's first.
#[test]
fn a_parcel_is_entered_at_its_own_chunk() {
    let parcels = [0, 10, 300_000, 1_000_000, 1_004_999, 1_005_000, 4_000_000];
    for lag in [0, 128 << 10] {
        let (kept, most) = kept(5000, &parcels, lag);
        assert_eq!(kept, [300_000, 1_000_000, 1_005_000, 4_000_000], "{lag}");
        assert!(most < 100, "{most} held");
    }
    let (kept, _) = kept(128 << 10, &parcels, 0);
    assert_eq!(kept, [262_144, 917_504, 3_932_160]);
}

/// **A stream cut into short chunks keeps few of them**, a parcel entered at
/// one less than [`SPARSE`] ahead of it.
#[test]
fn a_parcel_among_short_chunks_is_entered_close_ahead_of_it() {
    let parcels = [300_000, 2_000_001];
    for chunk in [1, 5, 700] {
        let (kept, most) = kept(chunk, &parcels, 0);
        assert_eq!(kept.len(), 2, "{chunk}");
        for (kept, parcel) in kept.into_iter().zip(parcels) {
            assert!(kept <= parcel && parcel - kept < SPARSE, "{chunk}: {kept} of {parcel}");
        }
        assert!(most as u64 <= 2 * (BEHIND + (64 << 10)) / SPARSE + 3, "{chunk}: {most} held");
    }
}

/// **A parcel said further behind than a pass keeps is none's**, and moves no
/// other's place.
#[test]
fn a_parcel_told_too_late_keeps_no_place() {
    let (told_late, _) = kept(5000, &[1_000_000], 2 * BEHIND);
    assert_eq!(told_late, [0; 0]);
}

/// **A chunk read again behind the frontier is met once.**
#[test]
fn a_chunk_read_again_is_met_once() {
    let mut passing = Passing::default();
    for offset in [0, 5000, 10_000, 5000, 10_000, 15_000] {
        passing.met(place(offset));
    }
    let met: Vec<u64> = passing.recent.iter().map(|chunk| chunk.offset).collect();
    assert_eq!(met, [0, 5000, 10_000, 15_000]);
}
