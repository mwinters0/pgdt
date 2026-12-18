use std::num::NonZeroU64;

use super::{Checkpoint, End, Index, ParcelStart, Start};
use crate::carried::ENTROPY_MIN;
use crate::error::Error;
use crate::frame::Descriptor;

const SPACING: crate::Spacing = crate::Spacing::uniform(NonZeroU64::new(1000).unwrap());
const WINDOW: u64 = 2048;

fn streamed() -> Descriptor {
    Descriptor { window: WINDOW, content_size: None, checksum: false }
}

fn block(plaintext: u64, offset: u64, descriptor: Descriptor, history: u32) -> Checkpoint {
    let start =
        Start::Block { descriptor, frame_plaintext: 0, entropy: ENTROPY_MIN as u16, history };
    Checkpoint { plaintext, offset, start }
}

fn first() -> Checkpoint {
    Checkpoint::frame(0, 0)
}

/// A parcel start at each of `checkpoints` a pallet of an index ending at `end`
/// begins, carrying a CRC-32 but a seek table's: a pallet of one parcel each.
fn opening(checkpoints: &[Checkpoint], end: Option<End>) -> Vec<ParcelStart> {
    let decodable = checkpoints.len() - usize::from(end.is_none());
    let start = |c: &Checkpoint| {
        let crc = (!matches!(c.start, Start::Seekable { .. })).then_some(1);
        ParcelStart { plaintext: c.plaintext, offset: c.offset, crc }
    };
    checkpoints[..decodable].iter().map(start).collect()
}

/// `Index::from_parts` over `checkpoints`, each a pallet of one parcel.
fn parts(
    checkpoints: Vec<Checkpoint>,
    frames: u64,
    largest: Option<u64>,
    end: Option<End>,
) -> crate::error::Result<Index> {
    let starts = if checkpoints.is_empty() { vec![] } else { opening(&checkpoints, end) };
    Index::from_parts(SPACING, checkpoints, starts, frames, largest, end)
}

fn refusal(checkpoints: Vec<Checkpoint>, end: Option<End>) -> &'static str {
    let frames = if end.is_some() { checkpoints.len() as u64 } else { 1 };
    match parts(checkpoints, frames, Some(WINDOW), end) {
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
            vec![first(), block(1500, 300, streamed(), 1500), block(1400, 400, streamed(), 1400)],
            None
        ),
        "checkpoints are not in file order"
    );
    let odd = Descriptor { window: 3000, ..streamed() };
    assert_eq!(
        refusal(vec![first(), block(1500, 300, odd, 1500)], None),
        "a descriptor no frame header states"
    );
    assert_eq!(
        refusal(vec![first(), block(1500, 300, streamed(), 1499)], None),
        "a history that is not its frame's last window"
    );
    assert_eq!(
        refusal(vec![first(), block(3000, 300, streamed(), 3000)], None),
        "a history that is not its frame's last window"
    );
    let mut short = block(1500, 300, streamed(), 1500);
    short.start =
        Start::Block { descriptor: streamed(), frame_plaintext: 0, entropy: 3, history: 1500 };
    assert_eq!(refusal(vec![first(), short], None), "an entropy no encoding is the length of");
    let mut late = block(1500, 300, streamed(), 0);
    late.start = Start::Block {
        descriptor: streamed(),
        frame_plaintext: 1600,
        entropy: ENTROPY_MIN as u16,
        history: 0,
    };
    assert_eq!(refusal(vec![first(), late], None), "a frame beginning after its checkpoint");
    assert_eq!(
        refusal(vec![first(), block(5001, 300, streamed(), 2048)], end),
        "the end is before the last checkpoint"
    );
    let wide = Descriptor { window: 4096, ..streamed() };
    assert_eq!(
        refusal(vec![first(), block(1500, 300, wide, 1500)], None),
        "a block's window larger than the largest"
    );
    assert_eq!(
        parts(vec![first(), Checkpoint::frame(1500, 300)], 1, Some(WINDOW), end),
        Err(Error::InvalidIndex { reason: "fewer frames than its checkpoints show" })
    );
    assert_eq!(
        parts(vec![first()], 0, Some(WINDOW), None),
        Err(Error::InvalidIndex { reason: "a largest window of no frame" })
    );
    assert_eq!(
        parts(vec![first()], 1, None, end),
        Err(Error::InvalidIndex { reason: "no largest window of the frames counted" })
    );
    let wider = crate::Spacing { parcel: NonZeroU64::new(2000).unwrap(), ..SPACING };
    let starts = opening(&[first()], end);
    assert_eq!(
        Index::from_parts(wider, vec![first()], starts, 1, Some(WINDOW), end),
        Err(Error::InvalidIndex { reason: "a parcel spacing wider than the checkpoints'" })
    );
}

/// A single segment's window is its content size, whatever a window
/// descriptor could state.
#[test]
fn a_single_segment_s_window_is_its_size() {
    let segment = Descriptor { window: 3000, content_size: Some(3000), checksum: true };
    let index = parts(vec![first(), block(1500, 300, segment, 1500)], 1, Some(3000), None);
    assert!(index.is_ok());
}

