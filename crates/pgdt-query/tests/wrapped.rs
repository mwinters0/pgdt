//! **A table read out of an archive inside a compression of the whole file is
//! its plain twin's** (`docs/design/decisions.md`, "D316"): each table of a
//! tar and of a `--format=custom` archive of uncompressed entries, stating its
//! places and as a pipe takes it, under gzip, `.xz`, zstd and lz4, cold — the
//! archive met by the query's own scan — and over a complete map, read by one
//! reader and by four; and one long enough to be cut among them cut where the
//! compressed file's pallets start.

mod common;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use arrow::array::RecordBatch;
use arrow::compute::concat_batches;
use futures::StreamExt;
use pgdt_codec::SchemaMode;
use pgdt_core::Error;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_io::OwnedSource;
use pgdt_io::{
    ByteRangeSource, CompressedFileSource, CompressionIndex, Extent, LocalFileSource, Origin,
    Partitioning, ReadingRun, Recommendation, WorkerMemory,
};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{MapRun, map_file};
use pgdt_model::{EntryData, PostgresInvalidValues};
use pgdt_query::{Dump, QueryOptions, ScanExtent, Table};
use tokio_util::sync::CancellationToken;

use common::{
    WHOLE_FILE_SUFFIXES, archive_fixture, arranged, compressed_as, mapped, selector, tar_fixture,
    tar_members, tar_of, unplaced_archive,
};

/// Every row of `table`, in file order, read by `jobs` readers, as one batch,
/// or which refusal the read made.
async fn rows(table: &Table, jobs: usize) -> Result<RecordBatch, String> {
    let read = async {
        let read = ReadOptions::default().with_chunk_size(1 << 10);
        let plan = table.plan(read, QueryOptions::default(), &arranged(jobs))?;
        let batches: Vec<_> = plan.in_file_order(8192).collect().await;
        let batches = batches.into_iter().collect::<pgdt_core::Result<Vec<RecordBatch>>>()?;
        Ok::<_, Error>(concat_batches(plan.resolved_schema().schema(), &batches).unwrap())
    };
    read.await.map_err(|error| format!("{error}"))
}

/// The table `name` of the file at `path`, opened as `pgdt query` opens it,
/// with no cache, and mapped until its table is settled.
async fn cold(path: &Path, name: &str) -> Table {
    let opened = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
    let (read, token) = (ReadOptions::default(), CancellationToken::new());
    let (selected, arrangement) = (selector(name), arranged(1));
    let extent = ScanExtent::UntilTargetSettled;
    let settled =
        Table::settle(opened, &selected, read, &arrangement, extent, SchemaMode::Typed, &token);
    settled.await.unwrap().unwrap()
}

/// The file at `path` opened with no cache and parsed whole.
async fn whole(path: &Path) -> Dump {
    let opened = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
    let (read, token) = (ReadOptions::default(), CancellationToken::new());
    let invalid = PostgresInvalidValues::Default;
    let request = StatisticsRequest::default();
    let run = map_file(opened, read, &arranged(1), invalid, &request, &token).await.unwrap();
    Dump::mapped(run).await.unwrap()
}

/// The archive `bytes`, its entries' places stated, as a pipe takes it.
async fn piped(bytes: &[u8]) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.dump");
    std::fs::write(&path, bytes).unwrap();
    let opened = CacheMode::DISABLED.open(&Origin::local(&path)).await.unwrap();
    let archive = opened.contents.unwrap().index.archive.unwrap();
    let place = |entry: &pgdt_model::ArchiveEntry| match entry.data {
        EntryData::At(at) => Some(at),
        _ => None,
    };
    unplaced_archive(bytes, &archive.entries.iter().filter_map(place).collect::<Vec<_>>())
}

fn local(path: &Path) -> OwnedSource {
    LocalFileSource::open(path).unwrap().into()
}

