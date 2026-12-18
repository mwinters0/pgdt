//! The forward pass, the pallets its index makes and a pass resumed from it,
//! each held to the plaintext and to libzstd's whole-stream decode: over
//! libzstd's own frames at the levels and parameters a writer picks, over
//! frames of every table mode written block by block, and over every framing
//! a file takes. The state a checkpoint carries is held to the frame
//! builder's, which knows it by construction.

#[allow(dead_code)]
mod frame;
mod support;

use std::num::NonZeroU64;

use pgdt_zstd_seek::{Checkpoint, Forward, Index, Magic, Spacing, Start, Table, spacing};
use support::{
    check_pallets, check_resumes, check_resumes_keeping, noise, pass, reference, run_keeping,
    sized, skippable, streamed, text,
};

/// libzstd's streamed frames — `pg_dump`'s shape — at levels 1, 3 and 19,
/// with and without a checksum, and `long`'s 128 MiB window: a pass is the
/// plaintext and places a checkpoint at each multiple of the spacing, every
/// pallet decodes alone, and a pass resumed at any checkpoint builds the index
/// the whole pass built.
#[test]
fn libzstd_s_streamed_frames_are_indexed_and_every_pallet_decodes_alone() {
    let plaintext = text(3_000_000, 1);
    for (level, long) in [(1, false), (3, false), (19, false), (3, true)] {
        for checksum in [false, true] {
            let file = streamed(&plaintext, level, checksum, long);
            assert!(reference(&file) == plaintext);
            let whole = pass(&file, 400_000, file.len(), 1 << 20).unwrap();
            assert!(whole.plaintext == plaintext, "level {level}, long {long}");
            let placed = whole.index.checkpoints().len();
            assert_eq!(placed as u64, 3_000_000u64.div_ceil(400_000), "level {level}, long {long}");
            assert!(
                whole.index.checkpoints()[1..]
                    .iter()
                    .all(|c| matches!(c.start, Start::Block { .. }))
            );
            assert_eq!(whole.index.frame_count(), 1);
            check_pallets(&file, &whole, 9_000);
            check_resumes(&file, &whole);
        }
    }
}

/// The index is the file's and the spacing's alone: the same however the
/// pass's input and output are cut, down to a byte at a time.
#[test]
fn a_pass_builds_one_index_however_it_is_fed() {
    let plaintext = text(600_000, 2);
    let file = streamed(&plaintext, 3, true, false);
    let whole = pass(&file, 100_000, file.len(), 1 << 20).unwrap();
    assert_eq!(whole.plaintext, plaintext);
    for (input, output) in [(1, 1), (3, 7), (7, 13), (131_075, 4096), (4, 1 << 20)] {
        let cut = pass(&file, 100_000, input, output).unwrap();
        assert_eq!(cut.index, whole.index, "fed {input}, room {output}");
        assert!(cut.windows == whole.windows);
        assert!(cut.plaintext == plaintext);
    }
    check_pallets(&file, &whole, 1);
}

/// A checkpoint inside a frame carries the frame's last window of plaintext
/// after its entropy, and the history is what its decode reads: the same
/// pallet handed zeros for its history fails its CRC-32 or its decode.
#[test]
fn a_block_checkpoint_carries_its_window_and_needs_it() {
    let plaintext = text(2_000_000, 3);
    let file = streamed(&plaintext, 3, false, false);
    let whole = pass(&file, 300_000, file.len(), 1 << 20).unwrap();
    let mut misread = 0;
    for pallet in 1..whole.index.pallet_count() {
        let task = whole.index.pallet(pallet).unwrap();
        let Start::Block { descriptor, entropy, history, .. } = task.checkpoint().start else {
            panic!("a checkpoint inside the frame");
        };
        assert_eq!(
            (descriptor.window, history),
            (2 << 20, task.checkpoint().plaintext.min(2 << 20) as u32)
        );
        let start = task.checkpoint().plaintext as usize;
        let window = &whole.windows[pallet];
        assert!(window[usize::from(entropy)..] == plaintext[start - history as usize..start]);
        let mut zeroed = window.clone();
        zeroed[usize::from(entropy)..].fill(0);
        let range = task.compressed_range();
        let mut out =
            vec![0u8; (task.plaintext_range().end - task.plaintext_range().start) as usize];
        if task.decode(&zeroed, &file[range.start as usize..range.end as usize], &mut out).is_err()
        {
            misread += 1;
        }
    }
    assert!(misread > 0, "no pallet reached into its window");
}

