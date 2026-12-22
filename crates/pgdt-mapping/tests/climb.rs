//! **A probed pass settles at the width its rate keeps**
//! (`interior/width.rs`, `docs/design/decisions.md`, "D201"): a mapping pass
//! under a ceiling (`pgdt_io::Jobs::Ceiling`) over a source whose reads are
//! delayed by how many of its readers read at once, so each width's rate is
//! the one the test states, settles where that rate says — and maps what the
//! serial pass maps.
//!
//! **What a pass carries is a shape's**: a dump mixing `COPY` blocks and
//! `INSERT` runs whose reads cost apart enters each block at what its own
//! shape's last block kept.
//!
//! **The width the source sees is the probe's**: the readers above it are
//! parked (`pgdt_io::ParkedReader`), so the readers announced less those
//! parked is the width each window reads at, which the delay is a function
//! of.
//!
//! **The delays are stated time, never slept**: the pass's windows are timed
//! by the source's clock (`pgdt_mapping::internal::windows_timed_by`), so a
//! rate is the test's exactly, whatever a loaded host adds to each read. A
//! window's pieces read concurrently, so the clock gives a window its longest
//! piece's time, not their sum: each piece's reader (`ReaderThread`, one
//! `BlockingRead` a piece) runs its own time on from the window's cut, and the
//! clock reads the latest any reader has reached. A refuted run piece read
//! again after its window's others is timed as one of them; this file's runs
//! are uniform, so none is refuted. A settled width's failure prints every
//! window's bytes and time, the step judged short among them.

use std::future::Future;
use std::ops::Range;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use pgdt_core::Result;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_io::OwnedSource;
use pgdt_io::internal::Told;
use pgdt_io::{
    Allowance, Arrangement, ArrangementRequest, BlockingRead, ByteRangeSource, CompressionIndex,
    Extent, Jobs, LocalFileSource, Partitioning, WaitPolicy,
};
use pgdt_mapping::internal::windows_timed_by;
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};

/// What a read at an offset takes, for the readers reading.
type Delay = Box<dyn Fn(u64, usize) -> Duration + Send + Sync>;

/// What a delayed file's reads share: the delay, the readers reading, as
/// its owner hears them, and the time they state.
struct Pace {
    delay: Delay,
    announced: AtomicUsize,
    parked: AtomicUsize,
    split: AtomicBool,
    time: Mutex<Time>,
}

/// **The time the reads state**: the latest any reader has reached, where
/// the window being read was cut, and how often the dispatch read it.
#[derive(Default)]
struct Time {
    latest: Duration,
    cut: Duration,
    read: usize,
}

impl Pace {
    /// What the file's owner is told: the run's readers, a park or a
    /// resume, and whether a split grants the wait.
    fn hear(&self, told: Told) {
        match told {
            Told::Run(run, _) => self.announced.store(run.parallelism().jobs(), Ordering::Relaxed),
            Told::Parked(true) => _ = self.parked.fetch_add(1, Ordering::Relaxed),
            Told::Parked(false) => _ = self.parked.fetch_sub(1, Ordering::Relaxed),
            Told::Policy(policy) => {
                self.split.store(policy == WaitPolicy::MayWait, Ordering::Relaxed)
            }
            Told::ReadSize(_) => {}
        }
    }

    fn reading(&self) -> usize {
        let announced = self.announced.load(Ordering::Relaxed);
        announced.saturating_sub(self.parked.load(Ordering::Relaxed)).max(1)
    }

    /// What a read at `offset` takes: nothing outside a split.
    fn delay(&self, offset: u64) -> Option<Duration> {
        self.split.load(Ordering::Relaxed).then(|| (self.delay)(offset, self.reading()))
    }

