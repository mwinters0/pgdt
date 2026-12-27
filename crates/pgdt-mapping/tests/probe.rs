//! **The probe's instrument** (`interior/width.rs`): each lap of a block the
//! interior split reads is one `debug` event under `pgdt::probe`, a `COPY`
//! block's and an `INSERT` run's alike, read at the width the arrangement
//! states, and the laps of a block carry it from its first data byte to
//! its end, the last of them saying it closes it.

use std::path::Path;
use std::sync::{Arc, Mutex};

use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_io::LocalFileSource;
use pgdt_io::OwnedSource;
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::{PostgresInvalidValues, RowSyntax};
use tokio_util::sync::CancellationToken;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};

/// One `scan lap` event, its fields as the probe states them.
#[derive(Debug, Default, Clone, PartialEq)]
struct Lap {
    shape: String,
    width: u64,
    pieces: u64,
    bytes: u64,
    nanos: Option<u64>,
    closes: bool,
}

impl Visit for Lap {
    fn record_u64(&mut self, field: &Field, value: u64) {
        match field.name() {
            "width" => self.width = value,
            "pieces" => self.pieces = value,
            "bytes" => self.bytes = value,
            "nanos" => self.nanos = Some(value),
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

/// Every `debug` event under the probe's target, in the order emitted.
#[derive(Clone, Default)]
struct Laps(Arc<Mutex<Vec<Lap>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Laps {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let meta = event.metadata();
        if meta.target() == "pgdt::probe" && *meta.level() == tracing::Level::DEBUG {
            let mut lap = Lap::default();
            event.record(&mut lap);
            self.0.lock().unwrap().push(lap);
        }
    }
}

/// A dump holding a `COPY` block and two `INSERT` runs, each long enough at
/// 8 bytes a read to be read in several laps.
fn dump() -> String {
    let mut file = String::from(
        "SET standard_conforming_strings = on;\n\n\
         CREATE TABLE public.c (\n    a integer\n);\n\n\
         CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
         CREATE TABLE public.u (\n    a integer,\n    b text\n);\n\n\
         COPY public.c (a) FROM stdin;\n",
    );
    for i in 0..400 {
        file.push_str(&format!("{i}\n"));
    }
    file.push_str("\\.\n\n\n");
    for statement in 0..40 {
        file.push_str("INSERT INTO public.t VALUES\n");
        for place in 0..5 {
            let i = statement * 5 + place;
            let end = if place == 4 { ";" } else { "," };
            file.push_str(&format!("\t({i}, 'x\n{i}'){end}\n"));
        }
    }
    file.push_str("\n\n");
    for i in 0..120 {
        file.push_str(&format!("INSERT INTO public.u VALUES ({i}, 'q{i}');\n"));
    }
    file.push_str("\n\n--\n-- end\n--\n\n");
    file
}

/// The file at `path` mapped at `jobs` stated workers, 8 bytes a read: every
/// lap the probe saw, and each block's syntax, data offset and end.
async fn mapped(path: &Path, jobs: usize) -> (Vec<Lap>, Vec<(RowSyntax, u64, u64)>) {
    let laps = Laps::default();
    let subscriber = tracing_subscriber::registry().with(laps.clone());
    let _default = tracing::subscriber::set_default(subscriber);
    let source = OwnedSource::from(LocalFileSource::open(path).unwrap());
    let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
    let read = ReadOptions::default().with_chunk_size(8);
    let request = pgdt_io::ArrangementRequest {
        jobs: pgdt_io::Jobs::Stated(jobs),
        ..pgdt_io::ArrangementRequest::recommended(jobs, None)
    };
    let arranged = pgdt_io::Arrangement::resolve(&pgdt_io::Allowance::NoneFound, request).unwrap();
    let (statistics, invalid) = (StatisticsRequest::METADATA, PostgresInvalidValues::Default);
    let cancel = CancellationToken::new();
    let run = map_file(opened, read, &arranged, invalid, &statistics, &cancel).await.unwrap();
    let blocks = run
        .index
        .blocks()
        .map(|block| (block.syntax, block.address.data_offset, block.address.end_offset))
        .collect();
    let seen = laps.0.lock().unwrap().clone();
    (seen, blocks)
}

/// The laps of `shape`, one group a block, each group closed by the lap
/// holding its end.
fn groups(laps: &[Lap], shape: &str) -> Vec<Vec<Lap>> {
    let mut groups = vec![Vec::new()];
    for lap in laps.iter().filter(|lap| lap.shape == shape) {
        groups.last_mut().unwrap().push(lap.clone());
        if lap.closes {
            groups.push(Vec::new());
        }
    }
    let open = groups.pop().unwrap();
    assert!(open.is_empty(), "a {shape} lap group never closed: {open:?}");
    groups
}

/// **Every lap is one event at the stated width, timed, and a block's laps
/// tile it**: a `COPY` block's from its first data byte to its end, as many
/// pieces a lap as the width but in its last and in its first, which holds
/// those it was entered by too, and a run's from where its
/// pieces begin to be dispatched to its end, each group closed by the one
/// lap holding the end. Nothing is cut, and so
/// nothing measured, at one worker.
#[tokio::test]
async fn each_lap_is_one_event_and_a_block_s_laps_tile_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("probe.sql");
    std::fs::write(&path, dump()).unwrap();

    let (serial, _) = mapped(&path, 1).await;
    assert_eq!(serial, Vec::new(), "a serial pass cuts no lap");

    for jobs in [2usize, 3] {
        let (laps, blocks) = mapped(&path, jobs).await;
        for lap in &laps {
            assert_eq!(lap.width, jobs as u64, "{lap:?}");
            assert!(lap.nanos.is_some(), "{lap:?}");
        }

        let interior = |copy: bool| -> Vec<u64> {
            let of = blocks.iter().filter(|(syntax, ..)| matches!(syntax, RowSyntax::Copy) == copy);
            of.map(|(_, data, end)| end - data).collect()
        };
        let copies = interior(true);
        let rows = groups(&laps, "rows");
        assert_eq!(rows.len(), 1, "the `COPY` block is cut at {jobs} jobs");
        let (opening, later) = rows[0].split_first().unwrap();
        assert!(opening.pieces > jobs as u64, "{opening:?}");
        let run = laps.iter().filter(|lap| lap.shape == "run");
        for lap in later.iter().chain(run) {
            assert!((1..=jobs as u64).contains(&lap.pieces), "{lap:?}");
            let whole = lap.shape == "run" || lap.closes || lap.pieces == lap.width;
            assert!(whole, "{lap:?}");
        }
        let tiled: Vec<u64> =
            rows.iter().map(|group| group.iter().map(|lap| lap.bytes).sum()).collect();
        assert_eq!(tiled, copies, "at {jobs} jobs");
        assert!(rows[0].len() > 1, "several laps at {jobs} jobs");

        let runs = interior(false);
        let cut = groups(&laps, "run");
        assert!(!cut.is_empty(), "a run is cut at {jobs} jobs");
        assert!(cut.len() <= runs.len());
        for group in &cut {
            let total: u64 = group.iter().map(|lap| lap.bytes).sum();
            assert!(total > 0 && runs.iter().any(|run| total <= *run), "{group:?} of {runs:?}");
            assert!(group.iter().all(|lap| lap.bytes > 0), "{group:?}");
        }
    }
}
