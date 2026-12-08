use std::num::NonZeroU64;

use super::{Checkpoint, End, Index, Start};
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
    match Index::from_parts(SPACING, checkpoints, frames, Some(WINDOW), end) {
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
            1,
            Some(WINDOW),
            end
        ),
        Err(Error::InvalidIndex { reason: "fewer frames than its checkpoints show" })
    );
    assert_eq!(
        Index::from_parts(SPACING, vec![first()], 0, Some(WINDOW), None),
        Err(Error::InvalidIndex { reason: "a largest window of no frame" })
    );
    assert_eq!(
        Index::from_parts(SPACING, vec![first()], 1, None, end),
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
        1,
        Some(3000),
        None,
    );
    assert!(index.is_ok());
}
