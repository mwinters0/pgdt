//! **The central promise this file exists to assert, on the artifact a user
//! keeps.**
//! `--jobs` decides how a dump is read and never what the scan records, so a
//! partitioned `pgdt parse` and a serial one write the same `.pgdt` — byte
//! for byte but for which cache and which save it is ([`held`]), over every
//! plain `.sql` fixture in the tree and the compressed dumps built here
//! (`docs/design/decisions.md`, "D52").
//!
//! **Bytes, not a decoded index.** `crates/pgdt-query/tests/map_file.rs` already
//! compares the in-memory `DumpIndex` a parallel mapping pass builds against an
//! eager one's, over six schemas. What only the binary can say is that the
//! *file* the next command reads is the same file: a field that survives the
//! index comparison and encodes differently — a span vector accumulated in a
//! different order, a census unioned rather than replaced — would leave `pgdt
//! info` reporting one thing after a serial scan and another after a parallel
//! one, and nothing in the library's tests would see it.
//!
//! **The reference is `--jobs 1` stated, never the default**: the default is
//! what the source recommends, for a plain file a ceiling its scan probes up
//! to from one reader, so a reference that inherited it could end up comparing
//! one partitioned run against another. The leg stating no count is asserted
//! *against* that reference instead, which is where "and both equal what this
//! build produces today" lands.
//!
//! **A cache path per run.** The library refuses to overwrite a cache recorded
//! against a different file (`Error::CacheUnusable`, its cause
//! `Unusable::SourceChanged`; `docs/design/decisions.md`, "D20"), so one
//! reused path would fail
//! the second fixture rather than assert anything about the first.
//!
//! **Why the small-chunk legs state a chunk size.** `LocalFileSource` bills a
//! reader one read chunk, and `pgdt_mapping`'s `scan_region` declines a region
//! with less than one reader's charge left in the file — so at the shipped
//! 1 MiB every fixture here (`statistics/default.sql` alone reaching one chunk)
//! is declined whole
//! and a `--jobs 8` leg would be the serial path compared to itself, which is
//! the trap `map_file.rs` names. At 64 bytes the leader takes every block past
//! a chunk and cuts those past a piece, and at 512 it takes
//! the larger ones and leaves the rest to the serial scanner, so the
//! mixed scan is covered too. The leg that runs the **shipped** configuration
//! parallel is [`a_region_past_the_shipped_chunk_size_writes_the_serial_cache`],
//! whose dump is generated large enough to clear that floor with no chunk size
//! stated at all.
//!
//! **A compressed source is where `--jobs` changes which decode work happens**
//! — whole pallets by several readers, one forward decode, or one forward pass
//! taking reaches decoded ahead of it — so it is where a
//! determinism defect would live, and
//! [`an_xz_dump_writes_the_serial_cache_at_every_stated_parallelism`] runs the
//! same comparison over `.xz` input, and
//! [`a_gzip_dump_writes_one_cache_however_its_first_pass_ran`] over a single
//! gzip member, whose index a first pass builds — and where that pass was
//! interrupted is the other thing that must not change the cache —
//! [`an_lz4_dump_writes_one_cache_however_its_first_pass_ran`] over an lz4
//! frame, whose serial pass builds one too,
//! [`a_zstd_dump_writes_one_cache_however_its_first_pass_ran`] over a zstd
//! frame, [`an_archive_writes_one_cache_however_its_entry_was_shared`] over an
//! archive's entries, and
//! [`a_bgzf_dump_writes_the_serial_cache_at_every_stated_parallelism`] over
//! BGZF, whose index is walked off its members' headers, and
//! [`a_seekable_zstd_dump_writes_the_serial_cache_at_every_stated_parallelism`]
//! over zstd's seekable format, whose index is read off its seek table.

use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Command;
use std::sync::Arc;

use bytes::Bytes;
use pgdt_core::Result;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_io::{
    BuiltOver, ByteRangeSource, CompressedFileSource, CompressionIndex, Extent, KnownCompression,
    LocalFileSource, Origin, Parallelism, Recognized, SCAN_CHUNK_DEFAULT_SIZE_BYTES,
};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{StoppedIn, map_file};
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;

mod common;
use common::oracle::Oracle;
use common::{
    all_fixtures, lz4_frame, per_fixture_sync, refused_field, run, stderr_of, zstd_frame,
    zstd_seekable,
};

/// A finished cache's `bytes` but for what no two runs share: the id its header
/// begins it with, the CRC-32 its head ends with, taken over that id too, and
/// its trailer, which counts its saves
/// (`crates/pgdt-dump/src/cache/file/layout.rs`). What is left is the header,
/// every window, and the head's encoding, where each window is among it.
fn held(mut bytes: Vec<u8>) -> Vec<u8> {
    assert!(bytes.ends_with(b"pgdtdone"), "a finished cache");
    bytes.truncate(bytes.len() - 36 - 4);
    bytes.drain(12..20);
    bytes
}

/// `pgdt parse` under `extra`, writing its cache to `out`, and what it
/// holds ([`held`]).
///
/// The dump is read where it lies rather than copied: the cache records the
/// source's stored size and mtime, so every leg of a comparison has to be
/// looking at one file. Only the cache path moves.
///
/// **These legs are at the metadata level**, so a difference in the map is not
/// hidden among statistics or a census; [`gathered_cache_of`] is the same run
/// at the data level.
fn cache_of(dump: &Path, out: &Path, extra: &[&str]) -> Vec<u8> {
    parse_cache(dump, out, &["--statistics-level", "metadata"], extra)
}

/// `pgdt parse` gathering every statistic at [`TINY_GROUP`] bytes a group, so
/// every block but the smallest holds several groups and nearly every cut falls inside one.
fn gathered_cache_of(dump: &Path, out: &Path, extra: &[&str]) -> Vec<u8> {
    parse_cache(dump, out, &["--row-group-size", TINY_GROUP], extra)
}