    /// **Take what a read at `offset` takes, on the reader whose own time is
    /// `reached`**: from the later of that and the window's cut, so a
    /// window's pieces run their time on side by side.
    fn take(&self, offset: u64, reached: &Mutex<Duration>) {
        let Some(delay) = self.delay(offset) else { return };
        let mut time = self.time.lock().unwrap_or_else(PoisonError::into_inner);
        let mut reached = reached.lock().unwrap_or_else(PoisonError::into_inner);
        *reached = (*reached).max(time.cut) + delay;
        time.latest = time.latest.max(*reached);
    }

    /// **The time the dispatch reads**: the latest any reader has reached,
    /// which a window it cuts now starts from.
    fn now(&self) -> Duration {
        let mut time = self.time.lock().unwrap_or_else(PoisonError::into_inner);
        time.cut = time.latest;
        time.read += 1;
        time.latest
    }
}

/// A local file whose reads inside an interior split — where the leader
/// grants the wait — each take what `delay` answers for its offset and the
/// readers reading, **on the reader reading**: it gives the blocking read a
/// local file gives, one to each reader's kept thread
/// (`docs/design/decisions.md`, "D280"), each running its own time, and its
/// async read is a fresh one's read on a blocking thread.
struct Delayed {
    inner: Arc<dyn ByteRangeSource>,
    pace: Arc<Pace>,
}

/// The local file's read on one reader's thread, taking its delay in the
/// time it has reached.
struct DelayedRead {
    inner: Arc<dyn BlockingRead>,
    pace: Arc<Pace>,
    reached: Mutex<Duration>,
}

impl BlockingRead for DelayedRead {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        self.pace.take(offset, &self.reached);
        self.inner.read_range(offset, len)
    }
    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        self.pace.take(offset, &self.reached);
        self.inner.read_at_most(offset, len)
    }
}

impl ByteRangeSource for Delayed {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        let read = self.blocking_read().expect("a local file gives a blocking read");
        Box::pin(async move {
            tokio::task::spawn_blocking(move || read.read_range(offset, len)).await.unwrap()
        })
    }
    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        let inner = self.inner.blocking_read()?;
        let reached = Mutex::new(Duration::ZERO);
        Some(Arc::new(DelayedRead { inner, pace: Arc::clone(&self.pace), reached }))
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
    fn compression_index(&self) -> Option<CompressionIndex> {
        self.inner.compression_index()
    }
    fn partitions(&self, range: Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        self.inner.partitions(range, chunk, budget)
    }
    fn hint_cancellation(&self, cancel: CancellationToken) {
        self.inner.hint_cancellation(cancel);
    }
}

/// Each `scan window` event under `pgdt::probe`, in order.
#[derive(Clone, Default)]
struct Windows(Arc<Mutex<Vec<Window>>>);

/// What one window's event says: its shape, the width it was read at, how
/// far it carried its block and in how long, and whether it held its
/// block's end.
#[derive(Clone, Default, PartialEq, Eq)]
struct Window {
    shape: String,
    width: u64,
    bytes: u64,
    nanos: u64,
    closes: bool,
}

/// **A window as its rate**, so a failure attributes its own shortfall: a
/// step judged short reads which of its windows took the time.
impl std::fmt::Debug for Window {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { shape, width, bytes, nanos, closes } = self;
        let (millis, rate) = (*nanos as f64 / 1e6, *bytes as f64 * 1e6 / *nanos.max(&1) as f64);
        let closes = if *closes { ", closes" } else { "" };
        write!(f, "{shape}@{width}: {bytes} B in {millis:.1} ms, {rate:.0} kB/s{closes}")
    }
}

