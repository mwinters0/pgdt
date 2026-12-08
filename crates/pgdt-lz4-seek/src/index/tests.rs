use std::num::NonZeroU64;

use super::{Checkpoint, End, Index, Start};
use crate::error::Error;
use crate::frame::Descriptor;

const SPACING: NonZeroU64 = NonZeroU64::new(1000).unwrap();

fn linked() -> Descriptor {
    Descriptor {
        legacy: false,
        linked: true,
        block_checksums: false,
        content_checksum: false,
        block_max: 64 << 10,
        content_size: None,
    }
}

fn block(plaintext: u64, offset: u64, descriptor: Descriptor, window: u32) -> Checkpoint {
    let start = Start::Block { descriptor, frame_plaintext: 0, window };
    Checkpoint { plaintext, offset, start, crc: Some(1) }
}

fn first() -> Checkpoint {
    Checkpoint { crc: Some(0), ..Checkpoint::frame(0, 0) }
}

fn refusal(checkpoints: Vec<Checkpoint>, end: Option<End>) -> &'static str {
    let frames = if end.is_some() { checkpoints.len() as u64 } else { 1 };
    match Index::from_parts(SPACING, checkpoints, frames, Some(linked()), end) {
        Err(Error::InvalidIndex { reason }) => reason,
        other => panic!("{other:?}"),
    }
}

/// What an index this crate builds holds, a persisted one is held to.
#[test]
fn an_index_breaking_an_invariant_is_refused() {
    let end = Some(End { plaintext: 5000, compressed: 900 });
    assert_eq!(refusal(vec![], None), "no checkpoint");
    assert_eq!(
        refusal(vec![Checkpoint::frame(0, 4)], None),
        "the first checkpoint is not between frames at the file's start"
    );
    assert_eq!(
        refusal(
            vec![first(), block(1500, 300, linked(), 1500), block(1400, 400, linked(), 1400)],
            None
        ),
        "checkpoints are not in file order"
    );
    let unnamed = Descriptor { block_max: 1000, ..linked() };
    assert_eq!(
        refusal(vec![first(), block(1500, 300, unnamed, 1500)], None),
        "a descriptor no frame header states"
    );
    let odd_legacy = Descriptor { linked: true, ..Descriptor::LEGACY };
    assert_eq!(
        refusal(vec![first(), block(1500, 300, odd_legacy, 1500)], None),
        "a descriptor no frame header states"
    );
    assert_eq!(
        refusal(vec![first(), block(1500, 300, linked(), 1499)], None),
        "a window that is not its frame's last 64 KiB"
    );
    let independent = Descriptor { linked: false, ..linked() };
    assert_eq!(
        refusal(vec![first(), block(1500, 300, independent, 1500)], None),
        "a window that is not its frame's last 64 KiB"
    );
    let mut late = block(1500, 300, linked(), 0);
    late.start = Start::Block { descriptor: linked(), frame_plaintext: 1600, window: 0 };
    assert_eq!(refusal(vec![first(), late], None), "a frame beginning after its checkpoint");
    assert_eq!(
        refusal(vec![first(), Checkpoint::frame(1500, 300)], end),
        "a unit carries no CRC-32"
    );
    assert_eq!(
        refusal(
            vec![first(), block(1500, 300, linked(), 1500)],
            Some(End { plaintext: 1600, compressed: 300 })
        ),
        "the end is before the last checkpoint"
    );
}

/// An unfinished index's last unit is open, and every other is a task
/// spanning one checkpoint to the next.
#[test]
fn an_index_s_units_run_checkpoint_to_checkpoint() {
    let mut checkpoints =
        vec![first(), Checkpoint::frame(1500, 300), block(70_000, 900, linked(), 65_536)];
    checkpoints[1].crc = Some(2);
    let index = Index::from_parts(SPACING, checkpoints.clone(), 2, Some(linked()), None).unwrap();
    assert_eq!(index.unit_count(), 2);
    assert_eq!(index.size(), super::Size::Open { at_least: 70_000 });
    let unit = index.unit(1).unwrap();
    assert_eq!((unit.plaintext_range(), unit.compressed_range()), (1500..70_000, 300..900));
    assert_eq!(index.unit_at(69_999), Some(1));
    assert_eq!(index.unit_at(70_000), None);
    assert!(index.unit(2).is_none());
    checkpoints[2].crc = None;
    let complete = Index::from_parts(
        SPACING,
        checkpoints,
        2,
        Some(linked()),
        Some(End { plaintext: 80_000, compressed: 1000 }),
    )
    .unwrap_err();
    assert_eq!(complete, Error::InvalidIndex { reason: "a unit carries no CRC-32" });
}

/// An index counts at least the frames its checkpoints show: each one
/// between frames, but an open index's last, and the frame a block's
/// checkpoint sits inside.
#[test]
fn an_index_counts_the_frames_its_checkpoints_show() {
    let mut second = Checkpoint::frame(1500, 300);
    second.crc = Some(2);
    let end = Some(End { plaintext: 5000, compressed: 900 });
    let refused = |checkpoints: Vec<Checkpoint>, frames, end| {
        Index::from_parts(SPACING, checkpoints, frames, Some(linked()), end).unwrap_err()
    };
    let fewer = Error::InvalidIndex { reason: "fewer frames than its checkpoints show" };
    assert_eq!(refused(vec![first(), second], 1, end), fewer);
    let largest = Some(linked());
    assert!(Index::from_parts(SPACING, vec![first(), second], 2, largest, end).is_ok());
    let open = vec![first(), Checkpoint::frame(1500, 300)];
    assert!(Index::from_parts(SPACING, open, 1, largest, None).is_ok());
    assert_eq!(refused(vec![first(), block(1500, 300, linked(), 1500)], 0, None), fewer);
    assert!(Index::from_parts(SPACING, vec![Checkpoint::frame(0, 0)], 0, None, None).is_ok());
}

/// An index states the largest descriptor of the frames it counts, none
/// where it counts none, and never one a block's checkpoint outgrows.
#[test]
fn an_index_states_the_largest_descriptor_of_the_frames_it_counts() {
    let largest = Descriptor { block_max: 4 << 20, ..linked() };
    let at = |checkpoints: Vec<Checkpoint>, frames, largest| {
        Index::from_parts(SPACING, checkpoints, frames, largest, None)
    };
    let refused = |reason| Err(Error::InvalidIndex { reason });
    assert_eq!(at(vec![first()], 1, None), refused("no largest descriptor of the frames counted"));
    assert_eq!(
        at(vec![Checkpoint::frame(0, 0)], 0, Some(linked())),
        refused("a largest descriptor of no frame")
    );
    let unnamed = Descriptor { block_max: 1000, ..linked() };
    assert_eq!(at(vec![first()], 1, Some(unnamed)), refused("a descriptor no frame header states"));
    let inside = vec![first(), block(1500, 300, largest, 1500)];
    assert_eq!(
        at(inside.clone(), 1, Some(linked())),
        refused("a block's descriptor larger than the largest")
    );
    let index = at(inside, 1, Some(largest)).unwrap();
    assert_eq!(index.largest_descriptor(), Some(largest));
    // Only what a decode holds orders them: a legacy frame's is the most.
    let index = at(vec![first(), block(1500, 300, largest, 1500)], 1, Some(Descriptor::LEGACY));
    assert_eq!(index.unwrap().largest_descriptor(), Some(Descriptor::LEGACY));
}