/// The group size the gathering legs state: tens of bytes, where the shipped
/// mebibyte makes nearly every fixture block one group and a join has little
/// to cross.
const TINY_GROUP: &str = "32";

/// A data-level leg of a fixture holding a field PostgreSQL refuses keeps that
/// column at the metadata level, a data-level parse failing on it
/// (`pgdt_fixtures::sweep_request`).
fn parse_cache(dump: &Path, out: &Path, statistics: &[&str], extra: &[&str]) -> Vec<u8> {
    parse_said(dump, out, statistics, extra).0
}

/// [`parse_cache`]'s run, its cache and what it wrote to stderr.
fn parse_said(dump: &Path, out: &Path, statistics: &[&str], extra: &[&str]) -> (Vec<u8>, String) {
    let mut args = vec!["parse", "--source", dump.to_str().unwrap(), "--cache"];
    args.push(out.to_str().unwrap());
    args.extend_from_slice(statistics);
    let past_refused = refused_field(dump).map(|r| format!("data,{}", r.statistics_level()));
    if let Some(level) =
        past_refused.as_deref().filter(|_| !statistics.contains(&"--statistics-level"))
    {
        args.extend_from_slice(&["--statistics-level", level]);
    }
    args.extend_from_slice(extra);
    let output = run(&args);
    assert!(
        output.status.success(),
        "pgdt parse {extra:?} on {}: {}",
        dump.display(),
        stderr_of(&output)
    );
    let bytes = std::fs::read(out).expect("parse writes a cache at the path it was given");
    assert!(!bytes.is_empty(), "{}: {extra:?} wrote an empty cache", dump.display());
    (held(bytes), stderr_of(&output))
}

/// [`cache_of`] over a zstd or lz4 frame, its first pass held serial: the
/// one `first pass started` line the leg writes says it reads serially,
/// however many workers it states (`docs/design/decisions.md`, "D295").
fn serial_frame_cache_of(dump: &Path, out: &Path, extra: &[&str]) -> Vec<u8> {
    frame_cache_of(dump, out, "metadata", extra)
}

/// **A gzip, zstd or lz4 dump's rows gathered over its first pass by several readers
/// write one reader's cache**, byte for byte, from its start and from a pass
/// interrupted at the first read at or past `after` bytes: each block
/// shared as the pass files it (`docs/design/decisions.md`, "D345").
async fn assert_a_shared_first_pass_writes_the_serial_cache(dump: &Path, out: &Path, after: u64) {
    let named = |leg: &str| out.join(format!("data-{leg}.pgdt"));
    // A gzip dump's pass inflates in parallel at a count, a frame's serially.
    let gathered = |out: &Path, jobs: &str| match dump.extension().is_some_and(|x| x == "gz") {
        true => parse_said(dump, out, &["--statistics-level", "data"], &["--jobs", jobs]).0,
        false => frame_cache_of(dump, out, "data", &["--jobs", jobs]),
    };
    let reference = gathered(&named("serial"), "1");
    for jobs in ["2", "3", "8"] {
        let got = gathered(&named(jobs), jobs);
        assert_same_cache(&got, &reference, dump, &["data", "--jobs", jobs]);
    }
    for jobs in ["1", "8"] {
        let cache = named(&format!("resumed-{jobs}"));
        assert!(!interrupted_at(dump, &cache, after).await.is_complete());
        let got = gathered(&cache, jobs);
        assert_same_cache(&got, &reference, dump, &["data", "resumed", "--jobs", jobs]);
    }
}

fn frame_cache_of(dump: &Path, out: &Path, level: &str, extra: &[&str]) -> Vec<u8> {
    let (bytes, stderr) = parse_said(dump, out, &["--statistics-level", level], extra);
    let started: Vec<_> = stderr.lines().filter(|l| l.contains("first pass started")).collect();
    assert!(
        started.len() == 1 && started[0].contains("decoding serially"),
        "{}: {extra:?} ran its first pass other than serially: {stderr}",
        dump.display()
    );
    bytes
}

/// Byte equality with a failure message that names the leg and the first
/// disagreeing offset, rather than printing two caches at each other.
fn assert_same_cache(got: &[u8], reference: &[u8], dump: &Path, leg: &[&str]) {
    if got == reference {
        return;
    }
    let at = got.iter().zip(reference).position(|(a, b)| a != b);
    panic!(
        "{}: {leg:?} wrote a different cache — {} bytes against the serial {}, \
         first difference at {at:?}",
        dump.display(),
        got.len(),
        reference.len(),
    );
}

/// **Every plain fixture, every stated parallelism, one cache.** The sweep is read
/// off the tree, so a schema or flag set the generator gains is covered the
/// moment it is written.
///
/// The leg stating no count is what makes this say "and what this build
/// produces today": it is what a person types at `--statistics-level
/// metadata`, which every leg here states, a plain file's ceiling probed from
/// one (`docs/design/decisions.md`, "D2", "D201"), and it must agree with the
/// serial path.
#[test]
fn every_fixture_parses_to_the_same_cache_at_every_stated_parallelism() {
    let legs: [&[&str]; 5] = [
        // What a person who states no count gets.
        &[],
        // The stated flag at the shipped chunk size: nearly every region
        // declined, so this is the flag proving it changes nothing on its own.
        &["--jobs", "8"],
        // A chunk size small enough to cut, serially — so a difference here
        // would be the chunk size's doing rather than the workers'.
        &["--jobs", "1", "--chunk-size", "64"],
        // The same cut, run by workers: the leg that actually splits block
        // interiors.
        &["--jobs", "8", "--chunk-size", "64"],
        // The mixed scan — larger blocks cut, smaller ones left serial.
        &["--jobs", "8", "--chunk-size", "512"],
    ];

    per_fixture_sync(all_fixtures(), |fixture| {
        let dir = tempfile::tempdir().unwrap();
        let reference = cache_of(&fixture, &dir.path().join("serial.pgdt"), &["--jobs", "1"]);
        for (l, leg) in legs.iter().enumerate() {
            let got = cache_of(&fixture, &dir.path().join(format!("{l}.pgdt")), leg);
            assert_same_cache(&got, &reference, &fixture, leg);
        }
    });
}

