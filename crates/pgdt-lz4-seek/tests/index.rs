//! The forward pass, the pallets its index makes and a pass resumed from it,
//! each held to the plaintext and to `lz4_flex`'s whole-stream read, over
//! every descriptor a header states and every framing a file takes.

mod support;

use std::num::NonZeroU64;

use lz4_flex::frame::{BlockMode, BlockSize, FrameInfo};
use pgdt_lz4_seek::{Checkpoint, Descriptor, Error, Forward, Index, LEGACY_BLOCK, Magic, Start};
use support::{
    check_pallets, check_resumes, check_resumes_keeping, frame, legacy, noise, pass, pg_dump_info,
    reference, run_keeping, skippable, text,
};

/// Every descriptor a header can state: each block size, linked and
/// independent blocks, with and without block checksums, a content checksum
/// and a stated size. A pass is the plaintext and places checkpoints, every
/// pallet decodes alone, and a pass resumed at any checkpoint builds the index
/// the whole pass built.
#[test]
fn every_descriptor_is_indexed_and_every_pallet_decodes_alone() {
    let plaintext = text(700_000, 1);
    let sizes = [BlockSize::Max64KB, BlockSize::Max256KB, BlockSize::Max1MB, BlockSize::Max4MB];
    for (case, size) in sizes.into_iter().enumerate() {
        for mode in [BlockMode::Linked, BlockMode::Independent] {
            for flags in 0..8u8 {
                let info = FrameInfo::new()
                    .block_size(size)
                    .block_mode(mode)
                    .block_checksums(flags & 1 != 0)
                    .content_checksum(flags & 2 != 0)
                    .content_size((flags & 4 != 0).then_some(plaintext.len() as u64));
                let file = frame(&plaintext, info);
                assert!(reference(&file) == plaintext);
                let whole = pass(&file, 50_000, file.len(), 1 << 20).unwrap();
                assert!(whole.plaintext == plaintext, "{case} {mode:?} {flags}");
                let placed = whole.index.checkpoints().len();
                let blocks = plaintext.len().div_ceil(64 << 10 << (2 * case));
                assert_eq!(placed, blocks.min(plaintext.len().div_ceil(50_000)), "{case} {mode:?}");
                check_pallets(&file, &whole, 9_000);
                check_resumes(&file, &whole);
            }
        }
    }
}

/// The index is the file's and the spacing's alone: the same however the
/// pass's input and output are cut, down to a byte at a time.
#[test]
fn a_pass_builds_one_index_however_it_is_fed() {
    let plaintext = text(300_000, 2);
    let info = pg_dump_info().block_checksums(true).content_checksum(true);
    let file = frame(&plaintext, info);
    let whole = pass(&file, 40_000, file.len(), 1 << 20).unwrap();
    assert_eq!(whole.plaintext, plaintext);
    for (input, output) in [(1, 1), (3, 7), (7, 13), (65_539, 4096), (4, 1 << 20)] {
        let cut = pass(&file, 40_000, input, output).unwrap();
        assert_eq!(cut.index, whole.index, "fed {input}, room {output}");
        assert_eq!(cut.windows, whole.windows);
        assert!(cut.plaintext == plaintext);
    }
    check_pallets(&file, &whole, 1);
}

/// A linked block's checkpoint carries its frame's last 64 KiB, and the
/// window is what its decode reads: some pallet handed a window of zeros fails
/// its CRC-32 or its decode.
#[test]
fn a_linked_block_needs_its_window() {
    let plaintext = text(600_000, 3);
    let file = frame(&plaintext, pg_dump_info());
    let whole = pass(&file, 100_000, file.len(), 1 << 20).unwrap();
    let mut misread = 0;
    for pallet in 1..whole.index.pallet_count() {
        let task = whole.index.pallet(pallet).unwrap();
        assert!(matches!(task.checkpoint().start, Start::Block { window: 65_536, .. }));
        let start = task.checkpoint().plaintext as usize;
        assert_eq!(whole.windows[pallet], plaintext[start - 65_536..start]);
        let range = task.compressed_range();
        let mut out =
            vec![0u8; (task.plaintext_range().end - task.plaintext_range().start) as usize];
        let zeros = vec![0u8; 65_536];
        if task.decode(&zeros, &file[range.start as usize..range.end as usize], &mut out).is_err() {
            misread += 1;
        }
    }
    assert!(misread > 0, "no pallet reached into its window");
}

