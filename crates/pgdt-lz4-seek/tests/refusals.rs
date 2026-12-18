//! What a pass and a pallet decode refuse: every check a writer left, a
//! parcel's CRC-32, a frame naming a dictionary, a file that is not lz4, and a
//! pallet that ends, or meets a parcel start, elsewhere than its index says.

mod support;

use std::num::NonZeroU64;

use lz4_flex::frame::{BlockMode, BlockSize, FrameInfo};
use pgdt_lz4_seek::{Checkpoint, Error, Forward, Index, ParcelStart, Start};
use support::{
    Pass, by_parcel, check_pallets, frame, header, noise, pass, pg_dump_info, run_keeping, text,
};

/// Independent stored blocks of noise: a byte flipped in one changes its
/// plaintext and nothing else.
fn stored(checks: u8) -> (Vec<u8>, Vec<u8>) {
    let plaintext = noise(300_000, 9);
    let info = FrameInfo::new()
        .block_size(BlockSize::Max64KB)
        .block_mode(BlockMode::Independent)
        .block_checksums(checks & 1 != 0)
        .content_checksum(checks & 2 != 0);
    let file = frame(&plaintext, info);
    (plaintext, file)
}

/// Flip the stored byte 100 bytes into the block holding plaintext offset
/// `plaintext`, in a frame of 64 KiB stored blocks behind a seven-byte
/// header, `block_checksums` saying whether each block carries a checksum.
fn flip(file: &mut [u8], plaintext: usize, block_checksums: bool) -> usize {
    let block = plaintext / (64 << 10);
    let at = 7 + block * (4 + (64 << 10) + if block_checksums { 4 } else { 0 }) + 4 + 100;
    file[at] ^= 0x40;
    at
}

/// A block's checksum and a frame's content checksum are compared as the
/// pass reads them, naming where.
#[test]
fn a_check_the_writer_left_is_compared() {
    let (_, mut file) = stored(1);
    let at = flip(&mut file, 70_000, true);
    match pass(&file, 50_000, file.len(), 1 << 20).unwrap_err() {
        Error::BlockCheck { offset, .. } => assert_eq!(offset, (at - 100 - 4) as u64),
        other => panic!("{other:?}"),
    }

    let (_, mut file) = stored(2);
    flip(&mut file, 70_000, false);
    match pass(&file, 50_000, file.len(), 1 << 20).unwrap_err() {
        Error::ContentCheck { offset, .. } => assert_eq!(offset, file.len() as u64 - 4),
        other => panic!("{other:?}"),
    }
}

/// A frame stating a size it does not hold is refused at its end mark.
#[test]
fn a_frame_holding_other_than_its_stated_size_is_refused() {
    let plaintext = text(100_000, 10);
    let file = frame(&plaintext, pg_dump_info());
    let mut lying = header(0b0100_1000, 0x40, Some(plaintext.len() as u64 + 1), None);
    lying.extend(&file[7..]);
    assert_eq!(
        pass(&lying, 50_000, lying.len(), 1 << 20).unwrap_err(),
        Error::ContentSize {
            offset: lying.len() as u64 - 4,
            stated: plaintext.len() as u64 + 1,
            decoded: plaintext.len() as u64,
        }
    );
}

/// A pallet decode compares the CRC-32 its pass recorded, so a byte changed
/// since the pass is refused though the file carries no check of its own.
#[test]
fn a_pallet_changed_since_its_pass_fails_its_crc() {
    let (_, file) = stored(0);
    let whole = pass(&file, 50_000, file.len(), 1 << 20).unwrap();
    check_pallets(&file, &whole, 7_000);
    let mut changed = file.clone();
    flip(&mut changed, 140_000, false);
    let pallet = whole.index.pallet_at(140_000).unwrap();
    let task = whole.index.pallet(pallet).unwrap();
    let range = task.compressed_range();
    let mut out = vec![0u8; (task.plaintext_range().end - task.plaintext_range().start) as usize];
    match task.decode(
        &whole.windows[pallet],
        &changed[range.start as usize..range.end as usize],
        &mut out,
    ) {
        Err(Error::PalletCheck { plaintext, .. }) => {
            assert_eq!(plaintext, task.plaintext_range().start)
        }
        other => panic!("{other:?}"),
    }
}

/// `file`'s pass at a spacing of 50,000, keeping a checkpoint at its start
/// and none before plaintext 260,000: its first pallet holds four parcels.
fn in_parcels(file: &[u8]) -> Pass {
    let keep = |c: &Checkpoint| c.plaintext == 0 || c.plaintext >= 260_000;
    let begun = Forward::new(NonZeroU64::new(50_000).unwrap());
    let snapshots = vec![begun.index()];
    run_keeping(&keep, begun, file, vec![Vec::new()], snapshots, Vec::new(), 1 << 16, 1 << 16)
        .unwrap()
}