/// Frames written block by block in every table mode — each repeat of a
/// described, a predefined and an RLE table, every literals mode, the repeat
/// offsets under every code — checkpointed at every block boundary whose
/// resume is settled: each checkpoint carries exactly the state the builder
/// recorded there, and every pallet decodes alone. A boundary is passed over
/// only where its state holds an RLE table the block after it leaves
/// unsettled.
#[test]
fn the_state_at_every_boundary_is_the_frame_s_own() {
    let (mut placed_holding_rle, mut passed_over) = (0, 0);
    for seed in 0..60 {
        let (file, boundaries) = random_frame(seed);
        let whole = pass(&file, 1, file.len(), 1 << 20).unwrap();
        assert!(whole.plaintext == reference(&file), "seed {seed}");
        let checkpoints = whole.index.checkpoints();
        for (i, boundary) in boundaries.iter().enumerate().skip(1) {
            let holds_rle = [
                &boundary.entropy.literal_lengths,
                &boundary.entropy.offsets,
                &boundary.entropy.match_lengths,
            ]
            .iter()
            .any(|t| matches!(t, Table::Rle(_)));
            let placed = checkpoints.iter().position(|c| c.offset == boundary.at as u64);
            let grew = boundary.plaintext > boundaries[i - 1].plaintext;
            match placed {
                Some(at) => {
                    let carried = checkpoints[at].entropy(&whole.windows[at]);
                    assert_eq!(carried.as_ref(), Some(&boundary.entropy), "seed {seed}, block {i}");
                    placed_holding_rle += usize::from(holds_rle);
                }
                None if grew => {
                    assert!(holds_rle, "seed {seed}: block {i} passed over holding no RLE table");
                    passed_over += 1;
                }
                None => {}
            }
        }
        check_pallets(&file, &whole, 97);
        check_resumes(&file, &whole);
    }
    assert!(placed_holding_rle > 0 && passed_over > 0, "{placed_holding_rle} {passed_over}");
}

/// A frame of random blocks in random modes, as `tests/resume.rs` writes them.
fn random_frame(seed: u64) -> (Vec<u8>, Vec<frame::Boundary>) {
    use frame::{Builder, Literals, Mode};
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
                    _ => Literals::Compressed(frame::huffman::Huffman::new(
                        &(b'a'..=b'h').map(|s| (s, 1)).collect::<Vec<_>>(),
                    )),
                };
                huffman |= matches!(literals, Literals::Compressed(_));
                let dists = [
                    || frame::fse::Dist::new(5, &[4, 4, 4, 4, 4, 4, 4, 3, -1]),
                    || frame::fse::Dist::new(5, &[3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 2]),
                    || {
                        let mut norm = vec![2i16; 32];
                        norm[0] = 1;
                        norm[1] = 1;
                        norm.extend_from_slice(&[0, 0, 1, 0, 0, 0, 1]);
                        frame::fse::Dist::new(6, &norm)
                    },
                ];
                let modes: [Mode; 3] = std::array::from_fn(|t| match b.rng.below(4) {
                    0 => Mode::Predefined,
                    1 => Mode::Rle,
                    2 => Mode::Compressed(dists[t]()),
                    _ if described[t] => Mode::Repeat,
                    _ => Mode::Predefined,
                });
                let count = b.rng.below(40) as usize;
                if count > 0 {
                    described = [true; 3];
                }
                b.compressed_block(literals, count, modes);
            }
        }
    }
    b.finish()
}

