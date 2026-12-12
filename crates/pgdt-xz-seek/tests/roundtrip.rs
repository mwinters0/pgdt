//! Extraction and re-injection: `Reader::index`, `Reader::index_shared`,
//! `Builder::open_with_table`, `Error::InvalidTable` and the `serde` feature.
//!
//! **The evidence the round trip rests on is that the sweep does not notice.** A
//! table walked out of a file, handed back through `open_with_table`, and — with
//! the `serde` feature on, which `cargo test` builds — sent through a JSON round
//! trip on the way, must produce byte-identical answers to the walked reader's
//! over the same structured pairs. That is `common::pairs`, the same set
//! `tests/reader.rs` runs, because "identical sweep results" is only a claim
//! about two tables if the pairs really are the same pairs.
//!
//! The other half is the rejection: a table is a plain value with public
//! fields, so a caller can hand back anything at all, and every way of breaking
//! one has to be an error rather than confidently wrong bytes.

use std::cell::Cell;
use std::fs::File;
use std::rc::Rc;
use std::sync::Arc;

use pgdt_xz_seek::{
    BlockEntry, Builder, CompressedSource, Error, Reader, SeekTable, StreamEntry, Verify,
};

mod common;
use common::{check_pair, fixture, intact, pairs, reader};

/// The walked table for a fixture.
fn walked(name: &str) -> SeekTable {
    pgdt_xz_seek::walk(&File::open(fixture(name)).expect("the fixture opens"))
        .expect("the fixture walks")
}

/// Re-injecting a table opens a reader over `path` without walking it.
fn injected(name: &str, table: SeekTable) -> Reader<File> {
    Builder::new()
        .open_with_table(File::open(fixture(name)).expect("the fixture opens"), table)
        .expect("the walked table describes the file it came from")
}

/// A JSON round trip, which the `serde` feature is what makes possible.
///
/// `cargo test` builds the library with the feature on — see the self
/// dev-dependency in `Cargo.toml` — so this is inside the standing gate rather
/// than behind a command someone has to remember.
fn through_json(table: &SeekTable) -> SeekTable {
    let text = serde_json::to_string(table).expect("the table serializes");
    serde_json::from_str(&text).expect("the table deserializes")
}

/// **The differential evidence for the table's round trip.** Walk, extract,
/// re-inject, and get the same bytes for every structured pair over every
/// `intact` fixture (`tests/common`).
///
/// Three readers run the same pairs in the same order: one that walked, one
/// handed the walked table back, and one handed that table back after a JSON
/// round trip. Every one is compared against `xz -dc`'s plaintext by
/// `check_pair`, and their returned bytes against each other.
///
/// **The two comparisons do not earn the same thing.** `walked` against `plain`
/// is two genuinely different construction paths — `pgdt_xz_seek::walk`
/// against `open_with_table` — and that is the round trip's property. `plain` against
/// `json` is not: `SeekTable` is three public fields with `PartialEq` derived
/// over all of them, and the `assert_eq!(round_tripped, table)` below runs
/// before either reader is built, so the two are handed indistinguishable values
/// through one constructor. A field lost or altered by the round trip fails that
/// assertion, not these reads.
///
/// So the third reader's pairs buy no coverage, and it is the cheapest cut the
/// standing gate has — measured, and named rather than taken, since the gate has
/// nothing to be over (`docs/design/decisions.md`, "D272"). It is kept because it
/// is the round trip's recorded evidence, on the same ground that keeps
/// `tests/reader.rs`'s structured sweep; taking one and not the other is what
/// the review refused.
#[test]
fn a_re_injected_table_reads_exactly_what_the_walked_one_does() {
    let mut pairs_run = 0usize;
    for name in intact() {
        let path = fixture(name);
        let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path)
            .unwrap_or_else(|e| panic!("{name}: the oracle: {e}"));
        let table = walked(name);

        // Extraction: what a reader hands out is the table it is using.
        let mut walked_reader = reader(&path);
        assert_eq!(walked_reader.index(), &table, "{name}");

        let round_tripped = through_json(&table);
        assert_eq!(round_tripped, table, "{name}: the JSON round trip");

        let mut plain = injected(name, table.clone());
        let mut json = injected(name, round_tripped);
        assert_eq!(plain.index(), &table, "{name}");
        assert_eq!(json.index(), &table, "{name}");

        for (offset, len) in pairs(&table) {
            let a = check_pair(&mut walked_reader, &plaintext, name, offset, len);
            let b = check_pair(&mut plain, &plaintext, name, offset, len);
            let c = check_pair(&mut json, &plaintext, name, offset, len);
            assert!(a == b && b == c, "{name} at {offset}+{len}: readers differ");
            pairs_run += 1;
        }
    }
    assert!(pairs_run > 4_000, "{pairs_run} pairs run");
}

