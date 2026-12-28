//! **A parse of a compressed dump no cache indexes says where it gathers rows, and
//! maps the same whatever its count**: its first pass decodes ahead of the scan
//! where it has a thread to spare, and in its scan's reads where it has not or a
//! block is only mapped (`docs/design/decisions.md`, "D295").

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_io::Origin;
use pgdt_io::internal::Told;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{MapRun, map_file};
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;

/// A `COPY` block and an `INSERT` run by turns, two of each, their text wide
/// enough that any codec's index of it holds several parcels.
fn dump() -> String {
    let mut file = String::from("SET standard_conforming_strings = on;\n\n");
    for table in ["t", "u"] {
        file.push_str(&format!(
            "CREATE TABLE public.{table} (\n    a integer,\n    b text\n);\n\n"
        ));
    }
    for part in 0..2 {
        file.push_str("COPY public.t (a, b) FROM stdin;\n");
        for row in 0..300_000_u64 {
            file.push_str(&format!("{row}\tvalue {}\n", (row * 7919 + part) % 10_007));
        }
        file.push_str("\\.\n\n");
        for row in 0..100_000 {
            file.push_str(&format!("INSERT INTO public.u VALUES ({row}, 'value {}');\n", row % 97));
        }
        file.push_str("\n\n");
    }
    file
}

/// The file at `path` mapped at `jobs` as `request` asks, and how many blocks or
/// runs said their rows were being gathered.
async fn parsed(
    path: &std::path::Path,
    mode: &CacheMode,
    jobs: usize,
    request: &StatisticsRequest,
) -> (MapRun, usize) {
    let opened = mode.open(&Origin::local(path)).await.unwrap();
    let scanned = Arc::new(AtomicUsize::new(0));
    let ear = Arc::clone(&scanned);
    opened.source.holdings().tap(move |told| {
        if told == Told::Scanning {
            ear.fetch_add(1, Ordering::Relaxed);
        }
    });
    let (arranged, cancel) = (pgdt_fixtures::arranged(jobs), CancellationToken::new());
    let (read, invalid) = (ReadOptions::default(), PostgresInvalidValues::Default);
    let run = map_file(opened, read, &arranged, invalid, request, &cancel).await.unwrap();
    (run, scanned.load(Ordering::Relaxed))
}

/// **A first parse's map and statistics are one worker's at any count**, and each
/// block and run gathered says so, where one only mapped says nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_parse_maps_the_same_whatever_its_count() {
    let text = dump();
    let dir = tempfile::tempdir().unwrap();
    for suffix in [".gz", ".zst", ".lz4"] {
        let path = dir.path().join(format!("dump.sql{suffix}"));
        std::fs::write(&path, pgdt_fixtures::compressed_as(text.as_bytes(), suffix)).unwrap();
        for (request, gathered) in [(StatisticsRequest::DATA, 4), (StatisticsRequest::METADATA, 0)]
        {
            let (serial, _) = parsed(&path, &CacheMode::DISABLED, 1, &request).await;
            assert_eq!(serial.index.scanned_through, text.len() as u64, "{suffix}");
            for jobs in [2, 16] {
                let what = format!("{suffix} at {jobs}, {request:?}");
                let (run, scanned) = parsed(&path, &CacheMode::DISABLED, jobs, &request).await;
                assert_eq!(scanned, gathered, "{what}");
                assert!(run.index == serial.index, "{what}");
            }
        }
    }
}

/// **A back-fill's own reader says so too**: each block and run a cache holds
/// mapped alone, read again by one reader to gather its statistics.
#[tokio::test(flavor = "multi_thread")]
async fn a_back_fill_says_where_it_gathers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.zst");
    std::fs::write(&path, pgdt_fixtures::compressed_as(dump().as_bytes(), ".zst")).unwrap();
    let mode = CacheMode::enabled(dir.path().join("dump.pgdt"));
    let (_, mapped) = parsed(&path, &mode, 1, &StatisticsRequest::METADATA).await;
    let (_, gathered) = parsed(&path, &mode, 1, &StatisticsRequest::DATA).await;
    assert_eq!((mapped, gathered), (0, 4));
}