/// Frames of every shape in one file: skippable frames before, between and
/// after, a frame stating its size, an empty one, one of stored blocks and
/// one carrying a checksum. Frames shorter than the spacing coalesce into
/// pallets, a frame's start being a checkpoint only where the spacing owes
/// one, before the skippable frames ahead of it.
#[test]
fn concatenated_frames_of_every_shape_are_one_index() {
    let parts = [text(900_000, 4), text(150_000, 5), noise(300_000, 6), text(700_000, 7)];
    let mut file = skippable(0, 10);
    file.extend(streamed(&parts[0], 3, false, false));
    file.extend(sized(&parts[1], 5, true));
    file.extend(skippable(15, 0));
    file.extend(streamed(&parts[2], 1, false, false));
    file.extend(skippable(3, 33));
    file.extend(sized(&[], 3, false));
    file.extend(streamed(&parts[3], 19, true, false));
    file.extend(skippable(7, 5));
    let plaintext = parts.concat();
    assert!(reference(&file) == plaintext);
    let whole = pass(&file, 200_000, file.len(), 1 << 20).unwrap();
    assert!(whole.plaintext == plaintext);
    assert_eq!(whole.index.frame_count(), 5);
    check_pallets(&file, &whole, 4_099);
    check_resumes(&file, &whole);

    // A frame of one block, then one whose start the spacing owes a
    // checkpoint: it begins at the skippable frame before it.
    let mut file = streamed(&text(100_000, 9), 3, false, false);
    let skipped = file.len() as u64;
    file.extend(skippable(2, 20));
    file.extend(streamed(&text(100_000, 10), 3, false, false));
    let whole = pass(&file, 50_000, file.len(), 1 << 20).unwrap();
    let frame = whole.index.checkpoints().iter().find(|c| c.start == Start::Frame && c.offset > 0);
    assert_eq!(frame.map(|c| (c.offset, c.plaintext)), Some((skipped, 100_000)));
    let magic: [u8; 4] = file[skipped as usize..][..4].try_into().unwrap();
    assert_eq!(Magic::of(magic), Some(Magic::Skippable));
    check_pallets(&file, &whole, 4_099);
}

/// The checkpoint spacing is twelve windows where that is past the caller's,
/// and the parcel spacing the caller's always: `pg_dump`'s default 2 MiB window
/// keeps one 24 MiB spacing, and `long`'s 128 MiB window makes 1.5 GiB pallets
/// of 24 MiB parcels.
#[test]
fn the_checkpoint_spacing_is_twelve_windows_where_that_is_larger() {
    let base = NonZeroU64::new(24 << 20).unwrap();
    assert_eq!(spacing(base, 2 << 20), Spacing::uniform(base));
    let long = spacing(base, 128 << 20);
    assert_eq!((long.parcel, long.checkpoint.get()), (base, 1536 << 20));
    assert_eq!(spacing(base, 0), Spacing::uniform(base));
}

/// **Two lengths make one index of each**: a pass placing parcels at one
/// spacing and checkpoints at a wider one places the checkpoints, and keeps the
/// windows, a pass at the wider alone does, and the parcel starts, each with its
/// CRC-32, a pass at the narrower alone places as checkpoints; every pallet
/// decodes alone through its parcels, and a pass resumed at any checkpoint
/// builds the same index, over a frame of `long`'s window and over frames whose
/// starts the narrower spacing alone owes.
#[test]
fn parcels_at_one_spacing_lie_inside_pallets_at_a_wider_one() {
    let (narrow, wide) = (100_000, 400_000);
    let two = Spacing {
        parcel: NonZeroU64::new(narrow).unwrap(),
        checkpoint: NonZeroU64::new(wide).unwrap(),
    };
    let framed: Vec<u8> =
        (0..6u64).flat_map(|k| streamed(&text(250_000, 20 + k), 3, false, false)).collect();
    for file in [streamed(&text(3_000_000, 11), 3, true, true), framed] {
        let both = support::pass_spaced(&file, two, file.len(), 1 << 20).unwrap();
        let checkpoints = pass(&file, wide, file.len(), 1 << 20).unwrap();
        let parcels = pass(&file, narrow, file.len(), 1 << 20).unwrap();
        assert!(both.plaintext == checkpoints.plaintext);
        assert_eq!(both.index.spacing(), two);
        assert_eq!(both.index.checkpoints(), checkpoints.index.checkpoints());
        assert!(both.windows == checkpoints.windows, "the windows a wider pass keeps");
        let places: Vec<_> =
            parcels.index.checkpoints().iter().map(|c| (c.plaintext, c.offset)).collect();
        let starts: Vec<_> =
            both.index.parcel_starts().iter().map(|s| (s.plaintext, s.offset)).collect();
        assert_eq!(starts, places, "a parcel start where the narrower pass places a checkpoint");
        assert_eq!(both.index.parcel_starts(), parcels.index.parcel_starts(), "and its CRC-32");
        assert!(both.index.parcel_starts().len() > 2 * both.index.pallet_count());
        check_pallets(&file, &both, 9_000);
        check_resumes(&file, &both);
    }

    // The budget thins the wider spacing alone: a checkpoint withdrawn inside
    // one frame stays the parcel start it was, every other parcel start as it was.
    let file = streamed(&text(3_000_000, 11), 3, true, true);
    let both = support::pass_spaced(&file, two, file.len(), 1 << 20).unwrap();
    let keep = |c: &Checkpoint| (c.plaintext / wide).is_multiple_of(2);
    let begun = Forward::new(two);
    let snapshots = vec![begun.index()];
    let kept =
        run_keeping(&keep, begun, &file, vec![Vec::new()], snapshots, Vec::new(), 70_000, 9_000)
            .unwrap();
    let expected: Vec<_> = both.index.checkpoints().iter().copied().filter(|c| keep(c)).collect();
    assert!(expected.len() > 2 && expected.len() < both.index.checkpoints().len());
    assert_eq!(kept.index.checkpoints(), &expected[..]);
    assert_eq!(kept.index.parcel_starts(), both.index.parcel_starts());
    check_pallets(&file, &kept, 9_000);
    check_resumes_keeping(&keep, &file, &kept);
}

