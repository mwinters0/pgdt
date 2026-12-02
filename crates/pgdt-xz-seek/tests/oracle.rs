//! The table oracle, over the corpus.
//!
//! The oracle's own evidence is itself: it is what the footer walk is diffed
//! against, so what is checked here is that it reads every fixture `xz` can
//! list, that the table it produces tiles the file exactly, and that the shape
//! it reports is the shape the corpus was built to have.
//!
//! The `xz` invocation is the same one `docs/design/xz-invariants.md`'s XZ1
//! records, so a version that changes the `--robot` layout fails here first —
//! before anything has been measured against a listing it misread.

use std::path::PathBuf;

use pgdt_xz_seek::{BlockEntry, Check, SeekTable, StreamEntry};

/// A fixture `xz --list` reads, and the shape the corpus gives it.
///
/// The `check` column is the *first* stream's; `mixed-checks.xz` is the one
/// file where that is not the whole story, and it has a test of its own.
struct Shape {
    name: &'static str,
    streams: usize,
    blocks: usize,
    uncompressed: u64,
    check: Check,
}

/// Every listable fixture's shape, restated here on purpose.
///
/// The generator does not compute these — a recipe says "compress 192 KiB at
/// `--block-size=65536`" and the block count is whatever `xz` decided — so this
/// second copy is the only thing that notices a recipe change moving a fixture
/// off the shape it was designed to have.
const SHAPES: &[Shape] = &[
    Shape {
        name: "one-block.xz",
        streams: 1,
        blocks: 1,
        uncompressed: 524_288,
        check: Check::Crc64,
    },
    Shape {
        name: "many-blocks.xz",
        streams: 1,
        blocks: 16,
        uncompressed: 1_048_576,
        check: Check::Crc64,
    },
    Shape {
        name: "bulk-blocks.xz",
        streams: 1,
        blocks: 256,
        uncompressed: 16_777_216,
        check: Check::Crc64,
    },
    Shape {
        name: "many-streams.xz",
        streams: 3,
        blocks: 9,
        uncompressed: 589_824,
        check: Check::Crc64,
    },
    Shape {
        name: "many-streams-uneven.xz",
        streams: 3,
        blocks: 12,
        uncompressed: 786_432,
        check: Check::Crc64,
    },
    Shape {
        name: "stream-padding.xz",
        streams: 2,
        blocks: 4,
        uncompressed: 1_024,
        check: Check::Crc64,
    },
    Shape {
        name: "check-none.xz",
        streams: 1,
        blocks: 4,
        uncompressed: 131_072,
        check: Check::None,
    },
    Shape {
        name: "check-crc32.xz",
        streams: 1,
        blocks: 4,
        uncompressed: 131_072,
        check: Check::Crc32,
    },
    Shape {
        name: "check-crc64.xz",
        streams: 1,
        blocks: 4,
        uncompressed: 131_072,
        check: Check::Crc64,
    },
    Shape {
        name: "check-sha256.xz",
        streams: 1,
        blocks: 4,
        uncompressed: 131_072,
        check: Check::Sha256,
    },
    Shape {
        name: "filter-x86.xz",
        streams: 1,
        blocks: 4,
        uncompressed: 262_144,
        check: Check::Crc64,
    },
    Shape {
        name: "filter-delta.xz",
        streams: 1,
        blocks: 4,
        uncompressed: 262_144,
        check: Check::Crc64,
    },
    Shape {
        name: "large-dict.xz",
        streams: 1,
        blocks: 1,
        uncompressed: 100_000,
        check: Check::Crc64,
    },
    Shape {
        name: "header-declared-sizes.xz",
        streams: 1,
        blocks: 4,
        uncompressed: 4_194_304,
        check: Check::Crc64,
    },
    Shape { name: "empty-stream.xz", streams: 1, blocks: 0, uncompressed: 0, check: Check::Crc64 },
    Shape {
        name: "mixed-checks.xz",
        streams: 2,
        blocks: 8,
        uncompressed: 262_144,
        check: Check::Crc64,
    },
    Shape {
        name: "trailing-padding.xz",
        streams: 1,
        blocks: 4,
        uncompressed: 65_536,
        check: Check::Crc64,
    },
    Shape {
        name: "reserved-check.xz",
        streams: 1,
        blocks: 4,
        uncompressed: 65_536,
        check: Check::Unsupported(5),
    },
    Shape {
        name: "mixed-dict-streams.xz",
        streams: 2,
        blocks: 4,
        uncompressed: 262_144,
        check: Check::Crc64,
    },
    Shape {
        name: "mixed-dict-blocks.xz",
        streams: 1,
        blocks: 2,
        uncompressed: 196_608,
        check: Check::Crc64,
    },
    Shape {
        name: "corrupt-payload-check.xz",
        streams: 1,
        blocks: 2,
        uncompressed: 131_072,
        check: Check::Crc64,
    },
    Shape {
        name: "corrupt-payload-derail.xz",
        streams: 1,
        blocks: 2,
        uncompressed: 131_072,
        check: Check::Crc64,
    },
];