/// A source that counts the reads made through it, sharing the count with the
/// test after the source itself has been moved into the reader.
struct Counting {
    bytes: Vec<u8>,
    reads: Rc<Cell<usize>>,
}

impl CompressedSource for Counting {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        self.reads.set(self.reads.get() + 1);
        let slice: &[u8] = &self.bytes;
        slice.read_at(offset, buf)
    }

    fn size(&self) -> std::io::Result<u64> {
        Ok(self.bytes.len() as u64)
    }
}

/// Re-injection reads **no bytes**, which is the whole point of it: the walk it
/// replaces is 139-195 s of footer seeks on the real multistream file.
///
/// The reader is then driven far enough to prove the table it was given is the
/// one it is actually using.
#[test]
fn re_injecting_a_table_reads_nothing_at_all() {
    let name = "many-streams.xz";
    let table = walked(name);
    let reads = Rc::new(Cell::new(0));
    let source = Counting {
        bytes: std::fs::read(fixture(name)).expect("the fixture reads"),
        reads: Rc::clone(&reads),
    };

    let mut r = Builder::new()
        .open_with_table(source, table.clone())
        .expect("the walked table describes the file it came from");
    assert_eq!(reads.get(), 0, "re-injection read the source");
    assert_eq!(r.index(), &table);

    // And it really is a working reader over that source.
    let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&fixture(name)).expect("xz -dc");
    let mut buf = vec![0u8; 4096];
    let at = table.blocks.last().unwrap().uncompressed_offset;
    let n = r.read_at(at, &mut buf).expect("the last block reads");
    assert!(buf[..n] == plaintext[at as usize..at as usize + n]);
}

/// **The table a reader holds is one allocation, and both directions alias it.**
///
/// `index_shared` hands out the `Arc` the reader holds rather than a copy, and
/// `open_with_table` given an `Arc` keeps that `Arc` rather than cloning what is
/// behind it — which is the whole of what a caller keeping the table beside a
/// locked reader is promised. Addresses, not equality: two tables that compare
/// equal are exactly the duplicate this exists to avoid.
#[test]
fn the_shared_table_is_the_one_the_reader_holds() {
    let name = "many-streams.xz";
    let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&fixture(name)).expect("xz -dc");

    // A reader that walked: every handle out is the reader's own table.
    let walked_reader = reader(&fixture(name));
    let a = walked_reader.index_shared();
    let b = walked_reader.index_shared();
    assert!(Arc::ptr_eq(&a, &b), "two handles are two tables");
    assert!(
        std::ptr::eq(walked_reader.index(), &*a),
        "index and index_shared answer from different tables"
    );

    // A table handed in behind an `Arc` is the one the reader then uses.
    let shared = Arc::new(walked(name));
    let mut r = Builder::new()
        .open_with_table(File::open(fixture(name)).expect("the fixture opens"), Arc::clone(&shared))
        .expect("the walked table describes the file it came from");
    assert!(Arc::ptr_eq(&shared, &r.index_shared()), "the Arc was copied");
    assert!(std::ptr::eq(r.index(), &*shared), "the table was copied");
    assert_eq!(Arc::strong_count(&shared), 2, "the caller's and the reader's");

    // And the reader reads through it.
    let mut buf = vec![0u8; 4096];
    let at = shared.blocks.last().unwrap().uncompressed_offset;
    let n = r.read_at(at, &mut buf).expect("the last block reads");
    assert!(n > 0 && buf[..n] == plaintext[at as usize..at as usize + n]);

    drop(r);
    assert_eq!(Arc::strong_count(&shared), 1, "the reader let its handle go");
}