/// **Statistics gathered by workers are the serial pass's, byte for byte.**
/// The same sweep with every statistic gathered at a group size of tens of
/// bytes: a cut the leader makes inside a group joins the two halves' bounds,
/// dictionaries and row order, and a mistake there is a different cache.
#[test]
fn every_fixture_gathers_the_same_statistics_at_every_stated_parallelism() {
    let legs: [&[&str]; 4] = [
        &["--jobs", "1", "--chunk-size", "64"],
        &["--jobs", "8", "--chunk-size", "64"],
        &["--jobs", "3", "--chunk-size", "64"],
        &["--jobs", "8", "--chunk-size", "512"],
    ];
    per_fixture_sync(all_fixtures(), |fixture| {
        let dir = tempfile::tempdir().unwrap();
        let serial = dir.path().join("serial.pgdt");
        let reference = gathered_cache_of(&fixture, &serial, &["--jobs", "1"]);
        for (l, leg) in legs.iter().enumerate() {
            let got = gathered_cache_of(&fixture, &dir.path().join(format!("{l}.pgdt")), leg);
            assert_same_cache(&got, &reference, &fixture, leg);
        }
    });
}

/// **A cache back-filled with statistics is the cache one gathering `parse`
/// writes, byte for byte.** Each fixture is parsed at the metadata level, or
/// at the default group size, and then parsed again asking for every statistic at
/// [`TINY_GROUP`] bytes into the same cache, which re-reads every block —
/// serially, and split by workers at a chunk the leader cuts at. An `INSERT`
/// run is re-read too, its checkpoints placed anew at the finer size
/// (`docs/design/decisions.md`, "D181").
#[test]
fn every_fixture_backfills_to_the_cache_one_gathering_parse_writes() {
    let legs: [(&[&str], &[&str]); 2] = [
        (&["--statistics-level", "metadata"], &["--jobs", "1"]),
        (&[], &["--jobs", "8", "--chunk-size", "64"]),
    ];
    per_fixture_sync(all_fixtures(), |fixture| {
        let dir = tempfile::tempdir().unwrap();
        let gathered = dir.path().join("gathered.pgdt");
        let reference = gathered_cache_of(&fixture, &gathered, &["--jobs", "1"]);
        for (l, (first, second)) in legs.iter().enumerate() {
            let out = dir.path().join(format!("{l}-backfilled.pgdt"));
            parse_cache(&fixture, &out, first, &["--jobs", "1"]);
            let got = gathered_cache_of(&fixture, &out, second);
            assert_same_cache(&got, &reference, &fixture, second);
        }
    });
}

/// How wide one piece a leader cuts of a plain source is at the shipped chunk
/// size, which is never less than the floor `pgdt_mapping`'s `scan_region`
/// applies, one reader's charge.
///
/// **Read off the source rather than restated as a chunk count.** A piece is
/// a multiple of the read chunk and the multiple is the library's to choose,
/// so a test that spelled the product out would go quietly vacuous the next
/// time it moved: the dump below would stop clearing the floor and every leg
/// would be the serial path compared to itself.
fn plain_piece_bytes(dir: &Path) -> u64 {
    let probe = dir.join("probe.bin");
    std::fs::write(&probe, b"x").unwrap();
    let source = LocalFileSource::open(&probe).unwrap();
    let advice =
        source.partitions(0..1, SCAN_CHUNK_DEFAULT_SIZE_BYTES, pgdt_io::DEFAULT_MEMORY_BUDGET);
    let piece = advice.piece_end(0, u64::MAX);
    assert!(piece >= advice.partition_bytes(), "a piece narrower than the leader's floor");
    piece
}

/// A dump whose single `COPY` region runs well past one of the source's own
/// pieces, with the offset its data starts at.
///
/// Rows are generated until the file clears four pieces, so the leader's
/// floor — less than one `partition_bytes()` left in the file below the
/// region's data offset — is cleared by a margin rather than exactly, and four
/// workers have a piece each.
fn dump_past_the_chunk_size(dir: &Path, partition: u64) -> (PathBuf, u64) {
    let header = "SET client_encoding = 'UTF8';\n\n\
         CREATE TABLE public.wide (\n    id integer,\n    name text\n);\n\n\
         COPY public.wide (id, name) FROM stdin;\n";
    let mut file = String::from(header);
    let want = header.len() + 4 * partition as usize;
    let mut id: u64 = 1;
    while file.len() < want {
        file.push_str(&format!("{id}\trow number {id}\n"));
        id += 1;
    }
    file.push_str("\\.\n\n");
    let path = dir.join("past_the_chunk.sql");
    std::fs::write(&path, &file).unwrap();
    (path, header.len() as u64)
}

/// **The shipped configuration, run parallel.** The sweep over the plain
/// fixtures states a chunk size to get the leader to cut at all; this one
/// states only `--jobs`, over a dump big enough that `scan_region` cuts it at
/// the shipped defaults — which is the arrangement a person raising `--jobs`
/// on a real dump actually runs.
///
/// The dump is generated from the source's own piece, so it clears what the
/// piece grows to; the assertion guards the generator, which would otherwise
/// quietly degrade this into the serial path compared to itself.
#[test]
fn a_region_past_the_shipped_chunk_size_writes_the_serial_cache() {
    let dir = tempfile::tempdir().unwrap();
    let partition = plain_piece_bytes(dir.path());
    let (dump, data_offset) = dump_past_the_chunk_size(dir.path(), partition);
    let size = std::fs::metadata(&dump).unwrap().len();
    assert!(
        size - data_offset >= 4 * partition,
        "the generated dump no longer clears the leader's floor: {} data bytes against a \
         {partition}-byte piece",
        size - data_offset,
    );

    let reference = cache_of(&dump, &dir.path().join("serial.pgdt"), &["--jobs", "1"]);
    let legs: [&[&str]; 4] = [&[], &["--jobs", "4"], &["--jobs", "8"], &["--jobs", "24"]];
    for (l, leg) in legs.iter().enumerate() {
        let got = cache_of(&dump, &dir.path().join(format!("leg{l}.pgdt")), leg);
        assert_same_cache(&got, &reference, &dump, leg);
    }
}

