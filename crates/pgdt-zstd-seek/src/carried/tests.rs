use super::{ENTROPY_MAX, ENTROPY_MIN, decode, encode};
use crate::entropy::{Entropy, Table};

/// Every table kind and a Huffman description round-trip, and the shortest
/// and longest encodings are the bounds the index checks.
#[test]
fn an_entropy_round_trips_through_its_encoding() {
    let start = Entropy::frame_start();
    let mut out = Vec::new();
    assert_eq!(encode(&start, &mut out), ENTROPY_MIN);
    assert_eq!(decode(&out), Some(start));

    let longest = Entropy {
        huffman: Some(vec![127; 128]),
        literal_lengths: Table::Described(vec![1; 255]),
        offsets: Table::Described(vec![2; 255]),
        match_lengths: Table::Described(vec![3; 255]),
        repeat_offsets: [9, 8, 7],
    };
    out.clear();
    assert_eq!(encode(&longest, &mut out), ENTROPY_MAX);
    assert_eq!(decode(&out), Some(longest));

    let mixed = Entropy {
        huffman: Some(vec![130, 0x11]),
        literal_lengths: Table::Rle(4),
        offsets: Table::Predefined,
        match_lengths: Table::Described(vec![5, 6, 7]),
        repeat_offsets: [100, 4, 8],
    };
    out.clear();
    encode(&mixed, &mut out);
    assert_eq!(decode(&out), Some(mixed));
}

/// Bytes short of an encoding, past one, or tagging no table are refused.
#[test]
fn bytes_no_encoding_writes_are_refused() {
    let mut out = Vec::new();
    encode(&Entropy::frame_start(), &mut out);
    assert_eq!(decode(&out[..out.len() - 1]), None);
    let mut longer = out.clone();
    longer.push(0);
    assert_eq!(decode(&longer), None);
    let mut tagged = out.clone();
    *tagged.last_mut().unwrap() = 3;
    assert_eq!(decode(&tagged), None);
}
