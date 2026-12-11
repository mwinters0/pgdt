//! The resume proven: at every block boundary of a frame, a resume given only
//! what the frame carries across it decodes the rest of the frame exactly as
//! libzstd's whole-frame decode does.

mod frame;

use frame::fse::Dist;
use frame::huffman::Huffman;
use frame::{Boundary, Builder, Literals, Mode};
use pgdt_zstd_seek::{Entropy, Error, Resume, Table};

/// libzstd's decode of a whole frame: the oracle.
fn whole(frame: &[u8]) -> Vec<u8> {
    zstd::stream::decode_all(frame).expect("libzstd decodes the frame whole")
}

/// The rest of `frame` from `boundary`, resumed with `entropy`, fed `step`
/// bytes at a time into room for `room` bytes at a time.
fn resume(
    frame: &[u8],
    window: u64,
    boundary: &Boundary,
    entropy: &Entropy,
    plaintext: &[u8],
    step: usize,
    room: usize,
) -> Result<Vec<u8>, Error> {
    let mut resume = Resume::new(window, entropy, &plaintext[..boundary.plaintext])?;
    let (mut at, mut out) = (boundary.at, Vec::new());
    let mut buffer = vec![0u8; room];
    loop {
        let end = at.saturating_add(step).min(frame.len());
        let progress = resume.read(&frame[at..end], &mut buffer)?;
        at += progress.consumed;
        out.extend_from_slice(&buffer[..progress.produced]);
        if progress.consumed == 0 && progress.produced == 0 && at == frame.len() {
            return Ok(out);
        }
    }
}

/// Every boundary of `frame` resumes to the rest of libzstd's whole decode,
/// fed in several sizes of input and output.
fn resumes_everywhere(frame: &[u8], window: u64, boundaries: &[Boundary]) {
    let plaintext = whole(frame);
    for (i, boundary) in boundaries.iter().enumerate() {
        let (step, room) = [(usize::MAX, 1 << 20), (7, 1000), (1, 64)][i % 3];
        let rest = resume(frame, window, boundary, &boundary.entropy, &plaintext, step, room)
            .unwrap_or_else(|e| panic!("block {i} at {}: {e}", boundary.at));
        assert!(
            rest == plaintext[boundary.plaintext..],
            "block {i} at {} resumes to other bytes",
            boundary.at
        );
    }
}

/// Eight literals of three bits each.
fn even_huffman() -> Huffman {
    Huffman::new(&(b'a'..=b'h').map(|s| (s, 1)).collect::<Vec<_>>())
}

/// Four literals of one, two and three bits.
fn skewed_huffman() -> Huffman {
    Huffman::new(&[(b'a', 3), (b'b', 2), (b'c', 1), (b'd', 1)])
}

/// Literal lengths 0–7, with a "less than one" for 8.
fn literal_lengths() -> Dist {
    Dist::new(5, &[4, 4, 4, 4, 4, 4, 4, 3, -1])
}

/// Offset codes 0–10, the repeat codes and offsets up to 2045.
fn offsets() -> Dist {
    Dist::new(5, &[3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 2])
}

/// Match-length codes 0–31 evenly, and two longer.
fn match_lengths() -> Dist {
    let mut norm = vec![2i16; 32];
    norm[0] = 1;
    norm[1] = 1;
    norm.extend_from_slice(&[0, 0, 1, 0, 0, 0, 1]);
    Dist::new(6, &norm)
}

/// A frame stepping every table through every mode the format has — each
/// repeat of a described, a predefined and an RLE table, across blocks that
/// carry no sequences, and every literals mode — resumes at each boundary.
#[test]
fn every_table_mode_resumes_at_every_boundary() {
    use Mode::{Compressed, Predefined, Repeat, Rle};
    let mut b = Builder::new(14, 1);
    b.raw_block(3000);
    b.compressed_block(
        Literals::Compressed(even_huffman()),
        20,
        [Compressed(literal_lengths()), Compressed(offsets()), Compressed(match_lengths())],
    );
    b.compressed_block(Literals::Treeless, 30, [Repeat, Repeat, Repeat]);
    b.raw_block(500);
    b.compressed_block(Literals::Treeless, 10, [Repeat, Repeat, Repeat]);
    b.compressed_block(Literals::Raw, 25, [Predefined, Predefined, Predefined]);
    b.compressed_block(Literals::Treeless, 25, [Repeat, Repeat, Repeat]);
    b.compressed_block(Literals::Rle, 12, [Rle, Rle, Rle]);
    b.compressed_block(Literals::Compressed(skewed_huffman()), 12, [Repeat, Repeat, Repeat]);
    b.compressed_block(Literals::Treeless, 0, [Predefined, Predefined, Predefined]);
    b.rle_block(700);
    b.compressed_block(Literals::Treeless, 9, [Compressed(literal_lengths()), Repeat, Predefined]);
    b.compressed_block(Literals::Raw, 9, [Repeat, Rle, Repeat]);
    b.compressed_block(Literals::Compressed(even_huffman()), 0, [Rle, Rle, Rle]);
    b.raw_block(10);
    b.compressed_block(Literals::Treeless, 15, [Rle, Repeat, Repeat]);
    b.compressed_block(Literals::Treeless, 40, [Repeat, Repeat, Compressed(match_lengths())]);
    let window = b.window();
    let (frame, boundaries) = b.finish();
    resumes_everywhere(&frame, window, &boundaries);
}

