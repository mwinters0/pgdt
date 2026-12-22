//! **A run is registered with its dump's owner from its first read until its last
//! reader ends** (`docs/design/decisions.md`, "D324"): a mapping pass and a
//! query's scan each one run however many readers and read loops it has, every
//! read made while one is registered, and none left registered by a run that
//! finished, failed, was cancelled or was dropped; a plan registers nothing.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use bytes::Bytes;
use futures::StreamExt;
use futures::future::BoxFuture;
use pgdt_codec::SchemaMode;
use pgdt_core::{Error, Result};
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheMode, Opened, colocated_path};
use pgdt_io::internal::Told;
use pgdt_io::{BuiltOver, OwnedSource};
use pgdt_io::{ByteRangeSource, Extent, LocalFileSource, Parallelism, Partitioning, ReadingRun};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{MapRun, map_file};
use pgdt_model::PostgresInvalidValues;
use pgdt_query::{Dump, QueryOptions, ScanExtent, Table};
use tokio_util::sync::CancellationToken;

mod common;
use common::{arranged, arranged_as, sandboxed_edge_cases, selector};

/// A plain file noting which runs its owner hears registered, every read
/// checked to be made while one is, and answering the reads at or past
/// `trip` as `beyond` says.
struct Registered {
    inner: Arc<LocalFileSource>,
    heard: Arc<Heard>,
    trip: AtomicU64,
    beyond: Beyond,
}

/// The runs a file's owner hears registered.
#[derive(Default)]
struct Heard {
    /// Each run registered now, with how many times it is.
    now: Mutex<Vec<(ReadingRun, usize)>>,
    /// Each run registered, once, in the order it first was.
    seen: Mutex<Vec<ReadingRun>>,
}

impl Heard {
    fn hear(&self, run: ReadingRun, reading: bool) {
        let mut now = self.now.lock().unwrap();
        let at = now.iter().position(|(held, _)| *held == run);
        match (at, reading) {
            (Some(at), true) => now[at].1 += 1,
            (None, true) => {
                now.push((run, 1));
                let mut seen = self.seen.lock().unwrap();
                if !seen.contains(&run) {
                    seen.push(run);
                }
            }
            (Some(at), false) if now[at].1 > 1 => now[at].1 -= 1,
            (Some(at), false) => _ = now.remove(at),
            (None, false) => panic!("an end past every beginning"),
        }
    }
}

/// What a read past the trip does.
enum Beyond {
    Fails,
    /// It trips the token and is dropped, as a fetched source's is.
    Cancels(CancellationToken),
}

impl Registered {
    fn over(path: &std::path::Path, beyond: Beyond) -> Arc<Self> {
        let inner = Arc::new(LocalFileSource::open(path).unwrap());
        let heard = Arc::new(Heard::default());
        let ear = Arc::clone(&heard);
        BuiltOver::owner(inner.as_ref()).tap(move |told| {
            if let Told::Run(run, reading) = told {
                ear.hear(run, reading);
            }
        });
        Arc::new(Self { inner, heard, trip: AtomicU64::new(u64::MAX), beyond })
    }

    /// It, paired with its file's owner.
    fn owned(self: &Arc<Self>) -> OwnedSource {
        OwnedSource::built(Arc::clone(&self.inner)).wrap(|_| Arc::clone(self) as _)
    }

    /// How many runs are registered now.
    fn runs(&self) -> usize {
        self.heard.now.lock().unwrap().len()
    }

    /// How many runs have been registered, and none is now.
    fn ended(&self) -> usize {
        assert_eq!(self.runs(), 0, "a run is registered past its end");
        std::mem::take(&mut *self.heard.seen.lock().unwrap()).len()
    }
}

impl ByteRangeSource for Registered {
    fn read_range(&self, offset: u64, len: usize) -> BoxFuture<'_, Result<Bytes>> {
        assert!(self.runs() > 0, "{len} bytes at {offset} read by no run");
        if offset + len as u64 > self.trip.load(Ordering::Relaxed) {
            let refused = match &self.beyond {
                Beyond::Fails => Error::Io(std::io::Error::other("past the trip")),
                Beyond::Cancels(token) => {
                    token.cancel();
                    Error::ScanCancelled { scanned_through: offset }
                }
            };
            return Box::pin(std::future::ready(Err(refused)));
        }
        self.inner.read_range(offset, len)
    }
    fn extent(&self) -> BoxFuture<'_, Result<Extent>> {
        self.inner.extent()
    }
    fn modified(&self) -> BoxFuture<'_, Result<Option<SystemTime>>> {
        self.inner.modified()
    }
    fn partitions(&self, range: Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        self.inner.partitions(range, chunk, budget)
    }
}

/// `path` opened through `mode`, then read through `source`, the open's own
/// reads made before any run.
async fn opened(mode: &CacheMode, path: &std::path::Path, source: &Arc<Registered>) -> Opened {
    let file = OwnedSource::from(LocalFileSource::open(path).unwrap());
    let mut opened = mode.open_source(file).await.unwrap();
    opened.source = source.owned();
    opened
}

/// A `jobs`-wide parse of what `opened` holds.
async fn parse(opened: Opened, jobs: usize, token: &CancellationToken) -> Result<MapRun> {
    let read = ReadOptions::default().with_chunk_size(64);
    let invalid = PostgresInvalidValues::Default;
    map_file(opened, read, &arranged(jobs), invalid, &StatisticsRequest::DATA, token).await
}