/// `dump` compressed by `xz` with `args` beside it, as `<name>.xz`. `xz` is
/// not `mise`-pinned, so a missing binary fails with the remedy rather than
/// the test skipping (`docs/design/roadmap.md`, "A test may assume the tools
/// `mise` pins").
fn xz_beside(dump: &Path, args: &[&str]) -> PathBuf {
    let out = Command::new("xz")
        .args(args)
        .arg("-c")
        .arg(dump)
        .output()
        .expect("`xz` is not runnable, so this test cannot build its fixture; install it.");
    assert!(out.status.success(), "xz failed: {}", String::from_utf8_lossy(&out.stderr));
    let path = dump.with_extension("sql.xz");
    std::fs::write(&path, &out.stdout).unwrap();
    path
}

/// The budget the starved legs state, below one block reader of any
/// compressed dump given one: [`starved_cache_of`] asserts it.
const STARVED_BUDGET: u64 = 1 << 20;

/// **`dump` mapped by the library at eight readers on [`STARVED_BUDGET`]**,
/// below what one reader of its blocks holds, so each block is read in pieces
/// through one live decode, writing its cache to `out` at the metadata level,
/// and what it holds ([`held`]). Through the library, at a budget stated outright:
/// in `pgdt` the allowances that decline blocks this small without refusing
/// their decode are a sliver past the refusal (`docs/design/decisions.md`,
/// "D288").
async fn starved_cache_of(dump: &Path, out: &Path) -> Vec<u8> {
    let Recognized::Source(source) = pgdt_io::open(
        &Origin::local(dump),
        KnownCompression::Unknown,
        &pgdt_io::WindowStore::default(),
    )
    .await
    .unwrap() else {
        unreachable!("claiming nothing is never a mismatch");
    };
    let reader = source.parcel_decode_bytes(SCAN_CHUNK_DEFAULT_SIZE_BYTES);
    let reader = reader.expect("a compressed source states its parcel path");
    assert!(reader > STARVED_BUDGET, "one block reader fits the starved budget: {reader}");
    let run = map_file(
        CacheMode::enabled(out).open_source(source).await.unwrap(),
        ReadOptions::default(),
        &pgdt_fixtures::arranged_as(Parallelism::workers(8, STARVED_BUDGET)),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(run.interrupted.is_none(), "{}: the starved pass ran to the end", dump.display());
    held(std::fs::read(out).expect("map_file saves its cache at the path it was given"))
}

/// **A compressed dump writes one cache at every stated parallelism**, byte
/// for byte: the serial reference decodes forward, the parallel legs decode
/// whole blocks on several readers and cut at their boundaries, and the
/// budget-starved leg, the library's ([`starved_cache_of`]), reads every block
/// in pieces through one live decode — three ways of reaching the plaintext,
/// one cache. The gathering legs
/// check the statistics a cut joins across a block boundary.
///
/// The cut is asserted rather than assumed: the file must hold more blocks
/// than any leg states workers and clear the leader's floor at the source's own
/// partition, or every leg would be the serial path compared to itself.
#[tokio::test]
async fn an_xz_dump_writes_the_serial_cache_at_every_stated_parallelism() {
    let dir = tempfile::tempdir().unwrap();
    let partition = plain_piece_bytes(dir.path());
    let (dump, data_offset) = dump_past_the_chunk_size(dir.path(), partition);
    let xz = xz_beside(&dump, &["-0", "--block-size=1MiB"]);

    let source = CompressedFileSource::open(&xz).unwrap();
    let index = source.dump().compression_index().expect("an `.xz` source has an index");
    let whole = 0..index.uncompressed_size();
    let advice =
        source.partitions(whole, SCAN_CHUNK_DEFAULT_SIZE_BYTES, pgdt_io::DEFAULT_MEMORY_BUDGET);
    assert!(index.pallet_count() > 8, "{} blocks", index.pallet_count());
    assert!(
        index.uncompressed_size() - data_offset >= 2 * advice.partition_bytes(),
        "the generated dump no longer clears the leader's floor on `.xz`: {} data bytes \
         against a {}-byte partition",
        index.uncompressed_size() - data_offset,
        advice.partition_bytes(),
    );

    let reference = cache_of(&xz, &dir.path().join("xz-serial.pgdt"), &["--jobs", "1"]);
    // The recommendation, the cores capped at the block count, first.
    let legs: [&[&str]; 3] = [&[], &["--jobs", "4"], &["--jobs", "8"]];
    for (l, leg) in legs.iter().enumerate() {
        let got = cache_of(&xz, &dir.path().join(format!("xz-{l}.pgdt")), leg);
        assert_same_cache(&got, &reference, &xz, leg);
    }
    let starved = starved_cache_of(&xz, &dir.path().join("xz-starved.pgdt")).await;
    assert_same_cache(&starved, &reference, &xz, &["starved"]);

    let reference = gathered_cache_of(&xz, &dir.path().join("xz-gathered.pgdt"), &["--jobs", "1"]);
    let got = gathered_cache_of(&xz, &dir.path().join("xz-gathered-8.pgdt"), &["--jobs", "8"]);
    assert_same_cache(&got, &reference, &xz, &["--jobs", "8"]);
}

/// A dump of `tables` tables of about `table_bytes` each, as its text.
fn dump_text(tables: usize, table_bytes: usize) -> String {
    let mut plain = String::from("SET client_encoding = 'UTF8';\n\n");
    for t in 0..tables {
        plain.push_str(&format!(
            "CREATE TABLE public.t{t} (\n    id integer,\n    name text\n);\n\n\
             COPY public.t{t} (id, name) FROM stdin;\n"
        ));
        let start = plain.len();
        let mut id: u64 = 1;
        while plain.len() - start < table_bytes {
            plain.push_str(&format!("{id}\trow {id} of table {t}\n"));
            id += 1;
        }
        plain.push_str("\\.\n\n");
    }
    plain
}

/// A dump of `tables` tables of about `table_bytes` each ([`dump_text`]),
/// compressed as one gzip member by `flate2`, flushed every 256 KiB so its
/// deflate blocks end whatever backend `flate2` is built over — a member of
/// many pallets at the shipped spacing.
fn gzip_dump_of(dir: &Path, tables: usize, table_bytes: usize) -> PathBuf {
    let plain = dump_text(tables, table_bytes);
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    for piece in plain.as_bytes().chunks(256 * 1024) {
        encoder.write_all(piece).unwrap();
        encoder.flush().unwrap();
    }
    let path = dir.join("many_pallets.sql.gz");
    std::fs::write(&path, encoder.finish().unwrap()).unwrap();
    path
}

/// A source that asks its run to stop once a read reaches `after`: an
/// interruption at a place the test chooses, its reads, extent and cuts the
/// source's own, and what it does not name, its blocking read among them, the
/// trait's default.
struct StopAfter {
    inner: Arc<dyn ByteRangeSource>,
    after: u64,
    cancel: CancellationToken,
}

impl StopAfter {
    fn note(&self, offset: u64) {
        if offset >= self.after {
            self.cancel.cancel();
        }
    }
}

impl ByteRangeSource for StopAfter {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        self.note(offset);
        self.inner.read_range(offset, len)
    }
    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        self.note(offset);
        self.inner.read_at_most(offset, len)
    }
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        self.inner.extent()
    }
    fn hint_cancellation(&self, cancel: CancellationToken) {
        self.inner.hint_cancellation(cancel);
    }
    fn partitions(
        &self,
        range: std::ops::Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> pgdt_io::Partitioning {
        self.inner.partitions(range, chunk, budget)
    }
    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        self.inner.complete_reads()
    }
}