/// **Each parcel of a pallet is checked as it ends**: a byte changed in one
/// parcel is refused at that parcel's start, the parcels before it passed —
/// decoded a parcel at a time, each handed out checked and the changed one
/// never — and a pallet of several parcels decodes as the file's whole pass
/// did.
#[test]
fn a_parcel_changed_since_its_pass_fails_its_own_crc() {
    let (_, file) = stored(0);
    let kept = in_parcels(&file);
    let parcel_starts: Vec<u64> =
        kept.index.pallet(0).unwrap().parcel_starts().iter().map(|s| s.plaintext).collect();
    assert_eq!(parcel_starts, [0, 65_536, 131_072, 196_608]);
    check_pallets(&file, &kept, 7_000);
    let mut changed = file.clone();
    flip(&mut changed, 140_000, false);
    let task = kept.index.pallet(0).unwrap();
    let range = task.compressed_range();
    let mut out = vec![0u8; (task.plaintext_range().end - task.plaintext_range().start) as usize];
    let compressed = &changed[range.start as usize..range.end as usize];
    match task.decode(&[], compressed, &mut out) {
        Err(Error::PalletCheck { plaintext, .. }) => assert_eq!(plaintext, 131_072),
        other => panic!("{other:?}"),
    }
    let (parcels, refused) = by_parcel(&task, &[], compressed);
    assert!(parcels.concat() == kept.plaintext[..131_072], "the parcels before it");
    assert!(matches!(refused, Some(Error::PalletCheck { plaintext: 131_072, .. })), "{refused:?}");
}

/// A pallet that does not meet a parcel start where its index places it is
/// refused, as one that ends elsewhere is: at the parcel start's plaintext,
/// where its parcel's decode stops.
#[test]
fn a_parcel_start_the_decode_does_not_meet_is_refused() {
    let (_, file) = stored(0);
    let kept = in_parcels(&file);
    let index = &kept.index;
    let mut parcel_starts: Vec<ParcelStart> = index.parcel_starts().to_vec();
    parcel_starts[2].offset += 1;
    let moved = Index::from_parts(
        index.spacing(),
        index.checkpoints().to_vec(),
        parcel_starts,
        index.frame_count(),
        index.largest_descriptor(),
        index.end(),
    )
    .unwrap();
    let task = moved.pallet(0).unwrap();
    let range = task.compressed_range();
    let mut out = vec![0u8; (task.plaintext_range().end - task.plaintext_range().start) as usize];
    match task.decode(&[], &file[range.start as usize..range.end as usize], &mut out) {
        Err(Error::IndexMismatch { plaintext, .. }) => assert_eq!(plaintext, 131_072),
        other => panic!("{other:?}"),
    }
}

/// A frame naming a dictionary is refused where the pass reaches it, with
/// the dictionary's ID.
#[test]
fn a_frame_naming_a_dictionary_is_refused() {
    let mut file = frame(&text(20_000, 11), pg_dump_info());
    let at = file.len() as u64;
    file.extend(header(0b0110_0001, 0x40, None, Some(0x0BAD_D1C7)));
    file.extend(0u32.to_le_bytes());
    assert_eq!(
        pass(&file, 50_000, file.len(), 1 << 20).unwrap_err(),
        Error::Dictionary { offset: at, id: 0x0BAD_D1C7 }
    );
}

/// A file that is not lz4 is refused at its first byte, and one carrying
/// something after its last frame where that begins.
#[test]
fn what_is_not_a_frame_is_refused() {
    let plain = b"--\n-- PostgreSQL database dump\n--\n".to_vec();
    assert_eq!(pass(&plain, 50_000, 100, 100).unwrap_err(), Error::NotLz4 { offset: 0 });
    let mut trailing = frame(&text(1000, 12), pg_dump_info());
    let at = trailing.len() as u64;
    trailing.extend(&plain);
    assert_eq!(pass(&trailing, 50_000, 100, 100).unwrap_err(), Error::NotLz4 { offset: at });
}

/// A pallet ending elsewhere than its index says is refused, and a pallet fed
/// short of its end is truncated.
#[test]
fn a_pallet_disagreeing_with_its_index_is_refused() {
    let (_, file) = stored(0);
    let whole = pass(&file, 50_000, file.len(), 1 << 20).unwrap();
    let mut moved: Vec<Checkpoint> = whole.index.checkpoints().to_vec();
    assert!(matches!(moved[2].start, Start::Block { window: 0, .. }));
    moved[2].plaintext += 1;
    let mut starts: Vec<ParcelStart> = whole.index.parcel_starts().to_vec();
    starts[2].plaintext += 1;
    let (largest, spacing) = (whole.index.largest_descriptor(), NonZeroU64::new(50_000).unwrap());
    let index = Index::from_parts(spacing, moved, starts, 1, largest, whole.index.end()).unwrap();
    let task = index.pallet(1).unwrap();
    let range = task.compressed_range();
    let mut out = vec![0u8; (task.plaintext_range().end - task.plaintext_range().start) as usize];
    let compressed = &file[range.start as usize..range.end as usize];
    match task.decode(&[], compressed, &mut out) {
        Err(Error::IndexMismatch { .. }) => {}
        other => panic!("{other:?}"),
    }
    let task = whole.index.pallet(1).unwrap();
    let range = task.compressed_range();
    let short = &file[range.start as usize..range.end as usize - 1];
    let mut out = vec![0u8; (task.plaintext_range().end - task.plaintext_range().start) as usize];
    assert_eq!(task.decode(&[], short, &mut out), Err(Error::Truncated { offset: range.end - 1 }));
}
