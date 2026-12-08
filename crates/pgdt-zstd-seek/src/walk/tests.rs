use super::{Scratch, walk};
use crate::block::Header;
use crate::entropy::{Entropy, Table};

fn header(kind: u32, size: usize, last: bool) -> Header {
    let [a, b, c, _] = (u32::from(last) | kind << 1 | (size as u32) << 3).to_le_bytes();
    Header::parse([a, b, c]).unwrap()
}

/// A raw and an RLE block decode to the size their header states and carry
/// no sequences; neither moves the state.
#[test]
fn a_stored_block_is_its_stated_size() {
    let mut entropy = Entropy::frame_start();
    let mut scratch = Scratch::default();
    let raw = walk(header(0, 5, false), b"abcde", &mut entropy, &mut scratch).unwrap();
    assert_eq!((raw.plaintext, raw.sequences), (5, false));
    let rle = walk(header(1, 700, true), b"x", &mut entropy, &mut scratch).unwrap();
    assert_eq!((rle.plaintext, rle.sequences), (700, false));
    assert_eq!(entropy, Entropy::frame_start());
}

/// A compressed block of raw literals and one sequence under three RLE
/// tables states them, moves the repeat offsets, and decodes to its literals
/// and its match; repeating them after, its restatement grows by a byte a
/// table.
#[test]
fn a_compressed_block_moves_the_state_it_states() {
    let mut entropy = Entropy::frame_start();
    let mut scratch = Scratch::default();
    let mut body = vec![10 << 3];
    body.extend_from_slice(b"abcdefghij");
    body.extend_from_slice(&[1, 0x54, 10, 2, 0, 0b0000_0100]);
    let walked = walk(header(2, body.len(), false), &body, &mut entropy, &mut scratch).unwrap();
    assert_eq!((walked.plaintext, walked.sequences, walked.restated), (13, true, body.len()));
    assert_eq!(
        (&entropy.literal_lengths, &entropy.offsets, &entropy.match_lengths),
        (&Table::Rle(10), &Table::Rle(2), &Table::Rle(0))
    );
    assert_eq!(entropy.repeat_offsets, [1, 1, 4]);

    let mut repeated = vec![10 << 3];
    repeated.extend_from_slice(b"klmnopqrst");
    repeated.extend_from_slice(&[1, 0xFC, 0b0000_0101]);
    let walked =
        walk(header(2, repeated.len(), true), &repeated, &mut entropy, &mut scratch).unwrap();
    assert_eq!((walked.plaintext, walked.restated), (13, repeated.len() + 3));
    assert_eq!(entropy.repeat_offsets, [2, 1, 1]);
}

/// A treeless literals section with no table before it, and a sequence
/// count with nothing after it, are refused.
#[test]
fn a_block_the_format_refuses_is_refused() {
    let mut scratch = Scratch::default();
    let treeless = [3 | 1 << 4, 0, 0, 0];
    assert!(
        walk(header(2, 4, false), &treeless, &mut Entropy::frame_start(), &mut scratch).is_err()
    );
    let cut = [0, 1];
    assert!(walk(header(2, 2, false), &cut, &mut Entropy::frame_start(), &mut scratch).is_err());
}