/// **Each table of each archive answers under each whole-file compression as
/// its plain twin's does**, cold and over its whole map, by one reader and by
/// four.
#[tokio::test]
async fn every_table_of_a_wrapped_archive_reads_as_its_plain_twin_s() {
    let (mut tables, mut read) = (0, 0);
    for version in [13, 16, 18] {
        let custom = archive_fixture(version, "edge_cases", "custom-uncompressed").0;
        let bytes = std::fs::read(&custom).unwrap();
        let tar = |flag_set| std::fs::read(tar_fixture(version, "edge_cases", flag_set)).unwrap();
        let archives = [
            ("tar", tar("tar"), "default"),
            ("tar-inserts", tar("tar-inserts"), "inserts"),
            ("custom", bytes.clone(), "default"),
            ("custom to a pipe", piped(&bytes).await, "default"),
        ];
        for (shape, bytes, twin) in archives {
            let (at, twin): (String, PathBuf) =
                (format!("{version} {shape}"), common::fixture(version, "edge_cases", twin));
            let plain = mapped(local(&twin), &StatisticsRequest::default()).await;
            for suffix in WHOLE_FILE_SUFFIXES {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join(format!("a{suffix}"));
                std::fs::write(&path, compressed_as(&bytes, suffix)).unwrap();
                let whole = whole(&path).await;
                for name in plain.tables() {
                    let qualified = name.qualified_name();
                    let at = format!("{at} under {suffix}: {qualified}");
                    let expected =
                        rows(&plain.table(&selector(&qualified)).unwrap().unwrap(), 1).await;
                    let own = [
                        cold(&path, &qualified).await,
                        whole.table(&selector(&qualified)).unwrap().unwrap(),
                    ];
                    for (table, jobs) in own.iter().flat_map(|table| [(table, 1), (table, 4)]) {
                        assert_eq!(rows(table, jobs).await, expected, "{at}, {jobs}");
                    }
                    (tables, read) =
                        (tables + 1, read + expected.map_or(0, |rows| rows.num_rows()));
                }
            }
        }
    }
    assert!(tables > 250 && read > 5_000, "{tables}, {read}");
}

/// A compressed file telling where each read of its plaintext started.
struct Recorded {
    file: CompressedFileSource,
    reads: Mutex<Vec<u64>>,
}

/// A compressed file's, whose pools are its own.
impl pgdt_io::Ownerless for Recorded {}

type Reading<'a, T> = Pin<Box<dyn Future<Output = pgdt_core::Result<T>> + Send + 'a>>;

impl ByteRangeSource for Recorded {
    fn read_range(&self, offset: u64, len: usize) -> Reading<'_, bytes::Bytes> {
        self.reads.lock().unwrap().push(offset);
        self.file.read_range(offset, len)
    }
    fn read_at_most(&self, offset: u64, len: usize) -> Reading<'_, bytes::Bytes> {
        self.reads.lock().unwrap().push(offset);
        self.file.read_at_most(offset, len)
    }
    fn extent(&self) -> Reading<'_, Extent> {
        self.file.extent()
    }
    fn modified(&self) -> Reading<'_, Option<std::time::SystemTime>> {
        self.file.modified()
    }
    fn stored_size(&self) -> Reading<'_, u64> {
        self.file.stored_size()
    }
    fn compression_index(&self) -> Option<CompressionIndex> {
        self.file.compression_index()
    }
    fn partitions(&self, range: std::ops::Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        self.file.partitions(range, chunk, budget)
    }
    fn parcel_decode_bytes(&self, chunk: usize) -> Option<u64> {
        self.file.parcel_decode_bytes(chunk)
    }
    fn default_workers(&self) -> Recommendation {
        self.file.default_workers()
    }
    fn default_worker_memory(&self, chunk: usize) -> Option<WorkerMemory> {
        self.file.default_worker_memory(chunk)
    }
    fn hint_read_size(&self, len: usize) {
        self.file.hint_read_size(len);
    }
    fn hint_run(&self, run: ReadingRun, reading: bool) {
        self.file.hint_run(run, reading);
    }
}

fn recorded(path: &Path) -> Arc<Recorded> {
    let file = CompressedFileSource::open(path).unwrap();
    Arc::new(Recorded { file, reads: Mutex::default() })
}

/// What `source` reads, parsed whole by `jobs` readers of 1,000 bytes a read.
async fn parsed(source: &Arc<Recorded>, jobs: usize) -> MapRun {
    let opened =
        CacheMode::DISABLED.open_source(OwnedSource::ownerless(Arc::clone(source))).await.unwrap();
    let (read, token) = (ReadOptions::default().with_chunk_size(1000), CancellationToken::new());
    let (invalid, request) = (PostgresInvalidValues::Default, StatisticsRequest::default());
    map_file(opened, read, &arranged(jobs), invalid, &request, &token).await.unwrap()
}