/// Every way of breaking a table is an [`Error::InvalidTable`], never a wrong
/// byte.
///
/// The mutations are stated as edits to a table the walk produced, so each one
/// isolates a single rule; the walked table itself validating is the control,
/// and it is asserted by every other test in this file.
#[test]
fn a_table_that_does_not_describe_the_source_is_refused() {
    let name = "many-streams.xz";
    let good = walked(name);

    let mut cases: Vec<(&str, SeekTable)> = Vec::new();

    let mut t = good.clone();
    t.compressed_file_size += 4;
    cases.push(("a file size that is not the source's", t));

    let mut t = good.clone();
    t.streams.clear();
    cases.push(("no streams at all", t));

    let mut t = good.clone();
    t.streams[0].compressed_offset += 4;
    cases.push(("a first stream that does not start at zero", t));

    let mut t = good.clone();
    t.streams[0].padding += 1;
    cases.push(("stream padding that is not a multiple of four", t));

    let mut t = good.clone();
    t.streams[0].compressed_size += 4;
    cases.push(("a stream that overruns its successor", t));

    let mut t = good.clone();
    t.streams[0].uncompressed_size += 1;
    cases.push(("a stream whose size is not its blocks'", t));

    let mut t = good.clone();
    t.streams[0].block_count -= 1;
    cases.push(("stream block counts that do not partition the blocks", t));

    let mut t = good.clone();
    t.blocks[0].uncompressed_offset += 1;
    cases.push(("a gap at the start of the plaintext", t));

    let mut t = good.clone();
    t.blocks[1].uncompressed_offset -= 1;
    cases.push(("blocks whose uncompressed ranges overlap", t));

    let mut t = good.clone();
    t.blocks[0].uncompressed_size += 1;
    cases.push(("a block that claims a byte its successor also claims", t));

    let mut t = good.clone();
    t.blocks[0].compressed_offset += 4;
    cases.push(("a block that is not where its stream's body starts", t));

    let mut t = good.clone();
    t.blocks[0].unpadded_size = 4;
    cases.push(("an unpadded size below the format's floor", t));

    let mut t = good.clone();
    t.blocks[0].unpadded_size = good.compressed_file_size;
    cases.push(("a block with no room for its stream's index and footer", t));

    let mut t = good.clone();
    let extra = t.blocks[0];
    t.blocks.push(extra);
    cases.push(("a block no stream accounts for", t));

    for (what, table) in cases {
        // The offset is in *the table's* coordinate space, not the source's:
        // the first case's fault is the size the table claims, which is by
        // construction past the end of the file it was handed.
        let claimed = table.compressed_file_size;
        let e = Builder::new()
            .open_with_table(File::open(fixture(name)).expect("the fixture opens"), table)
            .err()
            .unwrap_or_else(|| panic!("{what}: accepted"));
        assert!(
            matches!(e, Error::InvalidTable { compressed_offset } if compressed_offset <= claimed),
            "{what}: {e}"
        );
    }
}

/// A table from one file does not open another.
///
/// The size cross-check is one call and catches the case a downstream actually
/// has — a cache entry that has outlived the file it described.
#[test]
fn a_table_from_another_file_is_refused() {
    let table = walked("many-blocks.xz");
    let e = Builder::new()
        .open_with_table(File::open(fixture("many-streams.xz")).expect("the fixture opens"), table)
        .err()
        .expect("a table for another file describes this one wrongly");
    assert!(matches!(e, Error::InvalidTable { .. }), "{e}");
}

/// A re-injected table carries the builder's configuration exactly as a walked
/// one does: it is the same constructor with the walk taken out.
#[test]
fn the_builder_s_knobs_reach_a_re_injected_reader() {
    let name = "large-dict.xz";
    let table = walked(name);
    let mut buf = [0u8; 64];

    let mut tight = Builder::new()
        .memlimit((64 << 20) - 1)
        .open_with_table(File::open(fixture(name)).unwrap(), table.clone())
        .expect("the table is unaffected by the limit");
    assert!(matches!(tight.read_at(0, &mut buf).unwrap_err(), Error::MemoryLimitExceeded { .. }));

    let mut off = Builder::new()
        .verify(Verify::Off)
        .memlimit(64 << 20)
        .open_with_table(File::open(fixture(name)).unwrap(), table)
        .unwrap();
    assert_eq!(off.read_at(0, &mut buf).unwrap(), 64);
}