impl Visit for Window {
    fn record_u64(&mut self, field: &Field, value: u64) {
        match field.name() {
            "width" => self.width = value,
            "bytes" => self.bytes = value,
            "nanos" => self.nanos = value,
            _ => {}
        }
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        if field.name() == "closes" {
            self.closes = value;
        }
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "shape" {
            self.shape = value.to_owned();
        }
    }
    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Windows {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        if event.metadata().target() == "pgdt::probe" {
            let mut window = Window::default();
            event.record(&mut window);
            self.0.lock().unwrap().push(window);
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

/// A dump of four blocks: a `COPY` block of `rows` rows, an `INSERT` run of
/// `tuples` one-tuple statements, then another of each.
fn mixed(rows: usize, tuples: usize) -> String {
    let mut file = String::from(
        "SET standard_conforming_strings = on;\n\n\
         CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
         CREATE TABLE public.r (\n    a integer,\n    b text\n);\n\n",
    );
    for _ in 0..2 {
        file.push_str("COPY public.t (a, b) FROM stdin;\n");
        for i in 0..rows {
            file.push_str(&format!("{i}\tq{i}\n"));
        }
        file.push_str("\\.\n\n");
        for i in 0..tuples {
            file.push_str(&format!("INSERT INTO public.r VALUES ({i}, 'q{i}');\n"));
        }
        file.push('\n');
    }
    file
}

/// The file at `path` mapped under `jobs`, 64 bytes a read, each read inside
/// the split taking what `delay` answers, every window timed by the time the
/// reads state: its map as text, and every window, in order.
async fn mapped(path: &Path, jobs: Jobs, delay: Delay) -> (String, Vec<Window>) {
    let widths = Windows::default();
    let subscriber = tracing_subscriber::registry().with(widths.clone());
    let _default = tracing::subscriber::set_default(subscriber);
    let pace = Arc::new(Pace {
        delay,
        announced: AtomicUsize::new(1),
        parked: AtomicUsize::new(0),
        split: AtomicBool::new(false),
        time: Mutex::new(Time::default()),
    });
    let file = OwnedSource::from(LocalFileSource::open(path).unwrap());
    let heard = Arc::clone(&pace);
    file.holdings().tap(move |told| heard.hear(told));
    let paced = Arc::clone(&pace);
    let source = file.wrap(|inner| Arc::new(Delayed { inner, pace: paced }));
    let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
    let read = ReadOptions::default().with_chunk_size(64);
    let request = ArrangementRequest { jobs, ..ArrangementRequest::recommended(1, None) };
    let arranged = Arrangement::resolve(&Allowance::NoneFound, request).unwrap();
    let (statistics, invalid) = (StatisticsRequest::DATA, PostgresInvalidValues::Default);
    let cancel = CancellationToken::new();
    let clock = Arc::clone(&pace);
    let pass = map_file(opened, read, &arranged, invalid, &statistics, &cancel);
    let run = windows_timed_by(Arc::new(move || clock.now()), pass).await.unwrap();
    let seen = widths.0.lock().unwrap().clone();
    let read = pace.time.lock().unwrap().read;
    assert!(read >= 2 * seen.len(), "every window timed by the stated clock, {read} reads");
    (format!("{:?}", run.index), seen)
}

/// A read taking `millis` at one reader, and a `rate` times one reader's
/// bytes a second at `width`: each of `width` readers' reads takes
/// `width / rate` of one reader's.
fn at(millis: f64, width: usize, rate: f64) -> Duration {
    Duration::from_secs_f64(millis / 1000.0 * width as f64 / rate)
}

/// The width the block's last steady windows read at, the closing one aside.
fn settled(windows: &[Window]) -> u64 {
    windows[windows.len() - 2].width
}

/// The width of every window, in order.
fn widths(windows: &[Window]) -> Vec<u64> {
    windows.iter().map(|window| window.width).collect()
}

/// **`file` mapped under `jobs`**, each read inside the split taking what
/// `delay` answers, held to the serial map of it: every window, in order.
async fn mapped_file(file: &str, jobs: Jobs, delay: Delay) -> Vec<Window> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("climb.sql");
    std::fs::write(&path, file).unwrap();
    let (serial, none) = mapped(&path, Jobs::Stated(1), Box::new(|_, _| Duration::ZERO)).await;
    assert!(none.is_empty(), "a serial pass dispatches no window");
    let (map, windows) = mapped(&path, jobs, delay).await;
    assert_eq!(map, serial, "the probed map is the serial one");
    windows
}

/// **A block of `rows` rows mapped under `jobs`**, each read inside the split
/// taking what `delay` answers for the readers reading, held to the serial
/// map of it: every window, in order.
async fn probed(rows: usize, jobs: Jobs, delay: fn(usize) -> Duration) -> Vec<Window> {
    mapped_file(&dump(rows), jobs, Box::new(move |_, width| delay(width))).await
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
/// against one, and eight, the ceiling, gains nothing on it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn gaining_under_the_margin_at_two_and_past_it_at_four_settles_at_four() {
    let windows = probed(4800, Jobs::Ceiling(8), |width| sata(10.0, width)).await;
    let widths = widths(&windows);
    assert_eq!(widths[0], 1, "climbed from one");
    assert!(widths.contains(&2) && widths.contains(&8), "{windows:#?}");
    assert_eq!(settled(&windows), 4, "{windows:#?}");
}

/// **A device-bound read settles at one**: no width reads faster than one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_bound_read_settles_at_one() {
    let windows = probed(2400, Jobs::Ceiling(8), |width| at(4.0, width, 1.0)).await;
    assert_eq!(settled(&windows), 1, "{windows:#?}");
}

/// **A CPU-bound read widens to the ceiling**: each width's rate its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cpu_bound_read_widens_to_the_ceiling() {
    let windows = probed(3600, Jobs::Ceiling(8), |width| at(4.0, width, width as f64)).await;
    assert_eq!(settled(&windows), 8, "{windows:#?}");
}

