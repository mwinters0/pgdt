use super::{Fault, HEADER_LEN, Header, gather, restate};
use crate::entropy::OFFSETS;
use crate::ncount::describe;

/// A compressed block: two raw literals, one sequence under `modes`, each
/// table's description in `descriptions`, and a bitstream of one byte.
fn block(modes: u8, descriptions: &[u8]) -> (Header, Vec<u8>) {
    let mut body = vec![2 << 3, b'a', b'b', 1, modes];
    body.extend_from_slice(descriptions);
    body.push(0x81);
    let word = 2u32 << 1 | (body.len() as u32) << 3;
    let [a, b, c, _] = word.to_le_bytes();
    (Header::parse([a, b, c]).unwrap(), body)
}

/// A repeat of a table the checkpoint holds as RLE becomes RLE of its
/// symbol, inserted where that table's description goes; a table described
/// before it is stepped over, and an RLE one the block states is kept.
#[test]
fn a_repeated_rle_table_is_restated_in_place() {
    let offsets = describe(OFFSETS.predefined, OFFSETS.predefined_log);
    let mut descriptions = offsets.clone();
    descriptions.push(5);
    let (header, body) = block(3 << 6 | 2 << 4 | 1 << 2, &descriptions);
    let mut out = Vec::new();
    assert_eq!(restate(header, &body, [Some(7), None, Some(9)], 1 << 17, &mut out), Ok(true));
    let mut expected = vec![2 << 3, b'a', b'b', 1, 1 << 6 | 2 << 4 | 1 << 2, 7];
    expected.extend_from_slice(&offsets);
    expected.extend_from_slice(&[5, 0x81]);
    assert_eq!(out[HEADER_LEN..], expected);
    assert_eq!(
        Header::parse(out[..HEADER_LEN].try_into().unwrap()).unwrap().body_len(),
        expected.len()
    );

    let (header, body) = block(2 << 4 | 3 << 2, &offsets);
    out.clear();
    assert_eq!(restate(header, &body, [Some(7), Some(8), Some(9)], 1 << 17, &mut out), Ok(true));
    let mut expected = vec![2 << 3, b'a', b'b', 1, 2 << 4 | 1 << 2];
    expected.extend_from_slice(&offsets);
    expected.extend_from_slice(&[9, 0x81]);
    assert_eq!(out[HEADER_LEN..], expected);
}

/// A block whose repeats are of tables the checkpoint holds otherwise is
/// written as it came, and settles the watch.
#[test]
fn a_block_repeating_no_rle_table_is_unchanged() {
    let (header, body) = block(3 << 6 | 3 << 4 | 3 << 2, &[]);
    let mut out = Vec::new();
    assert_eq!(restate(header, &body, [None; 3], 1 << 17, &mut out), Ok(true));
    assert_eq!(out[HEADER_LEN..], body);
}

/// A block carrying no sequences — raw, RLE, or compressed with none — is
/// written as it came and leaves the watch on.
#[test]
fn a_block_with_no_sequences_does_not_settle() {
    let mut body = vec![2 << 3, b'a', b'b', 0];
    let word = 2u32 << 1 | (body.len() as u32) << 3;
    let [a, b, c, _] = word.to_le_bytes();
    let mut out = Vec::new();
    assert_eq!(
        restate(Header::parse([a, b, c]).unwrap(), &body, [Some(1); 3], 1 << 17, &mut out),
        Ok(false)
    );
    assert_eq!(out[HEADER_LEN..], body);
    body.truncate(1);
    let raw = Header::parse([(1 << 3) as u8, 0, 0]).unwrap();
    out.clear();
    assert_eq!(restate(raw, &body, [Some(1); 3], 1 << 17, &mut out), Ok(false));
}

/// A block restated past its frame's largest is refused, and a reserved
/// modes bit or a section past the block is malformed.
#[test]
fn a_restatement_past_the_block_limit_or_a_malformed_block_is_refused() {
    let (header, body) = block(3 << 6, &[]);
    let mut out = Vec::new();
    assert_eq!(
        restate(header, &body, [Some(7), None, None], body.len(), &mut out),
        Err(Fault::TooLarge)
    );
    let (header, body) = block(3 << 6 | 1, &[]);
    assert!(matches!(
        restate(header, &body, [None; 3], 1 << 17, &mut out),
        Err(Fault::Malformed(_))
    ));
    let (header, body) = block(2 << 4, &[0xFF]);
    assert!(matches!(
        restate(header, &body, [None; 3], 1 << 17, &mut out),
        Err(Fault::Malformed(_))
    ));
    assert_eq!(Header::parse([3 << 1, 0, 0]), None);
}

/// **A block gathered a piece at a time is held at its own length**, never
/// the doubling `extend_from_slice` grows by, and a buffer gathering a
/// smaller block after it keeps what it has: what `decoder_bytes` charges
/// each block on this side.
#[test]
fn a_gathered_block_is_held_at_its_own_length() {
    let input: Vec<u8> = (0..HEADER_LEN + 100_000).map(|i| i as u8).collect();
    let mut gathered = Vec::new();
    let need = input.len();
    let mut at = 0;
    for piece in [1, 2, 7_000, 30_000, 60_000, 10_000] {
        let end = (at + piece).min(input.len());
        at += gather(&mut gathered, &input[at..end], need);
        assert!(gathered.capacity() <= need, "{} past {need}", gathered.capacity());
    }
    assert_eq!((at, gathered.len(), gathered.capacity()), (need, need, need));
    assert_eq!(gathered, input);

    gathered.clear();
    assert_eq!(gather(&mut gathered, &input[..500], 500), 500);
    assert_eq!(gathered.capacity(), need, "a smaller block reallocates nothing");
}

/// A restated block, and one appended unchanged, is held at its own length.
#[test]
fn a_restated_block_is_held_at_its_own_length() {
    let offsets = describe(OFFSETS.predefined, OFFSETS.predefined_log);
    let (header, body) = block(3 << 6 | 2 << 4 | 1 << 2, &offsets);
    let mut out = Vec::new();
    assert_eq!(restate(header, &body, [Some(7), None, None], 1 << 17, &mut out), Ok(true));
    assert_eq!(out.capacity(), out.len());

    let (header, body) = block(0, &[]);
    let mut out = Vec::new();
    assert_eq!(restate(header, &body, [Some(7), None, None], 1 << 17, &mut out), Ok(true));
    assert_eq!(out.capacity(), out.len());
}