/// **A mapping pass is one run, its prepass, its scan, its leader's windows and
/// its back-fill with it**, at one reader and at four, and is registered no
/// longer once it finishes, fails, or is cancelled, wherever in the file it
/// does.
#[tokio::test]
async fn a_mapping_pass_is_one_run_however_it_ends() {
    let (_dir, dump) = sandboxed_edge_cases();
    let size = std::fs::metadata(&dump).unwrap().len();
    for jobs in [1, 4] {
        let whole = Registered::over(&dump, Beyond::Fails);
        let opening = opened(&CacheMode::DISABLED, &dump, &whole).await;
        let run = parse(opening, jobs, &CancellationToken::new()).await.unwrap();
        assert!(run.interrupted.is_none());
        assert_eq!(whole.ended(), 1, "{jobs} jobs: one run");

        for trip in (0..size).step_by(size as usize / 9) {
            let failing = Registered::over(&dump, Beyond::Fails);
            failing.trip.store(trip, Ordering::Relaxed);
            let opening = opened(&CacheMode::DISABLED, &dump, &failing).await;
            let failed = parse(opening, jobs, &CancellationToken::new()).await;
            assert!(failed.is_err(), "{jobs} jobs: past {trip}");
            assert_eq!(failing.ended(), 1, "{jobs} jobs: failed past {trip}");

            let token = CancellationToken::new();
            let dropping = Registered::over(&dump, Beyond::Cancels(token.clone()));
            dropping.trip.store(trip, Ordering::Relaxed);
            let opening = opened(&CacheMode::DISABLED, &dump, &dropping).await;
            let stopped = parse(opening, jobs, &token).await.unwrap();
            assert!(stopped.interrupted.is_some(), "{jobs} jobs: past {trip}");
            assert_eq!(dropping.ended(), 1, "{jobs} jobs: cancelled past {trip}");
        }
    }
}

/// **A back-fill over a map a cache holds whole is a run too**, and a query's
/// cold pass one, where settling a table a whole map holds reads nothing and
/// registers nothing: that map is what a query is planned over while another
/// reads.
#[tokio::test]
async fn a_pass_over_a_held_map_registers_only_where_it_reads() {
    let (_dir, dump) = sandboxed_edge_cases();
    let mode = CacheMode::enabled(colocated_path(&dump));
    let source = Registered::over(&dump, Beyond::Fails);
    let settle = async || {
        let (read, serial) = (ReadOptions::default(), arranged(1));
        let (extent, token) = (ScanExtent::Full, CancellationToken::new());
        let (selected, typed) = (selector("public.widgets"), SchemaMode::Typed);
        let opening = opened(&mode, &dump, &source).await;
        let settled = Table::settle(opening, &selected, read, &serial, extent, typed, &token);
        assert!(settled.await.unwrap().is_some());
    };
    settle().await;
    assert_eq!(source.ended(), 1, "a cold query's pass");
    settle().await;
    assert_eq!(source.ended(), 0, "settled from its map");

    let opening = opened(&mode, &dump, &source).await;
    let run = parse(opening, 4, &CancellationToken::new()).await.unwrap();
    assert!(run.backfilled > 0);
    assert_eq!(source.ended(), 1, "the back-fill");
}

/// **A query's scan is one run from its first read**, its sub-streams all of it:
/// planning registers nothing, and a scan drained, dropped with its readers
/// part way, or failed leaves nothing registered. **Two scans of one dump at
/// once are two**, one's end leaving the other's.
#[tokio::test]
async fn a_scan_is_one_run_from_its_first_read_however_it_ends() {
    let mut text = String::from("SET standard_conforming_strings = on;\n\n");
    for table in ["one", "two"] {
        text.push_str(&format!("COPY public.{table} (a) FROM stdin;\n"));
        (0..4_000).for_each(|row| text.push_str(&format!("{row}\n")));
        text.push_str("\\.\n\n");
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql");
    std::fs::write(&path, &text).unwrap();
    let source = Registered::over(&path, Beyond::Fails);
    let opening = opened(&CacheMode::DISABLED, &path, &source).await;
    let dump = Dump::mapped(parse(opening, 1, &CancellationToken::new()).await.unwrap());
    let dump = dump.await.unwrap();
    assert_eq!(source.ended(), 1);

    let plan = |table: &str| {
        let table = dump.table(&selector(table)).unwrap().unwrap();
        let read = ReadOptions::default().with_chunk_size(64);
        let arrangement = arranged_as(Parallelism::workers(4, 1 << 30));
        table.plan(read, QueryOptions::default(), &arrangement).unwrap()
    };
    let (one, two) = (plan("public.one"), plan("public.two"));
    assert_eq!(one.len(), 4, "four sub-streams");
    let unpolled = one.in_file_order(100);
    assert_eq!(source.ended(), 0, "planned, and streams made");
    drop(unpolled);

    let mut first = one.in_file_order(100);
    first.next().await.unwrap().unwrap();
    assert_eq!(source.runs(), 1, "every sub-stream of it");
    let mut second = two.in_file_order(100);
    second.next().await.unwrap().unwrap();
    assert_eq!(source.runs(), 2, "two scans");
    while let Some(batch) = first.next().await {
        batch.unwrap();
    }
    assert_eq!(source.runs(), 1, "drained, the other reading on");
    drop(second);
    assert_eq!(source.ended(), 2, "dropped part way");

    source.trip.store(text.len() as u64 / 4, Ordering::Relaxed);
    let mut failing = one.in_file_order(100);
    while let Some(Ok(_)) = failing.next().await {}
    drop(failing);
    assert_eq!(source.ended(), 1, "failed");
}
