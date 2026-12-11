use std::num::NonZeroU64;

use super::{FOOTER_LEN, Footer, SEEKABLE_MAGIC, SeekTable, TABLE_MAGIC};
use crate::error::Error;
use crate::index::Start;

/// A seek table over `entries` (compressed, plaintext, checksum), its frame
/// and footer, as a file's last bytes; `descriptor` its descriptor byte.
fn table(entries: &[(u32, u32, Option<u32>)], descriptor: u8) -> Vec<u8> {
    let mut body = Vec::new();
    for &(compressed, plaintext, checksum) in entries {
        body.extend(compressed.to_le_bytes());
        body.extend(plaintext.to_le_bytes());
        body.extend(checksum.map(u32::to_le_bytes).into_iter().flatten());
    }
    let mut out = TABLE_MAGIC.to_le_bytes().to_vec();
    out.extend(((body.len() + FOOTER_LEN) as u32).to_le_bytes());
    out.extend(body);
    out.extend((entries.len() as u32).to_le_bytes());
    out.push(descriptor);
    out.extend(SEEKABLE_MAGIC.to_le_bytes());
    out
}

/// The table `tail` ends a file `before` bytes of frames long with, read.
fn read(before: u64, tail: &[u8]) -> crate::Result<SeekTable> {
    let file_len = before + tail.len() as u64;
    let footer_bytes = tail[tail.len() - FOOTER_LEN..].try_into().unwrap();
    let footer = Footer::read(footer_bytes, file_len)?.expect("a seekable footer");
    let range = footer.table_range();
    let at = (range.start - before) as usize;
    SeekTable::read(footer, &tail[at..at + (range.end - range.start) as usize])
}

/// A streamed frame's head declaring a window of `1 << log`, `len` bytes of it.
fn frame_head(log: u8, len: usize) -> Vec<u8> {
    let mut head = crate::frame::FRAME_MAGIC.to_le_bytes().to_vec();
    head.extend([0, (log - 10) << 3]);
    head.resize(len, 0);
    head
}

/// A skippable frame's head stating `len` bytes after its own eight.
fn skippable_head(len: u32, take: usize) -> Vec<u8> {
    let mut head = 0x184D_2A50u32.to_le_bytes().to_vec();
    head.extend(len.to_le_bytes());
    head.resize(take, 0);
    head
}

/// A footer not ending in the magic says the file is not seekable; one that
/// does is held to what the format lays out.
#[test]
fn a_footer_is_seekable_only_by_its_magic_and_held_to_the_format() {
    assert_eq!(Footer::read([0; FOOTER_LEN], 1000), Ok(None));
    let tail = table(&[(100, 200, None)], 0);
    let footer = |descriptor: u8, entries: u32, len: u64| {
        let mut bytes = [0u8; FOOTER_LEN];
        bytes[..4].copy_from_slice(&entries.to_le_bytes());
        bytes[4] = descriptor;
        bytes[5..].copy_from_slice(&SEEKABLE_MAGIC.to_le_bytes());
        Footer::read(bytes, len)
    };
    let refused = |reason| Err(Error::SeekTable { reason });
    assert_eq!(footer(0x04, 1, 1000), refused("its descriptor sets a reserved bit"));
    assert_eq!(footer(0, 0x0800_0001, 1 << 40), refused("more entries than the format admits"));
    assert_eq!(footer(0, 1, tail.len() as u64 - 1), refused("a table longer than its file"));
    let unused = footer(0x03, 1, 1000).unwrap().unwrap();
    assert!(!unused.checksums());
    let checked = footer(0x80, 2, 1000).unwrap().unwrap();
    assert_eq!((checked.entries(), checked.table_range()), (2, 1000 - 41..1000 - 9));
}

/// A table is the skippable frame the format names, its length its
/// entries', and its frames end where it begins.
#[test]
fn a_table_is_held_to_its_frame_and_to_the_frames_before_it() {
    let tail = table(&[(100, 200, None), (50, 60, None)], 0);
    let read_back = read(150, &tail).unwrap();
    assert_eq!(read_back.entry_count(), 2);
    assert_eq!(
        (read_back.head(0), read_back.head(1), read_back.head(2)),
        (Some(0..18), Some(100..118), None)
    );
    assert_eq!(
        read(149, &tail),
        Err(Error::SeekTable { reason: "its frames end elsewhere than it begins" })
    );
    let mut magic = tail.clone();
    magic[0] ^= 1;
    assert_eq!(
        read(150, &magic),
        Err(Error::SeekTable { reason: "its frame is not the skippable frame the format names" })
    );
    let mut length = tail.clone();
    length[4] ^= 1;
    assert_eq!(
        read(150, &length),
        Err(Error::SeekTable { reason: "its frame's length is not its entries' and footer's" })
    );
}