/// `dump`'s first pass run in the library to the first read at or past
/// `after`, where its run is asked to stop and saves what it holds to
/// `cache` — the state an interrupted `pgdt parse` leaves — and the
/// compression index it saved.
async fn interrupted_at(dump: &Path, cache: &Path, after: u64) -> CompressionIndex {
    let origin = Origin::local(dump);
    let Recognized::Source(source) =
        pgdt_io::open(&origin, KnownCompression::Unknown, &pgdt_io::WindowStore::default())
            .await
            .unwrap()
    else {
        unreachable!("claiming nothing is never a mismatch");
    };
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let dump = source.dump().clone();
    let source = source.wrap(|inner| Arc::new(StopAfter { inner, after, cancel: stop }));
    let run = map_file(
        CacheMode::enabled(cache).open_source(source).await.unwrap(),
        ReadOptions::default(),
        &pgdt_fixtures::arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &cancel,
    )
    .await
    .unwrap();
    assert_eq!(run.interrupted, Some(StoppedIn::Mapping), "the pass stops where it was asked to");
    dump.compression_index().expect("a first pass answers its index")
}

/// **A gzip dump writes one cache however its first pass ran**, byte for
/// byte: serially, inflating ahead in parallel under the cores the file
/// recommends and under a stated `--jobs`, its scan one partition where nothing
/// is gathered and shared where something is, at a chunk that ends nowhere in particular, and resumed by
/// `pgdt parse`, serially and in parallel, from a pass interrupted after its
/// first checkpoint past the start — before the interrupted map's watermark
/// and after it. Checkpoints are placed by the file alone, so the index, its
/// windows and the map are the uninterrupted pass's.
#[tokio::test]
async fn a_gzip_dump_writes_one_cache_however_its_first_pass_ran() {
    let dir = tempfile::tempdir().unwrap();
    let dump = gzip_dump_of(dir.path(), 6, 10 << 20);
    let reference = cache_of(&dump, &dir.path().join("gz-serial.pgdt"), &["--jobs", "1"]);
    let saved = pgdt_dump::cache::OfflineCache::new(dir.path().join("gz-serial.pgdt"));
    let pgdt_dump::cache::CacheStatus::Loaded(saved) = saved.load().await.unwrap() else {
        panic!("a parse saves a cache");
    };
    let shape = saved.compression.expect("a gzip cache records its compression");
    assert!(
        saved.is_complete() && shape.pallets > 2,
        "{} pallets: {}",
        shape.pallets,
        serde_json::to_string(&saved.compression_index).unwrap()
    );

    let legs: [&[&str]; 3] = [&[], &["--jobs", "8"], &["--jobs", "1", "--chunk-size", "4099"]];
    for (l, leg) in legs.iter().enumerate() {
        let got = cache_of(&dump, &dir.path().join(format!("gz-{l}.pgdt")), leg);
        assert_same_cache(&got, &reference, &dump, leg);
    }

    for (n, after) in [(25u64 << 20), (45 << 20)].into_iter().enumerate() {
        for jobs in ["1", "8"] {
            let cache = dir.path().join(format!("gz-resumed-{n}-{jobs}.pgdt"));
            let partial = interrupted_at(&dump, &cache, after).await;
            assert!(matches!(partial, CompressionIndex::Gzip(_)), "{partial:?}");
            assert!(!partial.is_complete() && partial.pallet_count() >= 1, "stopped at {after}");
            let got = cache_of(&dump, &cache, &["--jobs", jobs]);
            let leg = ["resumed", &after.to_string(), "--jobs", jobs];
            assert_same_cache(&got, &reference, &dump, &leg);
        }
    }
    assert_a_shared_first_pass_writes_the_serial_cache(&dump, dir.path(), 25 << 20).await;
}

