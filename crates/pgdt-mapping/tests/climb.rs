//! **A probed pass reads each window at the width its rate keeps**
//! (`interior/width.rs`, `docs/design/decisions.md`, "D201"): a mapping pass
//! under a ceiling (`pgdt_io::Jobs::Ceiling`) over a source whose reads are
//! delayed by how many of its readers read at once, so each width's rate is
//! the one the test states, settles where that rate says — and maps what the
//! serial pass maps.
//!
//! **The width the source sees is the probe's**: the readers above it are
//! parked (`pgdt_io::ParkedReader`), so the readers announced less those
//! parked is the width each window reads at, which the delay is a function
//! of. The delays dwarf a read's own work, so each rate stands within the
//! margin's distance of what the test states.

use std::future::Future;
use std::ops::Range;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use pgdt_core::Result;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_io::{
    Allowance, Arrangement, ArrangementRequest, ByteRangeSource, CompressionIndex, Extent, Jobs,
    LocalFileSource, Parallelism, Partitioning, WaitPolicy,
};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};

/// A local file whose reads inside an interior split — where the leader
/// grants the wait — each take what `delay` answers for the readers reading.
struct Delayed {
    inner: LocalFileSource,
    delay: fn(usize) -> Duration,
    announced: AtomicUsize,
    parked: AtomicUsize,
    split: AtomicBool,
}

impl Delayed {
    fn reading(&self) -> usize {
        let announced = self.announced.load(Ordering::Relaxed);
        announced.saturating_sub(self.parked.load(Ordering::Relaxed)).max(1)
    }
}

impl ByteRangeSource for Delayed {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        let delay = self.split.load(Ordering::Relaxed).then(|| (self.delay)(self.reading()));
        Box::pin(async move {
            if let Some(delay) = delay {
                let slept = tokio::task::spawn_blocking(move || std::thread::sleep(delay));
                slept.await.unwrap();
            }
            self.inner.read_range(offset, len).await
        })
    }
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        self.inner.extent()
    }
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        self.inner.modified()
    }
    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        self.inner.stored_size()
    }
    fn hint_read_size(&self, len: usize) {
        self.inner.hint_read_size(len);
    }
    fn compression_index(&self) -> Option<CompressionIndex> {
        self.inner.compression_index()
    }
    fn partitions(&self, range: Range<u64>) -> Partitioning {
        self.inner.partitions(range)
    }
    fn hint_parallelism(&self, parallelism: Parallelism) {
        self.announced.store(parallelism.jobs(), Ordering::Relaxed);
        self.inner.hint_parallelism(parallelism);
    }
    fn hint_parked(&self, parked: bool) {
        match parked {
            true => self.parked.fetch_add(1, Ordering::Relaxed),
            false => self.parked.fetch_sub(1, Ordering::Relaxed),
        };
        self.inner.hint_parked(parked);
    }
    fn hint_wait_policy(&self, policy: WaitPolicy) {
        self.split.store(policy == WaitPolicy::MayWait, Ordering::Relaxed);
        self.inner.hint_wait_policy(policy);
    }
    fn hint_cancellation(&self, cancel: CancellationToken) {
        self.inner.hint_cancellation(cancel);
    }
}

/// The width each `scan window` event under `pgdt::probe` was read at.
#[derive(Clone, Default)]
struct Widths(Arc<Mutex<Vec<u64>>>);

struct Width(u64);

impl Visit for Width {
    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "width" {
            self.0 = value;
        }
    }
    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Widths {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        if event.metadata().target() == "pgdt::probe" {
            let mut width = Width(0);
            event.record(&mut width);
            self.0.lock().unwrap().push(width.0);
        }
    }
}

/// A dump of one `COPY` block of `rows` rows, about ten bytes each.
fn dump(rows: usize) -> String {
    let mut file = String::from(
        "SET standard_conforming_strings = on;\n\n\
         CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
         COPY public.t (a, b) FROM stdin;\n",
    );
    for i in 0..rows {
        file.push_str(&format!("{i}\tq{i}\n"));
    }
    file.push_str("\\.\n\n");
    file
}

