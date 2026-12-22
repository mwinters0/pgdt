//! **A mapping pass reading an `INSERT` run in pieces maps what its serial
//! read does** (`docs/design/decisions.md`, "D199"): each run offered whole at
//! its start, read a window of pieces at a time on workers, guessed, settled
//! and folded in file order — its map, record and findings, or the refusal
//! that fails it, the serial pass's at every worker count, under each value
//! mode and level. `crates/pgdt/tests/determinism.rs` holds every generated
//! fixture's cache to the serial one byte for byte; this holds the
//! hand-written runs, a refusal among them. That the split is taken it shows
//! by the run windows the interior split dispatched, each a `debug` event
//! under `pgdt::probe` (`interior/width.rs`, `Probe::window`): a serial map
//! dispatches none, and some map at more than one worker one of two pieces
//! or more.

use std::path::Path;
use std::sync::{Arc, Mutex};

use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_fixtures::HAND_WRITTEN_INSERTS;
use pgdt_io::{ByteRangeSource, LocalFileSource};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::{
    RowGroupSize, StatisticsRequest, StatisticsSelection, StatisticsSizing,
};
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};

/// `jobs` workers stated under no allowance, as `checkpoints.rs` writes it.
fn arranged(jobs: usize) -> pgdt_io::Arrangement {
    let request = pgdt_io::ArrangementRequest {
        jobs: pgdt_io::Jobs::Stated(jobs),
        ..pgdt_io::ArrangementRequest::recommended(jobs, None)
    };
    pgdt_io::Arrangement::resolve(&pgdt_io::Allowance::NoneFound, request).unwrap()
}

/// One window's event: its shape and the pieces it was cut into.
#[derive(Default)]
struct Window {
    shape: String,
    pieces: u64,
}

impl Visit for Window {
    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "pieces" {
            self.pieces = value;
        }
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "shape" {
            self.shape = value.to_owned();
        }
    }
    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
}

/// **The run windows of two pieces or more the probe saw**: its `debug`
/// events whose shape is `run`, counted.
#[derive(Clone, Default)]
struct RunWindows(Arc<Mutex<usize>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for RunWindows {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let meta = event.metadata();
        if meta.target() == "pgdt::probe" && *meta.level() == tracing::Level::DEBUG {
            let mut window = Window::default();
            event.record(&mut window);
            if window.shape == "run" && window.pieces >= 2 {
                *self.0.lock().unwrap() += 1;
            }
        }
    }
}

/// The file at `path` mapped at `jobs` workers, reading `chunk` bytes a read,
/// under `statistics` and `invalid`: its map, or the refusal that failed it,
/// as text, and how many run windows of two pieces or more it dispatched.
/// The probe reports each window on the task `map_file` runs on, the
/// leader's, its pieces' reads alone leaving it, so a subscriber set for
/// this thread sees every one.
async fn mapped(
    path: &Path,
    jobs: usize,
    chunk: usize,
    (statistics, invalid): (&StatisticsRequest, PostgresInvalidValues),
) -> (String, usize) {
    let windows = RunWindows::default();
    let subscriber = tracing_subscriber::registry().with(windows.clone());
    let _default = tracing::subscriber::set_default(subscriber);
    let local_file = LocalFileSource::open(path).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let opened = CacheMode::DISABLED.open_source(source, &holdings).await.unwrap();
    let read = ReadOptions::default().with_chunk_size(chunk);
    let cancel = CancellationToken::new();
    let run = map_file(opened, read, &arranged(jobs), invalid, statistics, &cancel).await;
    let shown = match run {
        Ok(run) => format!("{:?}", run.index),
        Err(error) => format!("Err({error})"),
    };
    let split = *windows.0.lock().unwrap();
    (shown, split)
}