/// The fixtures the oracle refuses, which is what `xz --list -vv` refuses.
///
/// Seven of them are the corpus's damaged files whose damage is in the
/// container: everything but the two corrupt-payload ones, whose indexes are
/// untouched. The eighth is `corrupt-block-header.xz`, and it is the one whose
/// *index* is untouched too: `-vv` reads every block header to print the chain,
/// so a header that fails its own CRC32 costs the whole verbose listing even
/// though a plain `xz --list` succeeds on the file. That is why the walk has a
/// category for it (`tests/walk.rs`, `WALKS_UNLISTABLE`) rather than a row
/// here.
const UNLISTABLE: &[&str] = &[
    "truncated-block.xz",
    "truncated-index.xz",
    "truncated-footer.xz",
    "corrupt-index.xz",
    "corrupt-footer.xz",
    "not-xz.bin",
    "corrupt-block-header.xz",
    "index-span-overflow.xz",
];

fn fixture(name: &str) -> PathBuf {
    pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds").join(name)
}

fn table(name: &str) -> SeekTable {
    pgdt_xz_seek_harness::oracle::table_for(&fixture(name))
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn the_corpus_and_the_two_lists_here_stay_in_step() {
    let named: Vec<&str> =
        SHAPES.iter().map(|s| s.name).chain(UNLISTABLE.iter().copied()).collect();
    let mut missing: Vec<&str> = pgdt_xz_seek_fixtures::FIXTURES
        .iter()
        .map(|f| f.name)
        .filter(|n| !named.contains(n))
        .collect();
    missing.sort_unstable();
    assert!(missing.is_empty(), "fixtures nothing here covers: {missing:?}");
    assert_eq!(named.len(), pgdt_xz_seek_fixtures::FIXTURES.len());
}

#[test]
fn the_oracle_reports_the_shape_the_corpus_was_built_to_have() {
    for s in SHAPES {
        let t = table(s.name);
        assert_eq!(t.stream_count(), s.streams, "{}: streams", s.name);
        assert_eq!(t.block_count(), s.blocks, "{}: blocks", s.name);
        assert_eq!(t.uncompressed_size(), s.uncompressed, "{}: uncompressed", s.name);
        assert_eq!(t.streams[0].check, s.check, "{}: check", s.name);
        assert_eq!(t.is_seekable(), s.blocks > 1, "{}: seekable", s.name);
    }
}

#[test]
fn the_oracle_refuses_the_fixtures_xz_cannot_list() {
    // xz: XZ25 — `-vv` reads every block header, so a damaged one fails the listing
    for name in UNLISTABLE {
        let r = pgdt_xz_seek_harness::oracle::table_for(&fixture(name));
        assert!(r.is_err(), "{name} should not have produced a table");
    }
}

/// The parse, pinned against a listing written out in full.
///
/// Everything else here checks properties; this one checks the value. It is the
/// only place the two derivations the listing does not print — a block's
/// unpadded size, and a stream's check id — are stated by hand rather than
/// recomputed by the code under test.
#[test]
fn the_parse_of_a_literal_listing_is_the_expected_table() {
    let listing = "\
name\tstream-padding.xz
file\t2\t4\t1080\t1024\t1.055\tCRC64\t4
stream\t1\t2\t0\t0\t572\t512\t1.117\tCRC64\t4
stream\t2\t2\t576\t512\t504\t512\t0.984\tCRC64\t0
block\t1\t1\t1\t12\t0\t280\t256\t1.094\tCRC64\te80bebc37babea0a\t12\t--\t260\t70296\t--lzma2=dict=4KiB
block\t1\t2\t2\t292\t256\t252\t256\t0.984\tCRC64\t71299e1a8e278549\t12\t--\t230\t70296\t--lzma2=dict=4KiB
block\t2\t1\t3\t588\t512\t280\t256\t1.094\tCRC64\t0c216472b942723c\t12\t--\t260\t70296\t--lzma2=dict=4KiB
block\t2\t2\t4\t868\t768\t184\t256\t0.719\tCRC64\t4c0c80de2886fa22\t12\t--\t164\t70296\t--lzma2=dict=4KiB
summary\t70296\tno\t50000002
totals\t2\t4\t1080\t1024\t1.055\tCRC64\t4\t1\t70296\tno\t50000002
";
    let expected = SeekTable {
        compressed_file_size: 1080,
        streams: vec![
            StreamEntry {
                compressed_offset: 0,
                uncompressed_offset: 0,
                compressed_size: 572,
                uncompressed_size: 512,
                check: Check::Crc64,
                padding: 4,
                first_block: 0,
                block_count: 2,
                first_block_dict_size: Some(4 << 10),
            },
            StreamEntry {
                compressed_offset: 576,
                uncompressed_offset: 512,
                compressed_size: 504,
                uncompressed_size: 512,
                check: Check::Crc64,
                padding: 0,
                first_block: 2,
                block_count: 2,
                first_block_dict_size: Some(4 << 10),
            },
        ],
        blocks: vec![
            // unpadded = header 12 + payload 260 + CRC64 8
            BlockEntry {
                compressed_offset: 12,
                uncompressed_offset: 0,
                unpadded_size: 280,
                uncompressed_size: 256,
            },
            // 12 + 230 + 8 = 250, which the listing pads to 252
            BlockEntry {
                compressed_offset: 292,
                uncompressed_offset: 256,
                unpadded_size: 250,
                uncompressed_size: 256,
            },
            BlockEntry {
                compressed_offset: 588,
                uncompressed_offset: 512,
                unpadded_size: 280,
                uncompressed_size: 256,
            },
            // 12 + 164 + 8 = 184
            BlockEntry {
                compressed_offset: 868,
                uncompressed_offset: 768,
                unpadded_size: 184,
                uncompressed_size: 256,
            },
        ],
    };
    assert_eq!(pgdt_xz_seek_harness::oracle::parse(listing).expect("the listing parses"), expected);

    // And the same listing is what the running `xz` still prints, modulo the
    // path in its `name` line — so the literal above cannot quietly go stale.
    assert_eq!(table("stream-padding.xz"), expected);
}

#[test]
fn mixed_checks_carries_a_different_check_on_each_stream() {
    let t = table("mixed-checks.xz");
    assert_eq!(t.streams[0].check, Check::Crc64);
    assert_eq!(t.streams[1].check, Check::Crc32);
    assert_eq!(t.streams[0].check.size(), 8);
    assert_eq!(t.streams[1].check.size(), 4);
}

#[test]
fn the_reserved_check_survives_the_walk_as_an_id() {
    let t = table("reserved-check.xz");
    let check = t.streams[0].check;
    assert_eq!(check, Check::Unsupported(5));
    assert!(!check.is_supported());
    // XZ7: 0x05 shares CRC64's size class, which is why every offset in the
    // fixture is exactly where `xz` wrote it.
    assert_eq!(check.size(), Check::Crc64.size());
    let plain = table("check-crc64.xz");
    assert_eq!(t.block_count(), plain.block_count());
}

#[test]
fn seek_cost_is_zero_at_every_block_boundary_and_grows_within_a_block() {
    for s in SHAPES {
        let t = table(s.name);
        for b in &t.blocks {
            assert_eq!(t.seek_cost(b.uncompressed_offset), 0, "{}", s.name);
            let last = b.uncompressed_offset + b.uncompressed_size - 1;
            assert_eq!(t.seek_cost(last), b.uncompressed_size - 1, "{}", s.name);
        }
        // At and past the end there is nothing to decode.
        assert_eq!(t.seek_cost(t.uncompressed_size()), 0, "{}", s.name);
        assert_eq!(t.seek_cost(u64::MAX), 0, "{}", s.name);
    }
}

#[test]
fn a_one_block_file_costs_its_offset_and_a_sliced_one_costs_a_block_at_most() {
    let one = table("one-block.xz");
    assert!(!one.is_seekable());
    assert_eq!(one.seek_cost(500_000), 500_000);
    assert_eq!(one.max_block_uncompressed(), one.uncompressed_size());

    let many = table("many-blocks.xz");
    assert!(many.is_seekable());
    assert_eq!(many.max_block_uncompressed(), 65_536);
    for offset in (0..many.uncompressed_size()).step_by(4_099) {
        assert!(many.seek_cost(offset) < many.max_block_uncompressed());
    }
}

#[test]
fn a_stream_with_no_blocks_is_a_shape_the_table_can_hold() {
    let t = table("empty-stream.xz");
    assert_eq!(t.compressed_file_size, 32);
    assert_eq!(t.stream_count(), 1);
    assert!(t.blocks.is_empty());
    assert_eq!(t.streams[0].block_count, 0);
    assert_eq!(t.uncompressed_size(), 0);
    assert_eq!(t.max_block_uncompressed(), 0);
    assert!(!t.is_seekable());
    assert_eq!(t.seek_cost(0), 0);
}

#[test]
fn padding_is_between_the_streams_and_after_the_last_one() {
    let between = table("stream-padding.xz");
    assert_eq!(between.streams[0].padding, 4);
    assert_eq!(between.streams[1].padding, 0);

    let trailing = table("trailing-padding.xz");
    assert_eq!(trailing.streams[0].padding, 8);
    // The padding is inside the file's size and outside the stream's, which is
    // the distinction a backward walk has to get right to find the footer.
    assert_eq!(
        trailing.streams[0].compressed_size + trailing.streams[0].padding,
        trailing.compressed_file_size
    );
}

#[test]
fn a_block_s_check_ends_at_its_unpadded_size() {
    for s in SHAPES {
        let t = table(s.name);
        for b in &t.blocks {
            let check_end = b.compressed_offset + b.unpadded_size;
            assert!(check_end <= t.compressed_file_size, "{}", s.name);
            assert!(
                b.unpadded_size > t.streams[0].check.size(),
                "{}: a block is not even as long as its check",
                s.name
            );
            assert_eq!(b.total_size() % 4, 0, "{}", s.name);
            assert!(b.total_size() - b.unpadded_size < 4, "{}", s.name);
        }
    }
}