/// **An lz4 dump writes one cache however its first pass ran**, byte for
/// byte, as a gzip member does: serially under the one worker it
/// recommends and under a stated `--jobs`, its decode serial — every leg's
/// started line says so — and its scan one partition where nothing is gathered
/// and shared where something is, at a chunk that ends nowhere in particular, and resumed by `pgdt parse` from a pass
/// interrupted after its first checkpoint past the start — before the
/// interrupted map's watermark and after it. Checkpoints are placed by the
/// file alone, so the index, its windows and the map are the uninterrupted
/// pass's.
#[tokio::test]
async fn an_lz4_dump_writes_one_cache_however_its_first_pass_ran() {
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("many_pallets.sql.lz4");
    std::fs::write(&dump, lz4_frame(dump_text(6, 10 << 20).as_bytes())).unwrap();
    let reference =
        serial_frame_cache_of(&dump, &dir.path().join("lz4-serial.pgdt"), &["--jobs", "1"]);
    let saved = pgdt_dump::cache::OfflineCache::new(dir.path().join("lz4-serial.pgdt"));
    let pgdt_dump::cache::CacheStatus::Loaded(saved) = saved.load().await.unwrap() else {
        panic!("a parse saves a cache");
    };
    let shape = saved.compression.expect("an lz4 cache records its compression");
    assert!(
        saved.is_complete() && shape.container == "lz4" && shape.pallets > 2,
        "{} pallets: {}",
        shape.pallets,
        serde_json::to_string(&saved.compression_index).unwrap()
    );

    let legs: [&[&str]; 3] = [&[], &["--jobs", "8"], &["--jobs", "1", "--chunk-size", "4099"]];
    for (l, leg) in legs.iter().enumerate() {
        let got = serial_frame_cache_of(&dump, &dir.path().join(format!("lz4-{l}.pgdt")), leg);
        assert_same_cache(&got, &reference, &dump, leg);
    }

    for (n, after) in [(25u64 << 20), (45 << 20)].into_iter().enumerate() {
        for jobs in ["1", "8"] {
            let cache = dir.path().join(format!("lz4-resumed-{n}-{jobs}.pgdt"));
            let partial = interrupted_at(&dump, &cache, after).await;
            assert!(matches!(partial, CompressionIndex::Lz4(_)), "{partial:?}");
            assert!(!partial.is_complete() && partial.pallet_count() >= 1, "stopped at {after}");
            let got = serial_frame_cache_of(&dump, &cache, &["--jobs", jobs]);
            let leg = ["resumed", &after.to_string(), "--jobs", jobs];
            assert_same_cache(&got, &reference, &dump, &leg);
        }
    }
    assert_a_shared_first_pass_writes_the_serial_cache(&dump, dir.path(), 25 << 20).await;
}

/// **A zstd dump writes one cache however its first pass ran**, byte for
/// byte, as an lz4 frame does: serially under the one worker it
/// recommends and under a stated `--jobs`, its decode serial — every leg's
/// started line says so — and its scan one partition where nothing is gathered
/// and shared where something is, at a chunk that ends nowhere in particular, and resumed by `pgdt parse` from a pass
/// interrupted after its first checkpoint past the start — before the
/// interrupted map's watermark and after it. Checkpoints are placed by the
/// file alone, so the index, its windows and the map are the uninterrupted
/// pass's.
#[tokio::test]
async fn a_zstd_dump_writes_one_cache_however_its_first_pass_ran() {
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("many_pallets.sql.zst");
    std::fs::write(&dump, zstd_frame(dump_text(6, 10 << 20).as_bytes())).unwrap();
    let reference =
        serial_frame_cache_of(&dump, &dir.path().join("zstd-serial.pgdt"), &["--jobs", "1"]);
    let saved = pgdt_dump::cache::OfflineCache::new(dir.path().join("zstd-serial.pgdt"));
    let pgdt_dump::cache::CacheStatus::Loaded(saved) = saved.load().await.unwrap() else {
        panic!("a parse saves a cache");
    };
    let shape = saved.compression.expect("a zstd cache records its compression");
    assert!(
        saved.is_complete() && shape.container == "zstd" && shape.pallets > 2,
        "{} pallets: {}",
        shape.pallets,
        serde_json::to_string(&saved.compression_index).unwrap()
    );

    let legs: [&[&str]; 3] = [&[], &["--jobs", "8"], &["--jobs", "1", "--chunk-size", "4099"]];
    for (l, leg) in legs.iter().enumerate() {
        let got = serial_frame_cache_of(&dump, &dir.path().join(format!("zstd-{l}.pgdt")), leg);
        assert_same_cache(&got, &reference, &dump, leg);
    }

    for (n, after) in [(25u64 << 20), (45 << 20)].into_iter().enumerate() {
        for jobs in ["1", "8"] {
            let cache = dir.path().join(format!("zstd-resumed-{n}-{jobs}.pgdt"));
            let partial = interrupted_at(&dump, &cache, after).await;
            assert!(matches!(partial, CompressionIndex::Zstd(_)), "{partial:?}");
            assert!(!partial.is_complete() && partial.pallet_count() >= 1, "stopped at {after}");
            let got = serial_frame_cache_of(&dump, &cache, &["--jobs", jobs]);
            let leg = ["resumed", &after.to_string(), "--jobs", jobs];
            assert_same_cache(&got, &reference, &dump, &leg);
        }
    }
    assert_a_shared_first_pass_writes_the_serial_cache(&dump, dir.path(), 25 << 20).await;
}

