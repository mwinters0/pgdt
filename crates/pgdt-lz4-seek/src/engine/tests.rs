use super::{Engine, Event, remember};
use crate::frame::{LEGACY_MAGIC, WINDOW_SIZE};

/// The window is the last 64 KiB of everything remembered, however the
/// plaintext arrives.
#[test]
fn the_window_is_the_last_64_kib_remembered() {
    let plaintext: Vec<u8> = (0..200_000u32).map(|i| (i % 253) as u8).collect();
    for piece in [1, 1000, 40_000, WINDOW_SIZE, 70_000] {
        let mut history = Vec::new();
        let mut seen = 0;
        for chunk in plaintext.chunks(piece) {
            remember(&mut history, chunk);
            seen += chunk.len();
            assert_eq!(history, plaintext[seen.saturating_sub(WINDOW_SIZE)..seen], "{piece}");
        }
    }
}

/// A legacy frame's block length too large for one ends the frame, those
/// four bytes read again as the next frame's magic; a legacy frame may end at
/// the input's end, which no other frame may.
#[test]
fn a_legacy_frame_ends_at_a_magic_or_the_input_s_end() {
    let block = lz4_flex::block::compress(b"legacy plaintext");
    let mut file = LEGACY_MAGIC.to_le_bytes().to_vec();
    file.extend((block.len() as u32).to_le_bytes());
    file.extend(&block);
    let at_end = file.len();
    file.extend(LEGACY_MAGIC.to_le_bytes());
    let mut engine = Engine::between(0, 0);
    let mut out = [0u8; 64];
    let mut events = Vec::new();
    let mut taken = 0;
    let mut produced = 0;
    loop {
        let step = engine.step(&file[taken..], &mut out[produced..]).unwrap();
        taken += step.consumed;
        produced += step.produced;
        events.extend(step.event);
        if !step.moved {
            break;
        }
    }
    assert_eq!(&out[..produced], b"legacy plaintext");
    assert_eq!(
        events,
        [Event::Frame { since: 0 }, Event::Block { at: 4 }, Event::Frame { since: at_end as u64 }]
    );
    assert!(engine.may_end(), "the second legacy frame may end where the input does");
    assert_eq!(engine.offset(), file.len() as u64);
}