/// An index read back through its parts is the one the pass built.
#[test]
fn an_index_survives_its_parts() {
    let plaintext = text(1_000_000, 8);
    let file = streamed(&plaintext, 3, false, false);
    let whole = pass(&file, 200_000, file.len(), 1 << 20).unwrap();
    let index = &whole.index;
    let rebuilt = Index::from_parts(
        index.spacing(),
        index.checkpoints().to_vec(),
        index.parcel_starts().to_vec(),
        index.frame_count(),
        index.largest_window(),
        index.end(),
    )
    .unwrap();
    assert_eq!(&rebuilt, index);
    assert_eq!(index.largest_window(), Some(2 << 20));
}

/// **A checkpoint withdrawn stays a parcel start**: the pallet before runs on
/// past it, a parcel's CRC-32 on each side, the next checkpoint is the one the
/// whole pass places after it, and a pass resumed anywhere, withdrawing by the
/// same rule, builds the same index.
#[test]
fn a_withdrawn_checkpoint_leaves_its_pallet_running_on() {
    const SPACING: u64 = 100_000;
    let file =
        [streamed(&text(900_000, 5), 3, true, false), sized(&text(900_000, 6), 1, false)].concat();
    let whole = pass(&file, SPACING, file.len(), 1 << 20).unwrap();
    // Two in a row, frames' starts among them.
    let keep = |c: &Checkpoint| (c.plaintext / SPACING).is_multiple_of(3);
    let begun = Forward::new(Spacing::uniform(NonZeroU64::new(SPACING).unwrap()));
    let snapshots = vec![begun.index()];
    let kept =
        run_keeping(&keep, begun, &file, vec![Vec::new()], snapshots, Vec::new(), 70_000, 9_000)
            .unwrap();
    let at = |index: &Index| index.checkpoints().iter().map(|c| c.plaintext).collect::<Vec<_>>();
    let expected: Vec<u64> =
        whole.index.checkpoints().iter().filter(|c| keep(c)).map(|c| c.plaintext).collect();
    assert!(expected.len() > 4);
    assert_eq!(at(&kept.index), expected);
    assert_eq!(
        kept.index.parcel_starts(),
        whole.index.parcel_starts(),
        "each place a parcel start, kept or withdrawn, checked as the whole pass checks it"
    );
    let pallets: usize = (0..kept.index.pallet_count())
        .map(|u| kept.index.pallet(u).unwrap().parcel_starts().len())
        .sum();
    assert_eq!(pallets, kept.index.parcel_starts().len(), "every parcel start in a pallet");
    assert_eq!(kept.index.frame_count(), whole.index.frame_count());
    assert!(kept.plaintext == whole.plaintext);
    check_pallets(&file, &kept, 9_000);
    check_resumes_keeping(&keep, &file, &kept);
}