/// The JSON is the public fields and nothing else, so a downstream's envelope
/// is a document it can read.
///
/// This crate ships no format of its own, but the first downstream stores the
/// table whole inside its cache envelope, so the serialized shape has an
/// installed base: a renamed or dropped field invalidates data at rest, and
/// would round-trip through `serde_json::Value` and back with the loss
/// invisible. Hence the shape asserted once here. Relaxing this test is a
/// decision about their caches, not about our tests.
#[test]
fn the_serialized_table_is_the_documented_fields() {
    let table = walked("mixed-checks.xz");
    let v: serde_json::Value = serde_json::from_str(&serde_json::to_string(&table).unwrap())
        .expect("the table is a JSON document");

    let obj = v.as_object().expect("an object");
    let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["blocks", "compressed_file_size", "streams"]);

    let mut keys: Vec<&str> = obj["streams"][0]
        .as_object()
        .expect("a stream is an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "block_count",
            "check",
            "compressed_offset",
            "compressed_size",
            "first_block",
            "first_block_dict_size",
            "padding",
            "uncompressed_offset",
            "uncompressed_size",
        ]
    );

    let mut keys: Vec<&str> = obj["blocks"][0]
        .as_object()
        .expect("a block is an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["compressed_offset", "uncompressed_offset", "uncompressed_size", "unpadded_size",]
    );

    // `mixed-checks.xz` is CRC64 and CRC32 concatenated, so the enum is
    // serialized twice with two different variants.
    let checks: Vec<&serde_json::Value> =
        obj["streams"].as_array().unwrap().iter().map(|s| &s["check"]).collect();
    assert_eq!(checks, [&serde_json::json!("Crc64"), &serde_json::json!("Crc32")]);
}

/// The reserved check id survives the round trip as the id it was, which is
/// what keeps a persisted table's shape inspectable.
#[test]
fn an_unsupported_check_round_trips_as_its_own_id() {
    let table = walked("reserved-check.xz");
    assert_eq!(table.streams[0].check, pgdt_xz_seek::Check::Unsupported(0x05));
    assert_eq!(through_json(&table), table);

    // And a re-injected reader still refuses it under full verification.
    let mut r = injected("reserved-check.xz", through_json(&table));
    let mut buf = [0u8; 64];
    assert!(matches!(
        r.read_at(0, &mut buf).unwrap_err(),
        Error::UnsupportedCheck { check_id: 0x05, .. }
    ));
}

/// A hand-built table over a source that is not an `.xz` file at all is
/// accepted by the constructor and fails at the block header instead.
///
/// That is not a hole: re-injection reads no bytes by design, so `NotXz` — which
/// is decided by the magic at offset 0 — is not a verdict it can reach. The
/// block header's own CRC32 is what establishes that a `compressed_offset`
/// points at a block header, and it says `IndexInconsistent`, which is the
/// right answer for a table that describes a file this is not.
#[test]
fn re_injection_defers_to_the_block_header_s_crc32() {
    let table = SeekTable {
        compressed_file_size: 4096,
        streams: vec![StreamEntry {
            compressed_offset: 0,
            uncompressed_offset: 0,
            compressed_size: 4096,
            uncompressed_size: 1000,
            check: pgdt_xz_seek::Check::Crc64,
            padding: 0,
            first_block: 0,
            block_count: 1,
            first_block_dict_size: Some(0),
        }],
        blocks: vec![BlockEntry {
            compressed_offset: 12,
            uncompressed_offset: 0,
            unpadded_size: 4000,
            uncompressed_size: 1000,
        }],
    };
    let bytes = vec![0x5au8; 4096];
    let mut r = Builder::new()
        .open_with_table(bytes.as_slice(), table)
        .expect("the table is internally consistent and the right size");
    let mut buf = [0u8; 64];
    assert!(
        matches!(r.read_at(0, &mut buf).unwrap_err(), Error::IndexInconsistent { .. }),
        "a block header that is not one is the index disagreeing with the blocks"
    );
}