/// Frames of random blocks in random modes, their sequences drawn to use the
/// repeat offsets — every code, after literals and after none — resume at
/// each boundary, the window cut to what the frame declares.
#[test]
fn random_frames_resume_at_every_boundary() {
    for seed in 0..150 {
        let mut b = Builder::new(12 + (seed % 4) as u32, seed);
        let first = 64 + b.rng.below(2000) as usize;
        b.raw_block(first);
        let mut huffman = false;
        let mut described = [false; 3];
        for _ in 0..24 {
            match b.rng.below(10) {
                0 => {
                    let len = 1 + b.rng.below(1500) as usize;
                    b.raw_block(len);
                }
                1 => {
                    let len = 1 + b.rng.below(3000) as usize;
                    b.rle_block(len);
                }
                _ => {
                    let literals = match b.rng.below(4) {
                        0 => Literals::Raw,
                        1 => Literals::Rle,
                        2 if huffman => Literals::Treeless,
                        _ => Literals::Compressed(if b.rng.below(2) == 0 {
                            even_huffman()
                        } else {
                            skewed_huffman()
                        }),
                    };
                    huffman |= matches!(literals, Literals::Compressed(_));
                    let modes: [Mode; 3] = std::array::from_fn(|t| match b.rng.below(4) {
                        0 => Mode::Predefined,
                        1 => Mode::Rle,
                        2 => Mode::Compressed([literal_lengths, offsets, match_lengths][t]()),
                        _ if described[t] => Mode::Repeat,
                        _ => Mode::Predefined,
                    });
                    let count = b.rng.below(40) as usize;
                    // A section with sequences states every table.
                    if count > 0 {
                        described = [true; 3];
                    }
                    b.compressed_block(literals, count, modes);
                }
            }
        }
        let window = b.window();
        let (frame, boundaries) = b.finish();
        resumes_everywhere(&frame, window, &boundaries);
    }
}

/// An RLE table seeded through a dictionary as its one symbol's distribution
/// does not resume (`docs/design/decisions.md`, "D283"): a block repeating
/// an RLE table reads its state with no bits, and a dictionary's table with
/// five or more, so without the restatement the bitstream is misread.
#[test]
fn an_rle_table_as_a_one_symbol_distribution_does_not_resume() {
    let mut b = Builder::new(14, 7);
    b.raw_block(2000);
    b.compressed_block(Literals::Raw, 20, [Mode::Predefined, Mode::Rle, Mode::Predefined]);
    b.compressed_block(Literals::Raw, 20, [Mode::Predefined, Mode::Repeat, Mode::Predefined]);
    let window = b.window();
    let (frame, boundaries) = b.finish();
    let plaintext = whole(&frame);
    let boundary = &boundaries[2];
    let Table::Rle(symbol) = boundary.entropy.offsets else { panic!("the offsets table is RLE") };
    let mut norm = vec![0i16; usize::from(symbol) + 1];
    norm[usize::from(symbol)] = 32;
    let one_symbol = Entropy {
        offsets: Table::Described(Dist::new(5, &norm).describe()),
        ..boundary.entropy.clone()
    };
    let misread = resume(&frame, window, boundary, &one_symbol, &plaintext, usize::MAX, 1 << 20);
    assert!(matches!(misread, Err(Error::Zstd { .. })), "the one-symbol table resumes");
    let restated =
        resume(&frame, window, boundary, &boundary.entropy, &plaintext, usize::MAX, 1 << 20)
            .unwrap();
    assert!(restated == plaintext[boundary.plaintext..]);
}

/// libzstd's own frames, streamed at several levels and `long`, resume at
/// their first block from the frame's start state.
#[test]
fn libzstd_s_streamed_frames_resume_at_their_first_block() {
    let plaintext: Vec<u8> =
        (0..400_000u32).flat_map(|i| format!("{}\t{}\n", i % 977, i / 13).into_bytes()).collect();
    for (level, long) in [(1, false), (3, false), (19, false), (3, true)] {
        let mut encoder = zstd::stream::Encoder::new(Vec::new(), level).unwrap();
        encoder.long_distance_matching(long).unwrap();
        if long {
            encoder.window_log(27).unwrap();
        }
        std::io::copy(&mut &plaintext[..], &mut encoder).unwrap();
        let frame = encoder.finish().unwrap();
        assert_eq!(frame[4], 0, "a streamed frame states no size, checksum or dictionary");
        let exponent = u32::from(frame[5] >> 3);
        let base = 1u64 << (10 + exponent);
        let window = base + base / 8 * u64::from(frame[5] & 7);
        let boundary = Boundary { at: 6, plaintext: 0, entropy: Entropy::frame_start() };
        let rest = resume(&frame, window, &boundary, &boundary.entropy, &plaintext, 4096, 1 << 16)
            .unwrap();
        assert!(rest == plaintext, "level {level}, long {long}");
    }
}

/// A repeat offset reaching past the window, or zero, and a table
/// description that is not one, are refused before libzstd is asked.
#[test]
fn a_checkpoint_no_frame_leaves_is_refused() {
    let mut entropy = Entropy::frame_start();
    entropy.repeat_offsets = [1, 4, 5000];
    assert_eq!(Resume::new(4096, &entropy, &[]).err(), Some(Error::RepeatOffset { offset: 5000 }));
    entropy.repeat_offsets = [0, 4, 8];
    assert_eq!(Resume::new(4096, &entropy, &[]).err(), Some(Error::RepeatOffset { offset: 0 }));
    let mut entropy = Entropy::frame_start();
    let mut description = offsets().describe();
    description.push(0);
    entropy.offsets = Table::Described(description);
    assert_eq!(Resume::new(4096, &entropy, &[]).err(), Some(Error::Table { table: "offsets" }));
    let mut entropy = Entropy::frame_start();
    entropy.huffman = Some(vec![130, 0x11]);
    assert_eq!(Resume::new(4096, &entropy, &[]).err(), Some(Error::Table { table: "Huffman" }));
}