/// Frames of every kind in one file: skippable frames before, between and
/// after, a legacy frame ended by the next frame's magic and one ended by a
/// skippable frame's, an empty frame, independent and linked blocks. Frames
/// shorter than the spacing coalesce into pallets, a frame's start being a
/// checkpoint only where the spacing owes one, before the skippable frames
/// ahead of it.
#[test]
fn concatenated_frames_of_every_kind_are_one_index() {
    let parts = [text(9_000_000, 4), text(150_000, 5), noise(80_000, 6), text(200_000, 7)];
    let mut file = skippable(0, 10);
    file.extend(legacy(&parts[0]));
    file.extend(frame(&parts[1], pg_dump_info().content_checksum(true)));
    file.extend(skippable(15, 0));
    file.extend(legacy(&parts[2]));
    file.extend(skippable(3, 33));
    file.extend(frame(&[], pg_dump_info()));
    let independent = FrameInfo::new().block_mode(BlockMode::Independent).block_checksums(true);
    file.extend(frame(&parts[3], independent));
    file.extend(skippable(7, 5));
    let plaintext = parts.concat();
    let whole = pass(&file, 60_000, file.len(), 1 << 20).unwrap();
    assert!(whole.plaintext == plaintext);
    let checkpoints = whole.index.checkpoints();
    let second_block = checkpoints.iter().find(|c| c.plaintext == u64::from(LEGACY_BLOCK)).unwrap();
    assert!(
        matches!(second_block.start, Start::Block { descriptor, window: 0, .. } if descriptor.legacy),
        "a legacy block is a checkpoint with no window"
    );
    let before_skippable = checkpoints[1..].iter().filter(|c| c.start == Start::Frame).any(|c| {
        let magic: [u8; 4] = file[c.offset as usize..][..4].try_into().unwrap();
        Magic::of(magic) == Some(Magic::Skippable)
    });
    assert!(before_skippable, "a frame's checkpoint is where the skippable frames before it begin");
    assert_eq!(whole.index.end().unwrap().compressed, file.len() as u64);
    assert_eq!(whole.index.frame_count(), 5, "two legacy, three framed, no skippable");
    assert_eq!(whole.index.largest_descriptor(), Some(Descriptor::LEGACY), "a legacy frame's");
    check_pallets(&file, &whole, 50_000);
    check_resumes(&file, &whole);

    // A pallet of parcels across every framing — a legacy frame's block, the
    // frame its magic ends, skippable frames, an empty frame — each withdrawal
    // owing the next checkpoint at the first place carrying no window, so a
    // parcel of no plaintext among them: a decode stops at each parcel start,
    // wherever it lies.
    let keep = |c: &Checkpoint| c.plaintext == 0 || c.plaintext >= 9_200_000;
    let begun = Forward::new(NonZeroU64::new(60_000).unwrap());
    let snapshots = vec![begun.index()];
    let kept =
        run_keeping(&keep, begun, &file, vec![Vec::new()], snapshots, Vec::new(), 70_000, 9_000)
            .unwrap();
    assert!(kept.index.pallet_count() < whole.index.pallet_count());
    let starts = kept.index.parcel_starts();
    assert!(starts.windows(2).any(|s| s[0].plaintext == s[1].plaintext), "an empty parcel");
    check_pallets(&file, &kept, 50_000);

    let mut small = Vec::new();
    let mut plaintext = Vec::new();
    for i in 0..40 {
        let part = text(10_000 + i * 100, 100 + i as u64);
        if i % 5 == 0 {
            small.extend(skippable(1, i));
        }
        small.extend(frame(&part, pg_dump_info()));
        plaintext.extend(part);
    }
    let coalesced = pass(&small, 64 << 10, small.len(), 1 << 20).unwrap();
    assert!(coalesced.plaintext == plaintext);
    let checkpoints = coalesced.index.checkpoints();
    assert!(checkpoints.iter().all(|c| c.start == Start::Frame));
    assert!(checkpoints.len() < 10, "frames coalesce into pallets of the spacing");
    assert_eq!(coalesced.index.frame_count(), 40);
    check_pallets(&small, &coalesced, 4096);
    check_resumes(&small, &coalesced);
}