/// **A dump read over HTTP writes one cache however many readers a stated count
/// shares its first pass among**, byte for byte, and fetches no more of the object
/// than one reader does: a gzip, zstd or lz4 one, of `COPY` blocks and of `INSERT`
/// runs (`docs/design/decisions.md`, "D344", "D345").
#[test]
fn a_remote_dump_writes_one_cache_however_its_first_pass_was_shared() {
    let blocks = dump_text(3, 8 << 20);
    let mut runs = String::from("SET standard_conforming_strings = on;\n\n");
    for t in 0..2 {
        runs.push_str(&format!(
            "CREATE TABLE public.r{t} (\n    id integer,\n    name text\n);\n\n"
        ));
        for id in 0..150_000 {
            runs.push_str(&format!("INSERT INTO public.r{t} VALUES ({id}, 'row {id}');\n"));
        }
        runs.push_str("\n\n");
    }
    for (what, text) in [("blocks", &blocks), ("runs", &runs)] {
        let gzip = {
            let mut encoder = flate2::write::GzEncoder::new(Vec::new(), Default::default());
            encoder.write_all(text.as_bytes()).unwrap();
            encoder.finish().unwrap()
        };
        let files = [
            ("gz", gzip),
            ("zst", zstd_frame(text.as_bytes())),
            ("lz4", lz4_frame(text.as_bytes())),
        ];
        for (codec, bytes) in files {
            let dir = tempfile::tempdir().unwrap();
            let oracle = Oracle::serving(bytes.clone()).start();
            let url = oracle.url_for(&format!("{what}.sql.{codec}"));
            let url = Path::new(&url);
            let level = ["--statistics-level", "data"];
            let mut reference = None;
            for jobs in ["1", "2", "3", "8"] {
                let (leg, before) = (["--jobs", jobs], oracle.request_count());
                let (got, said) = parse_said(url, &dir.path().join(jobs), &level, &leg);
                let at = format!("{}, {jobs} jobs", url.display());
                assert!(!said.contains("scan arrangement"), "{at}: not shared: {said}");
                let ranged = |request: &common::oracle::Request| {
                    let (from, to) = request.range()?.strip_prefix("bytes=")?.split_once('-')?;
                    Some(to.parse::<usize>().ok()? + 1 - from.parse::<usize>().ok()?)
                };
                // The probe's is the first of them.
                let after =
                    oracle.requests()[before + 1..].iter().filter_map(ranged).sum::<usize>();
                let (cache, one_s) = reference.get_or_insert_with(|| (got.clone(), after));
                assert_same_cache(&got, cache, url, &leg);
                // One's reads each statement's text back once its pass is over (`KD136`).
                assert!(after <= *one_s, "{at}: {after} bytes fetched, one reader's {one_s}");
            }
        }
    }
}

/// **An archive writes one cache however many readers share the pass over its
/// widest entry**, byte for byte, that entry's index and where a read enters its
/// chunks among it (`docs/design/decisions.md`, "D345"), or cut one no pass
/// indexes: of a `COPY` block and of an `INSERT` run.
#[tokio::test]
async fn an_archive_writes_one_cache_however_its_entry_was_shared() {
    use pgdt_fixtures::{EntryMethod, WideRows, WideStored, wide_archive};
    let gzip = WideStored::Custom(EntryMethod::Gzip);
    let zstd = WideStored::Custom(EntryMethod::Zstd);
    let [lz4, gz] = [".lz4", ".gz"].map(WideStored::Directory);
    let compressed = [gzip, zstd, lz4, gz];
    // Past two pallets each, so that an index holds a place inside its entry.
    let copy = compressed.map(|stored| (stored, (WideRows::Copy, 3_000_000)));
    let bare = [WideStored::Directory(""), WideStored::Tar];
    let runs = compressed.into_iter().chain(bare);
    let runs = runs.map(|stored| (stored, (WideRows::Inserts, 1_000_000)));
    for (stored, rows) in copy.into_iter().chain(runs) {
        let dir = tempfile::tempdir().unwrap();
        let path = wide_archive(dir.path(), stored, rows, |stream| stream).await;
        let data = |jobs: &str| {
            let out = dir.path().join(format!("{jobs}.pgdt"));
            parse_cache(&path, &out, &["--statistics-level", "data"], &["--jobs", jobs])
        };
        let reference = data("1");
        for jobs in ["2", "3", "8"] {
            assert_same_cache(&data(jobs), &reference, &path, &["data", "--jobs", jobs]);
        }
    }
}