/// Frames coalesce into units at the caller's spacing, a unit beginning at
/// the skippable frames before its first frame and the last holding those
/// after its last; each unit's window is its entries, and the charge the
/// widest window any frame declares. No window widens the spacing, as twelve
/// of them widen a pass's (`docs/design/decisions.md`, "D290").
#[test]
fn frames_coalesce_into_units_their_windows_their_entries() {
    let entries = [
        (20, 0, Some(1)),
        (100, 7000, Some(2)),
        (100, 7000, Some(3)),
        (20, 0, Some(4)),
        (100, 7000, Some(5)),
        (100, 0, Some(6)),
        (100, 7000, Some(7)),
        (20, 0, Some(8)),
    ];
    let seek = read(560, &table(&entries, 0x80)).unwrap();
    let (skip, frame) = (skippable_head(12, 18), frame_head(10, 18));
    let heads = [&skip, &frame, &frame, &skip, &frame_head(14, 18), &frame, &frame, &skip];
    let index = seek.index(NonZeroU64::new(12_000).unwrap(), heads).unwrap();
    assert_eq!(index.spacing().get(), 12_000);
    assert_eq!((index.frame_count(), index.largest_window()), (5, Some(1 << 14)));
    let units: Vec<_> =
        index.checkpoints().iter().map(|c| (c.offset, c.plaintext, c.start, c.crc)).collect();
    let seekable = |entries| Start::Seekable { entries, checksums: true };
    assert_eq!(units, vec![(0, 0, seekable(3), None), (220, 14_000, seekable(5), None)]);
    let end = index.end().unwrap();
    assert_eq!((end.plaintext, end.compressed), (28_000, 560 + 8 + 8 * 12 + 9));
    let windows: Vec<_> = index.checkpoints().iter().map(|c| seek.window(c).unwrap()).collect();
    let tail = table(&entries, 0x80);
    assert_eq!(windows, [&tail[8..8 + 36], &tail[8 + 36..8 + 96]]);
    assert_eq!(index.unit(1).unwrap().window_len(), 60);

    let narrow = seek.index(NonZeroU64::new(1000).unwrap(), heads).unwrap();
    assert_eq!(narrow.spacing().get(), 1000, "twelve of the first frame's windows are 12 KiB");
    let units: Vec<_> =
        narrow.checkpoints().iter().map(|c| (c.offset, c.plaintext, c.start)).collect();
    let starts = [(0, 0, seekable(2)), (120, 7000, seekable(1)), (220, 14_000, seekable(2))];
    assert_eq!(units, [&starts[..], &[(340, 21_000, seekable(3))]].concat());

    let wide = seek.index(NonZeroU64::new(1 << 20).unwrap(), heads).unwrap();
    assert_eq!(wide.checkpoints().len(), 1);
    assert_eq!(wide.checkpoints()[0].start, seekable(8));
}

/// Each head is held to its entry, and the heads to the entries.
#[test]
fn a_head_contradicting_its_entry_is_refused() {
    let tail = table(&[(100, 200, None), (20, 0, None)], 0);
    let seek = read(120, &tail).unwrap();
    let base = NonZeroU64::new(1000).unwrap();
    let refused = |reason| Err(Error::SeekTable { reason });
    assert_eq!(seek.index(base, [frame_head(12, 18)]), refused("fewer heads than entries"));
    assert_eq!(
        seek.index(base, [frame_head(12, 18), skippable_head(12, 18), skippable_head(12, 18)]),
        refused("more heads than entries")
    );
    assert_eq!(
        seek.index(base, [frame_head(12, 18), skippable_head(11, 18)]),
        refused("a skippable frame of another length than its entry")
    );
    assert_eq!(
        seek.index(base, [frame_head(12, 17), skippable_head(12, 18)]),
        Err(Error::BufferSize { expected: 18, given: 17 })
    );
    assert_eq!(
        seek.index(base, [vec![0u8; 18], skippable_head(12, 18)]),
        Err(Error::NotZstd { offset: 0 })
    );
    let mut sized = frame_head(12, 18);
    sized[4] = 0b1000_0000;
    sized[6..10].copy_from_slice(&201u32.to_le_bytes());
    assert_eq!(
        seek.index(base, [sized, skippable_head(12, 18)]),
        refused("a frame stating another size than its entry")
    );
    let mut reserved = frame_head(12, 18);
    reserved[4] |= 0b1000;
    assert_eq!(
        seek.index(base, [reserved, skippable_head(12, 18)]),
        Err(Error::Header { offset: 0, reason: "the reserved bit is set" })
    );
    // An entry ending inside its frame's header: before the descriptor's
    // byte, and before the content size the descriptor states.
    let tiny = read(25, &table(&[(5, 200, None), (20, 0, None)], 0)).unwrap();
    assert_eq!(
        tiny.index(base, [frame_head(12, 5), skippable_head(12, 18)]),
        refused("a frame listed shorter than its header")
    );
    let short = read(30, &table(&[(10, 200, None), (20, 0, None)], 0)).unwrap();
    let mut sized = frame_head(12, 10);
    sized[4] = 0b1100_0000;
    assert_eq!(
        short.index(base, [sized, skippable_head(12, 18)]),
        refused("a frame listed shorter than its header")
    );
    let skips = read(40, &table(&[(20, 0, None), (20, 0, None)], 0)).unwrap();
    assert_eq!(
        skips.index(base, [skippable_head(12, 18), skippable_head(12, 18)]),
        refused("a table listing no zstd frame")
    );
    let listed = read(120, &table(&[(100, 200, None), (20, 5, None)], 0)).unwrap();
    assert_eq!(
        listed.index(base, [frame_head(12, 18), skippable_head(12, 18)]),
        refused("a skippable frame listed with plaintext")
    );
}
