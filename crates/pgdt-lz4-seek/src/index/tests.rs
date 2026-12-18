use std::num::NonZeroU64;

use super::{Checkpoint, End, Index, ParcelStart, Start};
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
    Checkpoint { plaintext, offset, start }
}

fn first() -> Checkpoint {
    Checkpoint::frame(0, 0)
}

/// A parcel start at each of `checkpoints` a pallet of an index ending at `end`
/// begins: a pallet of one parcel each.
fn opening(checkpoints: &[Checkpoint], end: Option<End>) -> Vec<ParcelStart> {
    let decodable = checkpoints.len() - usize::from(end.is_none());
    let start =
        |c: &Checkpoint| ParcelStart { plaintext: c.plaintext, offset: c.offset, crc: Some(1) };
    checkpoints[..decodable].iter().map(start).collect()
}

fn refusal(checkpoints: Vec<Checkpoint>, end: Option<End>) -> &'static str {
    let frames = if end.is_some() { checkpoints.len() as u64 } else { 1 };
    let starts = if checkpoints.is_empty() { vec![] } else { opening(&checkpoints, end) };
    match Index::from_parts(SPACING, checkpoints, starts, frames, Some(linked()), end) {
        Err(Error::InvalidIndex { reason }) => reason,
        other => panic!("{other:?}"),
    }
}

/// What an index this crate builds holds, a persisted one is held to.
#[test]
fn an_index_breaking_an_invariant_is_refused() {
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
        refusal(
            vec![first(), block(1500, 300, linked(), 1500)],
            Some(End { plaintext: 1600, compressed: 300 })
        ),
        "the end is before the last checkpoint"
    );
}

/// An unfinished index's last pallet is open, and every other is a task
/// spanning one checkpoint to the next.
#[test]
fn an_index_s_pallets_run_checkpoint_to_checkpoint() {
    let checkpoints =
        vec![first(), Checkpoint::frame(1500, 300), block(70_000, 900, linked(), 65_536)];
    let starts = opening(&checkpoints, None);
    let index =
        Index::from_parts(SPACING, checkpoints.clone(), starts.clone(), 2, Some(linked()), None)
            .unwrap();
    assert_eq!(index.pallet_count(), 2);
    assert_eq!(index.size(), super::Size::Open { at_least: 70_000 });
    let pallet = index.pallet(1).unwrap();
    assert_eq!((pallet.plaintext_range(), pallet.compressed_range()), (1500..70_000, 300..900));
    assert_eq!(index.pallet_at(69_999), Some(1));
    assert_eq!(index.pallet_at(70_000), None);
    assert!(index.pallet(2).is_none());
    let complete = Index::from_parts(
        SPACING,
        checkpoints,
        starts,
        2,
        Some(linked()),
        Some(End { plaintext: 80_000, compressed: 1000 }),
    )
    .unwrap_err();
    let reason = "a decodable pallet with no parcel start at its checkpoint";
    assert_eq!(complete, Error::InvalidIndex { reason });
}

/// An index counts at least the frames its checkpoints show: each one
/// between frames, but an open index's last, and the frame a block's
/// checkpoint sits inside.
#[test]
fn an_index_counts_the_frames_its_checkpoints_show() {
    let second = Checkpoint::frame(1500, 300);
    let end = Some(End { plaintext: 5000, compressed: 900 });
    let at = |checkpoints: Vec<Checkpoint>, frames, largest, end| {
        let starts = opening(&checkpoints, end);
        Index::from_parts(SPACING, checkpoints, starts, frames, largest, end)
    };
    let refused = |checkpoints: Vec<Checkpoint>, frames, end| {
        at(checkpoints, frames, Some(linked()), end).unwrap_err()
    };
    let fewer = Error::InvalidIndex { reason: "fewer frames than its checkpoints show" };
    assert_eq!(refused(vec![first(), second], 1, end), fewer);
    let largest = Some(linked());
    assert!(at(vec![first(), second], 2, largest, end).is_ok());
    let open = vec![first(), Checkpoint::frame(1500, 300)];
    assert!(at(open, 1, largest, None).is_ok());
    assert_eq!(refused(vec![first(), block(1500, 300, linked(), 1500)], 0, None), fewer);
    assert!(at(vec![Checkpoint::frame(0, 0)], 0, None, None).is_ok());
}

/// An index states the largest descriptor of the frames it counts, none
/// where it counts none, and never one a block's checkpoint outgrows.
#[test]
fn an_index_states_the_largest_descriptor_of_the_frames_it_counts() {
    let largest = Descriptor { block_max: 4 << 20, ..linked() };
    let at = |checkpoints: Vec<Checkpoint>, frames, largest| {
        let starts = opening(&checkpoints, None);
        Index::from_parts(SPACING, checkpoints, starts, frames, largest, None)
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

/// A parcel start opens each decodable pallet at its checkpoint, and the rest
/// lie inside one, in file order, each with its parcel's CRC-32; a pallet's task
/// holds its own parcel starts alone, its first at its checkpoint.
#[test]
fn an_index_s_parcel_starts_lie_inside_its_pallets() {
    let second = Checkpoint::frame(1500, 300);
    let start = |plaintext, offset| ParcelStart { plaintext, offset, crc: Some(3) };
    let end = Some(End { plaintext: 5000, compressed: 900 });
    let at = |inside: Vec<ParcelStart>, end: Option<End>| {
        let mut starts = opening(&[first(), second], end);
        starts.extend(inside);
        starts.sort_by_key(|s| s.offset);
        Index::from_parts(SPACING, vec![first(), second], starts, 2, Some(linked()), end)
    };
    let refused = |reason| Err(Error::InvalidIndex { reason });
    let index = at(vec![start(1000, 200), start(2000, 400), start(3000, 500)], end).unwrap();
    let parcel_starts = |pallet| {
        index.pallet(pallet).unwrap().parcel_starts().iter().map(|s| s.offset).collect::<Vec<_>>()
    };
    assert_eq!((parcel_starts(0), parcel_starts(1)), (vec![0, 200], vec![300, 400, 500]));
    assert_eq!(index.parcel_starts().len(), 5);
    let disordered = Index::from_parts(
        SPACING,
        vec![first(), second],
        vec![start(0, 0), start(1000, 200), start(900, 250), start(1500, 300)],
        2,
        Some(linked()),
        end,
    );
    assert_eq!(disordered, refused("parcel starts are not in file order"));
    assert_eq!(
        at(vec![start(1400, 300)], None),
        refused("a parcel start at a checkpoint's offset elsewhere in plaintext")
    );
    let unopened = Index::from_parts(
        SPACING,
        vec![first(), second],
        vec![start(0, 0), start(1400, 350)],
        2,
        Some(linked()),
        end,
    );
    assert_eq!(unopened, refused("a parcel start before its pallet's checkpoint"));
    assert_eq!(at(vec![start(1600, 200)], end), refused("a parcel start past its pallet's end"));
    assert_eq!(at(vec![start(2000, 900)], end), refused("a parcel start past its pallet's end"));
    assert_eq!(at(vec![start(2000, 400)], None), refused("a parcel start past its pallet's end"));
    let unchecked = ParcelStart { crc: None, ..start(1000, 200) };
    assert_eq!(at(vec![unchecked], end), refused("a parcel start carries no CRC-32"));
    let open = Index::from_parts(SPACING, vec![first(), second], vec![], 2, Some(linked()), None);
    assert_eq!(open, refused("a decodable pallet with no parcel start at its checkpoint"));
}