/// **A stated count reads every window at it**, whatever the rates.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stated_count_reads_every_window_at_it() {
    let windows = probed(1800, Jobs::Stated(8), |width| sata(4.0, width)).await;
    assert!(
        !windows.is_empty() && widths(&windows).iter().all(|width| *width == 8),
        "{windows:#?}"
    );
}

/// **Each block is entered at what its own shape's last block kept**: a
/// dump of a `COPY` block, an `INSERT` run, then one of each again, a read
/// in a `COPY` block's rows CPU-bound and one in a run's device-bound, so the
/// first `COPY` block widens to the ceiling and the first run settles at
/// one, and the second of each opens at its own shape's width, not the other
/// shape's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dump_mixing_the_shapes_enters_each_block_at_its_own_shapes_width() {
    let file = mixed(4800, 400);
    let runs: Vec<Range<u64>> = file.match_indices("INSERT INTO").map(|(at, _)| at as u64).fold(
        Vec::<Range<u64>>::new(),
        |mut runs, at| {
            match runs.last_mut() {
                Some(run) if file[run.end as usize..at as usize].lines().count() <= 1 => {
                    run.end = at + 1;
                }
                _ => runs.push(at..at + 1),
            }
            runs
        },
    );
    assert_eq!(runs.len(), 2);
    let delay = move |offset: u64, width: usize| match runs.iter().any(|run| run.contains(&offset))
    {
        true => at(4.0, width, 1.0),
        false => at(4.0, width, width as f64),
    };
    let windows = mapped_file(&file, Jobs::Ceiling(8), Box::new(delay)).await;
    let blocks: Vec<&[Window]> = windows.split_inclusive(|window| window.closes).collect();
    let shapes: Vec<&str> = blocks.iter().map(|block| block[0].shape.as_str()).collect();
    assert_eq!(shapes, ["rows", "run", "rows", "run"], "{windows:#?}");
    for block in &blocks {
        assert!(block.iter().all(|window| window.shape == block[0].shape), "{block:#?}");
    }
    assert_eq!(settled(blocks[0]), 8, "{windows:#?}");
    assert_eq!(settled(blocks[1]), 1, "{windows:#?}");
    assert_eq!(blocks[2][0].width, 8, "the second `COPY` block opens at the first's");
    assert_eq!(blocks[3][0].width, 1, "the second run opens at the first's");
}
