use std::io::Write as _;

use lz4_flex::frame::{BlockMode, BlockSize, FrameEncoder, FrameInfo};

use super::{Engine, Event, remember};
use crate::frame::{Descriptor, LEGACY_MAGIC, WINDOW_SIZE};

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

/// Inside a frame, the gathered piece and the plaintext hold exactly the
/// capacity `Descriptor::decoder_bytes` counts for them, fed in pieces that
/// gather a checksummed 4 MiB block across many calls and handed out into
/// room smaller than a block: a stored block shorter than its frame's
/// largest, then a frame of smaller blocks, then one of larger again.
#[test]
fn a_decode_holds_the_capacity_its_charge_counts() {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let noise: Vec<u8> = (0..(5 << 20) + 100_000)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect();
    let text: Vec<u8> =
        (0..400_000u32).flat_map(|i| format!("row {i}\t{}\n", i % 97).into_bytes()).collect();
    let frame = |plaintext: &[u8], size| {
        let info = FrameInfo::new()
            .block_size(size)
            .block_mode(BlockMode::Linked)
            .block_checksums(true)
            .content_checksum(true);
        let mut encoder = FrameEncoder::with_frame_info(info, Vec::new());
        encoder.write_all(plaintext).unwrap();
        encoder.finish().unwrap()
    };
    let plaintext = [&noise[..], &text[..300_000], &text[..]].concat();
    let file = [
        frame(&noise, BlockSize::Max4MB),
        frame(&text[..300_000], BlockSize::Max64KB),
        frame(&text, BlockSize::Max4MB),
    ]
    .concat();
    let mut engine = Engine::between(0, 0);
    let mut decoded = Vec::new();
    let mut out = [0u8; 16 << 10];
    let mut taken = 0;
    let mut frames = 0;
    loop {
        let input = &file[taken..(taken + (64 << 10)).min(file.len())];
        let step = engine.step(input, &mut out).unwrap();
        taken += step.consumed;
        decoded.extend_from_slice(&out[..step.produced]);
        frames += usize::from(matches!(step.event, Some(Event::Frame { .. })));
        if let Some((descriptor, _)) = engine.frame() {
            let expected = |d: &Descriptor| (d.gathered_max(), d.block_max as usize);
            assert_eq!(
                (engine.gathered.capacity(), engine.decoded.capacity()),
                expected(&descriptor),
                "at compressed offset {}",
                engine.offset()
            );
        }
        if !step.moved {
            break;
        }
    }
    assert_eq!(frames, 3);
    assert_eq!(taken, file.len());
    assert!(decoded == plaintext, "the plaintext decoded is the frames'");
}