/// **`--checkpoint-budget none` leaves out every place that takes any of the
/// cache, and a cache keeps the budget it was begun under**: a gzip member, an
/// lz4 frame and a zstd one are each one pallet then, of the parcels the default
/// makes pallets, warned as the budget's doing
/// and not their writer's, and read what they read otherwise; and a `parse`
/// stating it over a cache begun under the default says so and writes the cache
/// the default does (`docs/design/decisions.md`, "D319").
#[tokio::test]
async fn a_cache_keeps_the_checkpoint_budget_it_was_begun_under() {
    const NONE: [&str; 2] = ["--checkpoint-budget", "none"];
    let dir = tempfile::tempdir().unwrap();
    let text = dump_text(6, 10 << 20);
    let (lz4, zstd) = (dir.path().join("pallets.sql.lz4"), dir.path().join("pallets.sql.zst"));
    std::fs::write(&lz4, lz4_frame(text.as_bytes())).unwrap();
    std::fs::write(&zstd, zstd_frame(text.as_bytes())).unwrap();
    for dump in [gzip_dump_of(dir.path(), 6, 10 << 20), lz4, zstd] {
        let at = dump.display().to_string();
        let path = |name: &str| PathBuf::from(format!("{at}.{name}.pgdt"));
        let metadata = ["--statistics-level", "metadata"];
        let (by_default, said) = parse_said(&dump, &path("default"), &metadata, &[]);
        assert!(!said.contains("another budget"), "{at}: {said}");
        let (_, said) = parse_said(&dump, &path("none"), &metadata, &NONE);
        assert!(!said.contains("another budget"), "{at}: {said}");

        let rows = |cache: &Path, extra: &[&str]| {
            let cache = cache.to_str().unwrap();
            let args = ["query", "--source", &at, "--table", "public.t3", "--cache", cache];
            let output = run(&[&args[..], extra].concat());
            assert!(output.status.success(), "{at}: {output:?}");
            output.stdout
        };
        let info = |name: &str| {
            let cache = path(name);
            let args = ["info", "--cache", cache.to_str().unwrap(), "--json", "--detail"];
            let output = run(&args);
            assert!(output.status.success(), "{at}: {output:?}");
            serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
        };
        // Every place the spacing owes is a parcel's end, kept or left out.
        for (name, pallets, left_out) in [("default", 3, 0), ("none", 1, 2)] {
            let info = info(name);
            assert_eq!(info["compression"]["pallets"], pallets, "{at}, {name}");
            assert_eq!(info["compression"]["parcels"], 3, "{at}, {name}");
            let index = info["compression_index"].as_object().unwrap().values().next().unwrap();
            assert_eq!(index["spend"]["passed_over"], left_out, "{at}, {name}: {index}");
            let warned = info["diagnostics"].as_array().unwrap().iter().any(|diagnostic| {
                diagnostic["kind"]["NonSeekableCompressedSource"]["passed_over"] == 2
            });
            assert_eq!(warned, left_out > 0, "{at}, {name}: {}", info["diagnostics"]);
        }
        let expected = rows(&path("default"), &[]);
        assert!(expected.len() > 1 << 20, "{at}: {} bytes of rows", expected.len());
        assert!(rows(&path("none"), &[]) == expected, "{at}: through one pallet");
        assert!(rows(&path("cold"), &NONE) == expected, "{at}: cold");

        interrupted_at(&dump, &path("resumed"), 45 << 20).await;
        let (resumed, said) = parse_said(&dump, &path("resumed"), &metadata, &NONE);
        assert!(
            said.contains("another budget") && said.contains("begun=10% stated=none"),
            "{said}"
        );
        assert_same_cache(&resumed, &by_default, &dump, &NONE);
    }
}

/// **A BGZF dump writes the serial cache at every stated parallelism**, byte
/// for byte, as an `.xz` one does: its index is walked at open, so the
/// serial reference reads it forward pallet by pallet, the parallel legs decode
/// whole pallets on several readers and cut at their boundaries, and the
/// budget-starved leg, the library's ([`starved_cache_of`]), reads each pallet
/// in pieces through one live decode.
///
/// The cut is asserted rather than assumed: the walk must find more pallets than
/// one at the shipped spacing, each of whole members.
#[tokio::test]
async fn a_bgzf_dump_writes_the_serial_cache_at_every_stated_parallelism() {
    let dir = tempfile::tempdir().unwrap();
    let mut writer = noodles_bgzf::io::Writer::new(Vec::new());
    writer.write_all(dump_text(6, 10 << 20).as_bytes()).unwrap();
    let dump = dir.path().join("many_pallets.sql.bgz");
    std::fs::write(&dump, writer.finish().unwrap()).unwrap();

    let source = CompressedFileSource::open(&dump).unwrap();
    let Some(CompressionIndex::Gzip(index)) = source.dump().compression_index() else {
        panic!("a BGZF file opens over its walked gzip index");
    };
    assert!(index.pallet_count() > 2, "{} pallets", index.pallet_count());
    assert!(index.member_count() > 100 * index.pallet_count(), "{} members", index.member_count());

    let reference = cache_of(&dump, &dir.path().join("bgz-serial.pgdt"), &["--jobs", "1"]);
    let legs: [&[&str]; 2] = [&[], &["--jobs", "8"]];
    for (l, leg) in legs.iter().enumerate() {
        let got = cache_of(&dump, &dir.path().join(format!("bgz-{l}.pgdt")), leg);
        assert_same_cache(&got, &reference, &dump, leg);
    }
    let starved = starved_cache_of(&dump, &dir.path().join("bgz-starved.pgdt")).await;
    assert_same_cache(&starved, &reference, &dump, &["starved"]);
}

/// **A seekable zstd dump writes the serial cache at every stated
/// parallelism**, byte for byte, as a BGZF one does: its index is read off
/// its seek table at open, so the serial reference reads it forward pallet by
/// pallet, the parallel legs decode whole pallets on several readers and cut at
/// their boundaries, and the budget-starved leg, the library's
/// ([`starved_cache_of`]), reads each pallet in pieces through one live decode.
///
/// The cut is asserted rather than assumed: the table must give more pallets
/// than one at the shipped spacing, each of whole frames, as `zeekstd` wrote
/// them.
#[tokio::test]
async fn a_seekable_zstd_dump_writes_the_serial_cache_at_every_stated_parallelism() {
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("many_pallets.sql.zst");
    std::fs::write(&dump, zstd_seekable(dump_text(6, 10 << 20).as_bytes(), 2 << 20, None)).unwrap();

    let source = CompressedFileSource::open(&dump).unwrap();
    let Some(CompressionIndex::Zstd(index)) = source.dump().compression_index() else {
        panic!("a seekable zstd file opens over the index its table gives");
    };
    assert!(index.is_from_seek_table(), "read off its table, not passed");
    assert!(index.pallet_count() > 2, "{} pallets", index.pallet_count());
    assert!(
        index.frame_count() > 4 * index.pallet_count() as u64,
        "{} frames",
        index.frame_count()
    );

    let reference = cache_of(&dump, &dir.path().join("zst-serial.pgdt"), &["--jobs", "1"]);
    let legs: [&[&str]; 2] = [&[], &["--jobs", "8"]];
    for (l, leg) in legs.iter().enumerate() {
        let got = cache_of(&dump, &dir.path().join(format!("zst-{l}.pgdt")), leg);
        assert_same_cache(&got, &reference, &dump, leg);
    }
    let starved = starved_cache_of(&dump, &dir.path().join("zst-starved.pgdt")).await;
    assert_same_cache(&starved, &reference, &dump, &["starved"]);
}
