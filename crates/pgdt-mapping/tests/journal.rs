//! **An unfinished cache's journal comes to the map its run saved**
//! (`docs/design/decisions.md`, "D318"), whatever a pass changed of it since
//! the last save: the parse of one major's every fixture stopped over and over,
//! each run going on from what the one before it saved, and each save read back
//! as it is made.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheMode, CacheStatus, colocated_path};
use pgdt_dump::internal::{check_saves, load_offline};
use pgdt_fixtures::{
    all_archives, all_fixtures, all_tars, arranged, fixtures_root, per_fixture, remove_cache,
    sweep_request,
};
use pgdt_io::OwnedSource;
use pgdt_io::{ByteRangeSource, LocalFileSource};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{MapRun, map_file};
use pgdt_model::{DumpIndex, PostgresInvalidValues};
use tokio_util::sync::CancellationToken;

type Reading<'a, T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = pgdt_core::Result<T>> + Send + 'a>>;

/// A file firing a token at the read past the `left` first.
struct StopsAfter {
    file: Arc<dyn ByteRangeSource>,
    left: AtomicUsize,
    cancel: CancellationToken,
}

impl StopsAfter {
    fn read(&self) {
        let left = |left: usize| left.checked_sub(1);
        if self.left.fetch_update(Ordering::Relaxed, Ordering::Relaxed, left).is_err() {
            self.cancel.cancel();
        }
    }
}

impl ByteRangeSource for StopsAfter {
    fn read_range(&self, offset: u64, len: usize) -> Reading<'_, bytes::Bytes> {
        self.read();
        self.file.read_range(offset, len)
    }

    fn read_at_most(&self, offset: u64, len: usize) -> Reading<'_, bytes::Bytes> {
        self.read();
        self.file.read_at_most(offset, len)
    }

    fn extent(&self) -> Reading<'_, pgdt_io::Extent> {
        self.file.extent()
    }

    fn modified(&self) -> Reading<'_, Option<std::time::SystemTime>> {
        self.file.modified()
    }
}

/// A parse of `dump` over the cache beside it, stopped past `reads` of its
/// reads.
async fn parsed(
    dump: &Path,
    (request, invalid): (&StatisticsRequest, PostgresInvalidValues),
    reads: usize,
) -> MapRun {
    let cancel = CancellationToken::new();
    let file = OwnedSource::from(LocalFileSource::open(dump).unwrap());
    let stop = cancel.clone();
    let left = AtomicUsize::new(reads);
    let source = file.wrap(|file| Arc::new(StopsAfter { file, left, cancel: stop }));
    let mode = CacheMode::enabled(colocated_path(dump));
    let opened = mode.open_source(source).await.unwrap();
    let read = ReadOptions::default().with_chunk_size(512);
    let run = map_file(opened, read, &arranged(1), invalid, request, &cancel).await;
    run.unwrap_or_else(|e| panic!("{}: {e}", dump.display()))
}

/// The map of the cache beside `dump`, but for its findings, which no cache
/// holds, or `None` where there is no cache.
async fn saved(dump: &Path) -> Option<DumpIndex> {
    match load_offline(&colocated_path(dump)).await.unwrap() {
        CacheStatus::Missing => None,
        CacheStatus::Loaded(loaded) => Some(DumpIndex { diagnostics: Vec::new(), ..loaded.index }),
        CacheStatus::Unusable(why) => panic!("{}: {why:?}", dump.display()),
    }
}

/// **A parse stopped and gone on with any number of times holds, at each save,
/// the map it saved, and at each stop the one it stopped at, and ends with the
/// one a parse never stopped leaves**, over one major's every fixture, plain and
/// archived: its blocks mapped, then gathered by a back-fill, then checked.
#[tokio::test]
async fn a_parse_stopped_over_and_over_saves_the_map_it_holds() {
    let checked = check_saves();
    let mut dumps: Vec<PathBuf> = all_fixtures();
    dumps.extend(all_archives().into_iter().chain(all_tars()).map(|(archive, ..)| archive));
    // One major's: they differ in what a map holds, and in no way a pass changes
    // one. The archive cut short as it was written is refused by every parse.
    let major = fixtures_root().join("18");
    dumps.retain(|dump| dump.starts_with(&major) && dump.file_stem().unwrap() != "custom-cut");
    dumps.sort();
    let stopped = per_fixture(dumps, |fixture| async move {
        let dir = tempfile::tempdir().unwrap();
        let dump = dir.path().join(fixture.file_name().unwrap());
        std::fs::copy(&fixture, &dump).unwrap();
        let (mapped, gathered) = (StatisticsRequest::METADATA, sweep_request(&fixture));
        let refuses = pgdt_fixtures::refused_field(&fixture).is_some();
        let mut requests = vec![
            (&mapped, PostgresInvalidValues::Default),
            (&gathered, PostgresInvalidValues::Default),
        ];
        if !refuses {
            requests.push((&gathered, PostgresInvalidValues::Strict));
        }

        let mut whole = Vec::new();
        for &request in &requests {
            whole.push(parsed(&dump, request, usize::MAX).await.index);
        }
        remove_cache(&colocated_path(&dump));

        let mut stops = 0usize;
        for (request, whole) in requests.into_iter().zip(whole) {
            // A stop that reached no further is given longer.
            let (mut reads, mut last) = (3, saved(&dump).await);
            loop {
                let run = parsed(&dump, request, reads).await;
                let held = saved(&dump).await;
                let shown = format!("{}, stop {stops}", fixture.display());
                if run.interrupted.is_none() {
                    assert_eq!(run.index, whole, "{shown}");
                    let whole = DumpIndex { diagnostics: Vec::new(), ..whole };
                    assert_eq!(held, Some(whole), "{shown}");
                    break;
                }
                if let Some(held) = &held {
                    let stopped = DumpIndex { diagnostics: Vec::new(), ..run.index };
                    assert!(*held == stopped, "{shown}: not the map it stopped at");
                }
                if held == last {
                    reads += reads;
                }
                last = held;
                stops += 1;
            }
        }
        stops
    });
    let stops: usize = stopped.into_iter().sum();
    let checked = checked.load(Ordering::Relaxed);
    assert!(stops > 500 && checked > 2000, "{stops} stops, {checked} saves");
}
