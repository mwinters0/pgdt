//! **A mapping pass reading an `INSERT` run in pieces maps what its serial
//! read does** (`docs/design/decisions.md`, "D199"): each run offered whole at
//! its start, read in pieces on workers, guessed, settled and folded in file
//! order — its map, record and findings, or the refusal
//! that fails it, the serial pass's at every worker count, under each value
//! mode and level. `crates/pgdt/tests/determinism.rs` holds every generated
//! plain fixture's cache to the serial one byte for byte; this holds the
//! hand-written runs, a refusal among them. That the split is taken it shows
//! by the run laps the interior split timed, each a `debug` event
//! under `pgdt::probe` (`interior/width.rs`, `Probe::lap`): a serial map
//! times none, and some map at more than one worker one of two pieces
//! or more.

use std::path::Path;
use std::sync::{Arc, Mutex};

use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_fixtures::HAND_WRITTEN_INSERTS;
use pgdt_io::Origin;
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

/// One lap's event: its shape and the pieces folded in it.
#[derive(Default)]
struct Lap {
    shape: String,
    pieces: u64,
}

impl Visit for Lap {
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

/// **The run laps of two pieces or more the probe saw**: its `debug`
/// events whose shape is `run`, counted.
#[derive(Clone, Default)]
struct RunLaps(Arc<Mutex<usize>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for RunLaps {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let meta = event.metadata();
        if meta.target() == "pgdt::probe" && *meta.level() == tracing::Level::DEBUG {
            let mut lap = Lap::default();
            event.record(&mut lap);
            if lap.shape == "run" && lap.pieces >= 2 {
                *self.0.lock().unwrap() += 1;
            }
        }
    }
}

/// The file at `path` mapped at `jobs` workers, reading `chunk` bytes a read,
/// under `statistics` and `invalid`: its map, or the refusal that failed it,
/// as text, and how many run laps of two pieces or more it timed.
/// The probe reports each lap on the task `map_file` runs on, the
/// leader's, its pieces' reads alone leaving it, so a subscriber set for
/// this thread sees every one.
async fn mapped(
    path: &Path,
    jobs: usize,
    chunk: usize,
    pass: (&StatisticsRequest, PostgresInvalidValues),
) -> (String, usize) {
    mapped_reading(path, jobs, ReadOptions::default().with_chunk_size(chunk), pass).await
}

/// [`mapped`] as `read` says.
async fn mapped_reading(
    path: &Path,
    jobs: usize,
    read: ReadOptions,
    (statistics, invalid): (&StatisticsRequest, PostgresInvalidValues),
) -> (String, usize) {
    let laps = RunLaps::default();
    let subscriber = tracing_subscriber::registry().with(laps.clone());
    let _default = tracing::subscriber::set_default(subscriber);
    let opened = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
    let cancel = CancellationToken::new();
    let run = map_file(opened, read, &arranged(jobs), invalid, statistics, &cancel).await;
    let shown = match run {
        Ok(run) => format!("{:?}", run.index),
        Err(error) => format!("Err({error})"),
    };
    let split = *laps.0.lock().unwrap();
    (shown, split)
}

/// A dump of a run of `public.t`'s and one of `public.u`'s, written as
/// `--rows-per-insert=5` and as `--inserts` write them, holding a value across lines, a `\v` and, where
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
/// timing no run lap: how many of the other maps timed one of
/// two pieces or more.
async fn hold(paths: &[&Path]) -> usize {
    let mut cut = 0;
    for path in paths {
        for (statistics, invalid) in passes() {
            for chunk in [8, 64] {
                let pass = (&statistics, invalid);
                let at =
                    |jobs| format!("{}: {jobs} jobs, {chunk} a read, {invalid:?}", path.display());
                let (serial, laps) = mapped(path, 1, chunk, pass).await;
                assert_eq!(laps, 0, "{}", at(1));
                for jobs in [2, 3, 8] {
                    let (split, laps) = mapped(path, jobs, chunk, pass).await;
                    assert_eq!(split, serial, "{}", at(jobs));
                    cut += usize::from(laps > 0);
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
/// the ceiling's forms, generated columns' under `--column-inserts`, a
/// refusal, a dump with no DDL and one under `standard_conforming_strings =
/// off`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_hand_written_insert_dump_maps_in_pieces_as_it_maps_serially() {
    let paths: Vec<_> =
        HAND_WRITTEN_INSERTS.iter().map(|name| pgdt_fixtures::inserts(name).0).collect();
    let paths: Vec<&Path> = paths.iter().map(|path| path.as_path()).collect();
    assert!(hold(&paths).await > 0, "no map cut a run");
}

/// **A value a strict parse refuses fails the pass ahead of a later failure of
/// its own piece**, a line past the bound a few statements on, as it does read
/// serially: what a piece recorded is folded before its failure is raised.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_value_is_raised_ahead_of_its_piece_s_later_failure() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("both.sql");
    let mut file = runs(false);
    for i in 0..40 {
        let a = if i == 20 { "'w'".to_owned() } else { i.to_string() };
        file.push_str(&format!("INSERT INTO public.u VALUES ({a}, 'q');\n"));
        if i == 22 {
            let long = "x".repeat(2000);
            file.push_str(&format!("INSERT INTO public.u VALUES (1, '{long}');\n"));
        }
    }
    std::fs::write(&path, file).unwrap();
    let (statistics, invalid) = (StatisticsRequest::METADATA, PostgresInvalidValues::Strict);
    let mut cut = 0;
    for chunk in [64, 512] {
        let read = ReadOptions::default().with_chunk_size(chunk);
        let read = pgdt_dump::internal::with_line_bound(read, 1000);
        let (serial, _) = mapped_reading(&path, 1, read, (&statistics, invalid)).await;
        assert!(serial.contains("integer"), "the value, not the line: {serial}");
        for jobs in [2, 3, 8] {
            let (split, laps) = mapped_reading(&path, jobs, read, (&statistics, invalid)).await;
            assert_eq!(split, serial, "{jobs} jobs, {chunk} a read");
            cut += usize::from(laps > 0);
        }
    }
    assert!(cut > 0, "no map cut a run");
}

/// **A run whose values hold lines that read as its own maps as it maps
/// serially**: a piece whose cut line is one is guessed wrong and read again
/// beside those out, over a plain file and over a compressed one, whose pieces
/// free their readers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_whose_guesses_are_refuted_maps_as_it_maps_serially() {
    let mut file = String::from(
        "SET standard_conforming_strings = on;\n\n\
         CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n",
    );
    for statement in 0..400 {
        file.push_str("INSERT INTO public.t VALUES\n");
        for place in 0..5 {
            let i = statement * 5 + place;
            let value = match i % 7 {
                0 => format!("'x\n\t({i}, ''y''),\n\t({i}, ''z'');\n{}'", i * 7919 % 10_007),
                1 => format!("'x\nINSERT INTO public.t VALUES\n\t({i}, ''y'')'"),
                _ => format!("'v{}'", i * 7919 % 10_007),
            };
            let end = if place == 4 { ";" } else { "," };
            file.push_str(&format!("\t({i}, {value}){end}\n"));
        }
    }
    file.push_str("\n\n--\n-- end\n--\n\n");
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("refuted.sql");
    std::fs::write(&plain, &file).unwrap();
    let xz = std::process::Command::new("xz")
        .args(["--keep", "--block-size=2KiB", "--lzma2=preset=0,dict=4KiB"])
        .arg(&plain)
        .status();
    let written = xz.expect("`xz` is not runnable, so this test cannot build its input.");
    assert!(written.success(), "xz failed");
    let compressed = dir.path().join("refuted.sql.xz");
    for (path, chunks) in [(&plain, [8, 64, 256]), (&compressed, [64, 256, 1024])] {
        for (statistics, invalid) in passes() {
            for chunk in chunks {
                let pass = (&statistics, invalid);
                let (serial, laps) = mapped(path, 1, chunk, pass).await;
                assert!(laps == 0 && !serial.starts_with("Err"), "{serial}");
                for jobs in [2, 3, 4, 8] {
                    let at = format!("{}: {jobs} jobs, {chunk} a read", path.display());
                    let (split, laps) = mapped(path, jobs, chunk, pass).await;
                    assert_eq!(split, serial, "{at}");
                    assert!(laps > 0, "{at}: no run cut");
                }
            }
        }
    }
}