/// `bytes` through `xz` in blocks of 64 KiB, its dictionary no larger, so that
/// a reader's whole charge is a few of them.
fn in_small_blocks(bytes: &[u8]) -> tempfile::NamedTempFile {
    let plain = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(plain.path(), bytes).unwrap();
    let out = std::process::Command::new("xz")
        .args(["--block-size=65536", "--lzma2=dict=64KiB", "-c"])
        .arg(plain.path())
        .output()
        .expect("`xz` is not runnable, so this test cannot build its fixture; install it.");
    assert!(out.status.success(), "xz failed: {}", String::from_utf8_lossy(&out.stderr));
    let compressed = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(compressed.path(), out.stdout).unwrap();
    compressed
}

/// **A table of a compressed tar is cut among its readers where the file's
/// pallets start**, a parse's and a query's alike, its member further into the
/// tar than it is long for every one but the first: the pieces' first reads
/// are at those starts, and the map and the rows are one reader's.
#[tokio::test]
async fn a_compressed_tar_s_tables_are_cut_at_its_pallets() {
    let fixture = std::fs::read(tar_fixture(16, "edge_cases", "tar")).unwrap();
    // Each table's rows over again until they cross several pallets.
    let mut members = tar_members(&fixture);
    for (_, data) in members.iter_mut().filter(|(name, _)| name != "toc.dat") {
        let Some(end) = data.windows(3).rposition(|three| three == b"\\.\n") else { continue };
        let (rows, tail) = (data[..end].to_vec(), data[end..].to_vec());
        if !rows.is_empty() {
            *data = [rows.repeat((600 << 10) / rows.len()), tail].concat();
        }
    }
    let bytes = tar_of(&members, true);
    let compressed = in_small_blocks(&bytes);
    let one = parsed(&recorded(compressed.path()), 1).await.index;
    let source = recorded(compressed.path());
    let run = parsed(&source, 4).await;
    assert!(run.index == one, "a parse by four is one reader's");

    let pallets: Vec<u64> = match source.compression_index() {
        Some(CompressionIndex::Xz(table)) => {
            table.block_ranges().map(|pallet| pallet.start).collect()
        }
        other => panic!("{other:?}"),
    };
    // Where each table's member's data lies, and the pallet starts inside it.
    let (mut at, mut tables) = (0u64, Vec::new());
    let archive = one.archive.as_deref().unwrap();
    for (name, data) in &members {
        let (start, size) = (at + 512, data.len() as u64);
        at = start + size.next_multiple_of(512);
        let entry = archive.entries.iter().find(|e| *name == format!("{}.dat", e.name.dump_id));
        if let Some(table) = entry.and_then(|entry| entry.name.table.clone()) {
            let inside: Vec<u64> = pallets
                .iter()
                .copied()
                .filter(|pallet| (start + 1..start + size).contains(pallet))
                .collect();
            if inside.len() > 8 {
                tables.push((table, start > size, inside));
            }
        }
    }
    let further = tables.iter().filter(|(_, further, _)| *further).count();
    assert!(further > 3, "{further} of {} tables", tables.len());
    let begun = |inside: &[u64]| {
        let reads = source.reads.lock().unwrap();
        inside.iter().filter(|pallet| reads.contains(pallet)).count()
    };
    // A window of four pieces begins three of them at a pallet's start, and one
    // where the last window ended.
    for (table, _, inside) in &tables {
        let begun = begun(inside);
        assert!(begun * 2 > inside.len(), "{table}: {begun} of {} pallets", inside.len());
    }

    let tar = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tar.path(), &bytes).unwrap();
    let bare = mapped(local(tar.path()), &StatisticsRequest::default()).await;
    let dump = Dump::mapped(run).await.unwrap();
    for (table, _, inside) in &tables {
        source.reads.lock().unwrap().clear();
        let own = dump.table(&selector(table)).unwrap().unwrap();
        let expected = rows(&bare.table(&selector(table)).unwrap().unwrap(), 1).await.unwrap();
        assert!(rows(&own, 4).await.unwrap() == expected, "{table}");
        let begun = begun(inside);
        assert!(begun >= 3, "{table}: {begun} of a query's four sub-streams");
    }
}