/// A seek table's index is its own checkpoints alone, each spanning an entry
/// and beginning a pallet of one parcel, which carries no CRC-32, and complete;
/// its pallets' windows are entries.
#[test]
fn a_seek_table_s_index_holds_its_own_checkpoints_alone() {
    let listed = |plaintext, offset, entries| Checkpoint {
        plaintext,
        offset,
        start: Start::Seekable { entries, checksums: true },
    };
    let end = Some(End { plaintext: 5000, compressed: 900 });
    let table = |checkpoints: Vec<Checkpoint>, end| parts(checkpoints, 2, Some(WINDOW), end);
    let index = table(vec![listed(0, 0, 3), listed(1500, 300, 1)], end).unwrap();
    assert_eq!(index.pallet(1).unwrap().window_len(), 12);
    assert_eq!(index.parcel_starts().len(), 2);
    let refused = |reason| Err(Error::InvalidIndex { reason });
    assert_eq!(
        table(vec![listed(0, 0, 3), listed(1500, 300, 1)], None),
        refused("a seek table's index that stops short of the file's end")
    );
    assert_eq!(
        table(vec![listed(0, 0, 3), listed(1500, 300, 0)], end),
        refused("a pallet of no seek table entry")
    );
    let checked = vec![
        ParcelStart { plaintext: 0, offset: 0, crc: None },
        ParcelStart { plaintext: 1500, offset: 300, crc: Some(1) },
    ];
    assert_eq!(
        Index::from_parts(
            SPACING,
            vec![listed(0, 0, 3), listed(1500, 300, 1)],
            checked,
            2,
            Some(WINDOW),
            end
        ),
        refused("a seek table's parcel carrying a CRC-32")
    );
    assert_eq!(
        table(vec![first(), listed(1500, 300, 1)], end),
        refused("a seek table's checkpoint beside one of another kind")
    );
    assert_eq!(
        parts(vec![listed(0, 0, 3), listed(1500, 300, 1)], 1, Some(WINDOW), end),
        refused("fewer frames than its checkpoints show")
    );
}

/// A parcel start opens each decodable pallet at its checkpoint, and the rest
/// lie inside one, in file order, each with its parcel's CRC-32, and never inside
/// a seek table's pallet; a pallet's task holds its own parcel starts alone, its
/// first at its checkpoint.
#[test]
fn an_index_s_parcel_starts_lie_inside_its_pallets() {
    let second = Checkpoint::frame(1500, 300);
    let start = |plaintext, offset| ParcelStart { plaintext, offset, crc: Some(3) };
    let end = Some(End { plaintext: 5000, compressed: 900 });
    let at = |inside: Vec<ParcelStart>, end: Option<End>| {
        let mut starts = opening(&[first(), second], end);
        starts.extend(inside);
        starts.sort_by_key(|s| s.offset);
        Index::from_parts(SPACING, vec![first(), second], starts, 2, Some(WINDOW), end)
    };
    let refused = |reason| Err(Error::InvalidIndex { reason });
    let index = at(vec![start(1000, 200), start(2000, 400), start(3000, 500)], end).unwrap();
    let parcel_starts = |pallet| {
        index.pallet(pallet).unwrap().parcel_starts().iter().map(|s| s.offset).collect::<Vec<_>>()
    };
    assert_eq!((parcel_starts(0), parcel_starts(1)), (vec![0, 200], vec![300, 400, 500]));
    let explicit = |starts: Vec<ParcelStart>| {
        Index::from_parts(SPACING, vec![first(), second], starts, 2, Some(WINDOW), end)
    };
    assert_eq!(
        explicit(vec![start(0, 0), start(1000, 200), start(900, 250), start(1500, 300)]),
        refused("parcel starts are not in file order")
    );
    assert_eq!(
        at(vec![start(1400, 300)], None),
        refused("a parcel start at a checkpoint's offset elsewhere in plaintext")
    );
    assert_eq!(
        explicit(vec![start(0, 0), start(1400, 350)]),
        refused("a parcel start before its pallet's checkpoint")
    );
    assert_eq!(at(vec![start(1600, 200)], end), refused("a parcel start past its pallet's end"));
    assert_eq!(at(vec![start(2000, 900)], end), refused("a parcel start past its pallet's end"));
    assert_eq!(at(vec![start(2000, 400)], None), refused("a parcel start past its pallet's end"));
    let unchecked = ParcelStart { crc: None, ..start(1000, 200) };
    assert_eq!(at(vec![unchecked], end), refused("a parcel start carries no CRC-32"));
    assert_eq!(
        explicit(vec![start(0, 0)]),
        refused("a decodable pallet with no parcel start at its checkpoint")
    );
    let listed = |plaintext, offset| Checkpoint {
        plaintext,
        offset,
        start: Start::Seekable { entries: 1, checksums: false },
    };
    let unchecked = |plaintext, offset| ParcelStart { plaintext, offset, crc: None };
    assert_eq!(
        Index::from_parts(
            SPACING,
            vec![listed(0, 0), listed(1500, 300)],
            vec![unchecked(0, 0), unchecked(1000, 200), unchecked(1500, 300)],
            2,
            Some(WINDOW),
            end
        ),
        refused("a parcel start inside a seek table's pallet")
    );
}