/// The file at `path` mapped under `jobs`, 64 bytes a read, each read inside
/// the split taking what `delay` answers: its map as text, and the width of
/// every window, in order.
async fn mapped(path: &Path, jobs: Jobs, delay: fn(usize) -> Duration) -> (String, Vec<u64>) {
    let widths = Widths::default();
    let subscriber = tracing_subscriber::registry().with(widths.clone());
    let _default = tracing::subscriber::set_default(subscriber);
    let source: Arc<dyn ByteRangeSource> = Arc::new(Delayed {
        inner: LocalFileSource::open(path).unwrap(),
        delay,
        announced: AtomicUsize::new(1),
        parked: AtomicUsize::new(0),
        split: AtomicBool::new(false),
    });
    let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
    let read = ReadOptions::default().with_chunk_size(64);
    let request = ArrangementRequest { jobs, ..ArrangementRequest::recommended(1, None) };
    let arranged = Arrangement::resolve(&Allowance::NoneFound, request);
    let (statistics, invalid) = (StatisticsRequest::DATA, PostgresInvalidValues::Default);
    let cancel = CancellationToken::new();
    let run = map_file(opened, read, &arranged, invalid, &statistics, &cancel).await.unwrap();
    let seen = widths.0.lock().unwrap().clone();
    (format!("{:?}", run.index), seen)
}

/// A read taking `millis` at one reader, and a `rate` times one reader's
/// bytes a second at `width`: each of `width` readers' reads takes
/// `width / rate` of one reader's.
fn at(millis: f64, width: usize, rate: f64) -> Duration {
    Duration::from_secs_f64(millis / 1000.0 * width as f64 / rate)
}

/// The width the block's last steady windows read at, the closing one aside.
fn settled(widths: &[u64]) -> u64 {
    assert!(widths.len() > 2, "{widths:?}");
    widths[widths.len() - 2]
}

/// **A block of `rows` rows mapped under `jobs`**, each read inside the split
/// taking what `delay` answers, held to the serial map of it: the width of
/// every window, in order.
async fn probed(rows: usize, jobs: Jobs, delay: fn(usize) -> Duration) -> Vec<u64> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("climb.sql");
    std::fs::write(&path, dump(rows)).unwrap();
    let (serial, none) = mapped(&path, Jobs::Stated(1), |_| Duration::ZERO).await;
    assert!(none.is_empty(), "a serial pass dispatches no window");
    let (map, widths) = mapped(&path, jobs, delay).await;
    assert_eq!(map, serial, "the probed map is the serial one");
    widths
}

/// The SATA SSD's cold run (`parallel-scan-throughput`), its reads taking `millis` at one reader: gaining
/// under the margin at two, past it at four, and nothing past that.
fn sata(millis: f64, width: usize) -> Duration {
    match width {
        1 => at(millis, 1, 1.0),
        2 => at(millis, 2, 1.16),
        _ => at(millis, width, 2.5),
    }
}

/// **Gaining under the margin at two and past it at four settles at four**
/// (the SATA SSD's cold run): the step to two is passed through, four is kept
/// against one, and eight, the ceiling, gains nothing on it. Its reads are
/// the slowest here, so a read's own work moves the step to two least.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn gaining_under_the_margin_at_two_and_past_it_at_four_settles_at_four() {
    let widths = probed(3600, Jobs::Ceiling(8), |width| sata(10.0, width)).await;
    assert_eq!(widths[0], 1, "climbed from one");
    assert!(widths.contains(&2) && widths.contains(&8), "{widths:?}");
    assert_eq!(settled(&widths), 4, "{widths:?}");
}

/// **A device-bound read settles at one**: no width reads faster than one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_bound_read_settles_at_one() {
    let widths = probed(1800, Jobs::Ceiling(8), |width| at(4.0, width, 1.0)).await;
    assert_eq!(settled(&widths), 1, "{widths:?}");
}

/// **A CPU-bound read widens to the ceiling**: each width's rate its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cpu_bound_read_widens_to_the_ceiling() {
    let widths = probed(3600, Jobs::Ceiling(8), |width| at(4.0, width, width as f64)).await;
    assert_eq!(settled(&widths), 8, "{widths:?}");
}

/// **A stated count reads every window at it**, whatever the rates.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stated_count_reads_every_window_at_it() {
    let widths = probed(1800, Jobs::Stated(8), |width| sata(4.0, width)).await;
    assert!(!widths.is_empty() && widths.iter().all(|width| *width == 8), "{widths:?}");
}