/// The index states the largest descriptor of the frames it counts, by what
/// a decode of each holds: an interrupted pass's of the frames before its
/// last checkpoint, so a pass resumed there keeps what an uninterrupted one
/// does, and a complete one's of every frame, wherever it lies.
#[test]
fn the_index_states_the_largest_frame_it_counts() {
    let mut file = frame(&text(200_000, 20), pg_dump_info());
    file.extend(frame(&text(300_000, 21), pg_dump_info().block_size(BlockSize::Max4MB)));
    file.extend(frame(&text(200_000, 22), pg_dump_info()));
    let whole = pass(&file, 50_000, file.len(), 1 << 20).unwrap();
    let block_max = |index: &Index| index.largest_descriptor().map(|d| d.block_max);
    assert_eq!(block_max(&whole.index), Some(4 << 20));
    let mut seen = Vec::new();
    for (at, snapshot) in whole.snapshots.iter().enumerate() {
        let expected = match snapshot.frame_count() {
            0 => None,
            1 => Some(64 << 10),
            _ => Some(4 << 20),
        };
        assert_eq!(block_max(snapshot), expected, "the index answered at checkpoint {at}");
        seen.push(snapshot.frame_count().min(2));
    }
    seen.dedup();
    assert_eq!(seen, [0, 1, 2], "a pass interrupted before, in and after the larger frame");
    check_resumes(&file, &whole);

    let file = frame(&text(200_000, 23), pg_dump_info());
    let whole = pass(&file, 50_000, file.len(), 1 << 20).unwrap();
    assert_eq!(block_max(&whole.index), Some(64 << 10), "pg_dump's alone");
}

/// A legacy frame ending at the file's end closes the file, as a frame's end
/// mark does; any other frame ending there is a truncation.
#[test]
fn only_a_legacy_frame_ends_with_the_file() {
    let plaintext = text(100_000, 8);
    let file = legacy(&plaintext);
    let whole = pass(&file, 10_000, file.len(), 1 << 20).unwrap();
    assert!(whole.plaintext == plaintext);
    check_pallets(&file, &whole, 1000);

    let file = frame(&plaintext, pg_dump_info());
    let cut = &file[..file.len() - 4];
    assert_eq!(
        pass(cut, 10_000, cut.len(), 1 << 20).unwrap_err(),
        Error::Truncated { offset: cut.len() as u64 }
    );
    assert_eq!(pass(&[], 10_000, 1, 1).unwrap_err(), Error::Truncated { offset: 0 });
    let only_skippable = skippable(0, 4);
    assert_eq!(
        pass(&only_skippable, 10_000, 100, 100).unwrap_err(),
        Error::Truncated { offset: 12 }
    );
}

/// Every framing fed a byte at a time, so each piece — a magic read again
/// after a legacy frame, a skippable frame's length, a header, a block and
/// its checksum, an end mark and a content checksum — is gathered across
/// calls: the index of the whole file fed at once.
#[test]
fn every_framing_fed_a_byte_at_a_time_builds_one_index() {
    let mut file = skippable(2, 3);
    file.extend(legacy(&text(30_000, 13)));
    file.extend(skippable(4, 1));
    file.extend(legacy(&text(20_000, 14)));
    let checked = pg_dump_info().block_checksums(true).content_checksum(true);
    file.extend(frame(&text(90_000, 15), checked.content_size(Some(90_000))));
    file.extend(legacy(&text(10_000, 16)));
    let whole = pass(&file, 20_000, file.len(), 1 << 20).unwrap();
    for (input, output) in [(1, 1), (2, 5), (5, 2)] {
        let cut = pass(&file, 20_000, input, output).unwrap();
        assert_eq!(cut.index, whole.index, "fed {input}, room {output}");
        assert!(cut.plaintext == whole.plaintext);
    }
    check_pallets(&file, &whole, 1);
    check_resumes(&file, &whole);
}

/// **A checkpoint withdrawn stays a parcel start**: the pallet before runs on
/// past it, a parcel's CRC-32 on each side, the next checkpoint is the one the
/// whole pass places after it, and a pass resumed anywhere, withdrawing by the
/// same rule, builds the same index.
#[test]
fn a_withdrawn_checkpoint_leaves_its_pallet_running_on() {
    const SPACING: u64 = 100_000;
    let file = [frame(&text(900_000, 5), pg_dump_info()), frame(&text(900_000, 6), pg_dump_info())]
        .concat();
    let whole = pass(&file, SPACING, file.len(), 1 << 20).unwrap();
    // Two in a row, frames' starts among them.
    let keep = |c: &Checkpoint| (c.plaintext / SPACING).is_multiple_of(3);
    let begun = Forward::new(NonZeroU64::new(SPACING).unwrap());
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
