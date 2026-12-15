//! **A table read out of an archive inside a compression of the whole file is
//! its plain twin's** (`docs/design/decisions.md`, "D316"): each table of a
//! tar and of a `--format=custom` archive of uncompressed entries, stating its
//! places and as a pipe takes it, under gzip, `.xz`, zstd and lz4, cold — the
//! archive met by the query's own scan — and over a complete map, read by one
//! reader and by four.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::RecordBatch;
use arrow::compute::concat_batches;
use futures::StreamExt;
use pgdt_codec::SchemaMode;
use pgdt_core::Error;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_io::{ByteRangeSource, LocalFileSource, Origin};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::{EntryData, PostgresInvalidValues};
use pgdt_query::{Dump, QueryOptions, ScanExtent, Table};
use tokio_util::sync::CancellationToken;

use common::{
    WHOLE_FILE_SUFFIXES, archive_fixture, arranged, compressed_as, mapped, selector, tar_fixture,
    unplaced_archive,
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

fn local(path: &Path) -> Arc<dyn ByteRangeSource> {
    Arc::new(LocalFileSource::open(path).unwrap())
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
