//! The seek table's queries, over the tables the corpus walks.
//!
//! [`SeekTable::blocks_in`] is a `partition_point` pair, and the edges it has
//! to get right are pinned as unit tests in `src/table.rs` against hand-built
//! tables. What is here is the same question asked of every real table the
//! corpus produces, against the obvious linear scan — one block layout per
//! fixture, multi-stream and empty-stream shapes included, at every range the
//! byte sweep's structured pairs describe.
//!
//! It decodes nothing and reads no plaintext: the walk is the only I/O, so this
//! binary is one of the cheap ones.

use std::fs::File;

use pgdt_xz_seek::SeekTable;

mod common;
use common::{fixture, intact, pairs};

/// The blocks a range covers, by linear scan.
///
/// The contiguous run from the block containing `range.start` to the last block
/// beginning before `range.end`, which is what `blocks_in` computes by binary
/// search. Written as the loop nobody would ship so that the two disagree the
/// moment the search's arithmetic is wrong.
fn by_scan(table: &SeekTable, range: std::ops::Range<u64>) -> std::ops::Range<usize> {
    let mut first = None;
    let mut last = None;
    for (i, b) in table.blocks.iter().enumerate() {
        let covers_start = b.uncompressed_offset <= range.start
            && range.start < b.uncompressed_offset + b.uncompressed_size;
        if covers_start && range.start < range.end {
            first = Some(i);
        }
        if first.is_some() && b.uncompressed_offset < range.end {
            last = Some(i);
        }
    }
    match (first, last) {
        (Some(f), Some(l)) => f..l + 1,
        _ => 0..0,
    }
}

/// Every structured range over every `intact` fixture (`tests/common`), against
/// the scan.
///
/// The pairs are the byte sweep's own `(offset, len)` set — block and stream
/// boundaries at `b-1, b, b+1`, the offsets around and past EOF, and the seeded
/// random set — read as ranges. That is where a range query's edges are, and it
/// costs nothing to reuse: no fixture is decoded here.
#[test]
fn blocks_in_agrees_with_a_linear_scan_over_every_fixture() {
    let mut ranges_run = 0usize;
    for name in intact() {
        let path = fixture(name);
        let table = pgdt_xz_seek::walk(&File::open(&path).expect("the fixture opens"))
            .expect("the fixture walks");
        for (offset, len) in pairs(&table) {
            let range = offset..offset.saturating_add(len as u64);
            assert_eq!(
                table.blocks_in(range.clone()),
                by_scan(&table, range.clone()),
                "{name} over {range:?}"
            );
            ranges_run += 1;
        }
    }
    assert!(ranges_run > 4_000, "{ranges_run} ranges run");
}

/// The whole file is every block, and the range a block reports for itself is
/// that block alone.
///
/// The first is what a caller sizing a whole-file pass asks; the second is the
/// round trip through [`pgdt_xz_seek::BlockEntry::uncompressed_range`], which is the
/// arithmetic a caller doing its own scheduling writes.
#[test]
fn the_whole_file_is_every_block_and_a_block_is_itself() {
    for name in intact() {
        let path = fixture(name);
        let table = pgdt_xz_seek::walk(&File::open(&path).expect("the fixture opens"))
            .expect("the fixture walks");

        assert_eq!(table.blocks_in(0..table.uncompressed_size()), 0..table.block_count(), "{name}");
        assert_eq!(table.blocks_in(0..u64::MAX), 0..table.block_count(), "{name}");

        for (i, b) in table.blocks.iter().enumerate() {
            assert_eq!(table.blocks_in(b.uncompressed_range()), i..i + 1, "{name}");
        }

        // Past the end there is no work, whatever the length asked for.
        let size = table.uncompressed_size();
        assert_eq!(table.blocks_in(size..size + 1_000_000), 0..0, "{name}");
        assert_eq!(table.blocks_in(size..u64::MAX), 0..0, "{name}");
    }
}
