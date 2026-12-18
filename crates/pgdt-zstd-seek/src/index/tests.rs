use std::num::NonZeroU64;

use super::{Checkpoint, End, Index, Start, Stop};
use crate::carried::ENTROPY_MIN;
use crate::error::Error;
use crate::frame::Descriptor;

const SPACING: NonZeroU64 = NonZeroU64::new(1000).unwrap();
const WINDOW: u64 = 2048;

fn streamed() -> Descriptor {
    Descriptor { window: WINDOW, content_size: None, checksum: false }
}

fn block(plaintext: u64, offset: u64, descriptor: Descriptor, history: u32) -> Checkpoint {
    let start =
        Start::Block { descriptor, frame_plaintext: 0, entropy: ENTROPY_MIN as u16, history };
    Checkpoint { plaintext, offset, start, crc: Some(1) }
}

fn first() -> Checkpoint {
    Checkpoint { crc: Some(0), ..Checkpoint::frame(0, 0) }
}

fn refusal(checkpoints: Vec<Checkpoint>, end: Option<End>) -> &'static str {
    let frames = if end.is_some() { checkpoints.len() as u64 } else { 1 };
    match Index::from_parts(SPACING, checkpoints, vec![], frames, Some(WINDOW), end) {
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
        refusal(vec![first(), Checkpoint::frame(1500, 300)], end),
        "a unit carries no CRC-32"
    );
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
        Index::from_parts(
            SPACING,
            vec![first(), Checkpoint { crc: Some(2), ..Checkpoint::frame(1500, 300) }],
            vec![],
            1,
            Some(WINDOW),
            end
        ),
        Err(Error::InvalidIndex { reason: "fewer frames than its checkpoints show" })
    );
    assert_eq!(
        Index::from_parts(SPACING, vec![first()], vec![], 0, Some(WINDOW), None),
        Err(Error::InvalidIndex { reason: "a largest window of no frame" })
    );
    assert_eq!(
        Index::from_parts(SPACING, vec![first()], vec![], 1, None, end),
        Err(Error::InvalidIndex { reason: "no largest window of the frames counted" })
    );
}

/// A single segment's window is its content size, whatever a window
/// descriptor could state.
#[test]
fn a_single_segment_s_window_is_its_size() {
    let segment = Descriptor { window: 3000, content_size: Some(3000), checksum: true };
    let index = Index::from_parts(
        SPACING,
        vec![first(), block(1500, 300, segment, 1500)],
        vec![],
        1,
        Some(3000),
        None,
    );
    assert!(index.is_ok());
}

/// A seek table's index is its own checkpoints alone, each spanning an entry
/// and carrying no CRC-32, and complete; its units' windows are entries.
#[test]
fn a_seek_table_s_index_holds_its_own_checkpoints_alone() {
    let listed = |plaintext, offset, entries| Checkpoint {
        plaintext,
        offset,
        start: Start::Seekable { entries, checksums: true },
        crc: None,
    };
    let end = Some(End { plaintext: 5000, compressed: 900 });
    let parts = |checkpoints: Vec<Checkpoint>, end| {
        Index::from_parts(SPACING, checkpoints, vec![], 2, Some(WINDOW), end)
    };
    let index = parts(vec![listed(0, 0, 3), listed(1500, 300, 1)], end).unwrap();
    assert_eq!(index.unit(1).unwrap().window_len(), 12);
    let refused = |reason| Err(Error::InvalidIndex { reason });
    assert_eq!(
        parts(vec![listed(0, 0, 3), listed(1500, 300, 1)], None),
        refused("a seek table's index that stops short of the file's end")
    );
    assert_eq!(
        parts(vec![listed(0, 0, 3), listed(1500, 300, 0)], end),
        refused("a unit of no seek table entry")
    );
    assert_eq!(
        parts(vec![listed(0, 0, 3), Checkpoint { crc: Some(1), ..listed(1500, 300, 1) }], end),
        refused("a seek table's unit carrying a CRC-32")
    );
    assert_eq!(
        parts(vec![first(), listed(1500, 300, 1)], end),
        refused("a seek table's checkpoint beside one of another kind")
    );
    assert_eq!(
        Index::from_parts(
            SPACING,
            vec![listed(0, 0, 3), listed(1500, 300, 1)],
            vec![],
            1,
            Some(WINDOW),
            end
        ),
        refused("fewer frames than its checkpoints show")
    );
}

/// A stop lies strictly inside a decodable unit, in file order, with its
/// block's CRC-32, and never in a seek table's index; a unit's task holds its
/// own stops alone.
#[test]
fn an_index_s_stops_lie_inside_its_units() {
    let second = Checkpoint { crc: Some(2), ..Checkpoint::frame(1500, 300) };
    let stop = |plaintext, offset| Stop { plaintext, offset, crc: Some(3) };
    let end = Some(End { plaintext: 5000, compressed: 900 });
    let at = |stops: Vec<Stop>, end| {
        Index::from_parts(SPACING, vec![first(), second], stops, 2, Some(WINDOW), end)
    };
    let refused = |reason| Err(Error::InvalidIndex { reason });
    let index = at(vec![stop(1000, 200), stop(2000, 400), stop(3000, 500)], end).unwrap();
    let stops =
        |unit| index.unit(unit).unwrap().stops().iter().map(|s| s.offset).collect::<Vec<_>>();
    assert_eq!((stops(0), stops(1)), (vec![200], vec![400, 500]));
    assert_eq!(
        at(vec![stop(2000, 400), stop(1000, 200)], end),
        refused("stops are not in file order")
    );
    assert_eq!(
        at(vec![stop(1500, 300)], end),
        refused("a stop at or before its unit's checkpoint")
    );
    assert_eq!(at(vec![stop(1600, 200)], end), refused("a stop past its unit's end"));
    assert_eq!(at(vec![stop(2000, 900)], end), refused("a stop past its unit's end"));
    assert_eq!(at(vec![stop(2000, 400)], None), refused("a stop past its unit's end"));
    let unchecked = Stop { crc: None, ..stop(1000, 200) };
    assert_eq!(at(vec![unchecked], end), refused("a stop carries no CRC-32"));
    let listed = |plaintext, offset| Checkpoint {
        plaintext,
        offset,
        start: Start::Seekable { entries: 1, checksums: false },
        crc: None,
    };
    assert_eq!(
        Index::from_parts(
            SPACING,
            vec![listed(0, 0), listed(1500, 300)],
            vec![stop(1000, 200)],
            2,
            Some(WINDOW),
            end
        ),
        refused("a stop in a seek table's index")
    );
}