/// A dump of two runs of `public.t`'s, written as `--rows-per-insert=5` and
/// as `--inserts` write them, holding a value across lines, a `\v` and, where
/// `refusing`, a field `int4in` refuses, after the DDL declaring it.
fn runs(refusing: bool) -> String {
    let mut file = String::from(
        "SET standard_conforming_strings = on;\n\n\
         CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
         CREATE TABLE public.u (\n    a integer,\n    b text\n);\n\n",
    );
    for statement in 0..40 {
        file.push_str("INSERT INTO public.t VALUES\n");
        for place in 0..5 {
            let i = statement * 5 + place;
            let value = match i {
                _ if i % 13 == 0 => format!("'x\n{i}\ny'"),
                _ if i % 31 == 0 => format!("E'a\\v{i}'"),
                _ => format!("'v{i}'"),
            };
            let a = if refusing && i == 151 { "'w'".to_owned() } else { i.to_string() };
            let end = if place == 4 { ";" } else { "," };
            file.push_str(&format!("\t({a}, {value}){end}\n"));
        }
    }
    file.push_str("\n\n");
    for i in 0..120 {
        let value = if i % 17 == 0 { format!("'p\n{i}'") } else { format!("'q{i}'") };
        file.push_str(&format!("INSERT INTO public.u VALUES ({i}, {value});\n"));
    }
    file.push_str("\n\n--\n-- end\n--\n\n");
    file
}

/// The passes a run is mapped under: a data-level parse gathering at a small
/// size under each value mode, and a metadata-level one.
fn passes() -> Vec<(StatisticsRequest, PostgresInvalidValues)> {
    let data = StatisticsRequest {
        selection: StatisticsSelection::DATA,
        sizing: StatisticsSizing::Stated(RowGroupSize::new(64).unwrap()),
    };
    vec![
        (data.clone(), PostgresInvalidValues::Default),
        (data.clone(), PostgresInvalidValues::Ignore),
        (data, PostgresInvalidValues::Strict),
        (StatisticsRequest::METADATA, PostgresInvalidValues::Default),
    ]
}

/// **Each dump at `paths` maps at every worker count as it maps serially**,
/// read 8 and 64 bytes at a time under each of [`passes`], the serial map
/// dispatching no run window: how many of the other maps dispatched one of
/// two pieces or more.
async fn hold(paths: &[&Path]) -> usize {
    let mut cut = 0;
    for path in paths {
        for (statistics, invalid) in passes() {
            for chunk in [8, 64] {
                let pass = (&statistics, invalid);
                let at =
                    |jobs| format!("{}: {jobs} jobs, {chunk} a read, {invalid:?}", path.display());
                let (serial, windows) = mapped(path, 1, chunk, pass).await;
                assert_eq!(windows, 0, "{}", at(1));
                for jobs in [2, 3, 8] {
                    let (split, windows) = mapped(path, jobs, chunk, pass).await;
                    assert_eq!(split, serial, "{}", at(jobs));
                    cut += usize::from(windows > 0);
                }
            }
        }
    }
    cut
}

/// **A run read in pieces maps as it maps serially**, cut inside its
/// multi-line values and its statements, a refusal failing the pass where the
/// serial pass fails, and a `\v` kept apart.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_mapped_in_pieces_maps_as_it_maps_serially() {
    let dir = tempfile::tempdir().unwrap();
    let mut paths = Vec::new();
    for refusing in [false, true] {
        let path = dir.path().join(format!("refusing-{refusing}.sql"));
        std::fs::write(&path, runs(refusing)).unwrap();
        paths.push(path);
    }
    let paths: Vec<&Path> = paths.iter().map(|path| path.as_path()).collect();
    assert!(hold(&paths).await > 0, "no map cut a run");
}

/// **Every hand-written `INSERT` dump maps in pieces as it maps serially**:
/// the ceiling's forms, a refusal, a dump with no DDL and one under
/// `standard_conforming_strings = off`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_hand_written_insert_dump_maps_in_pieces_as_it_maps_serially() {
    let paths: Vec<_> =
        HAND_WRITTEN_INSERTS.iter().map(|name| pgdt_fixtures::inserts(name).0).collect();
    let paths: Vec<&Path> = paths.iter().map(|path| path.as_path()).collect();
    assert!(hold(&paths).await > 0, "no map cut a run");
}
