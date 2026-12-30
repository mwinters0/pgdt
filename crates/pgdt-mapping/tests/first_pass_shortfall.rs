//! **What keeps a first parse of a compressed stream to one reader, as `scan
//! arrangement` says it**: the budget where that alone does, with the bytes that
//! seat what was asked, and the source where no budget would seat more
//! (`docs/design/decisions.md`, "D64"). Over a dump, a tar's member and an
//! archive's entry, a block's and a run's.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_fixtures::{
    EntryMethod, WideRows, WideStored, tar_fixture, tar_members, tar_of, wide_archive,
};
use pgdt_io::internal::{Told, arrangement_of};
use pgdt_io::{Origin, Parallelism, RowWork, WaitPolicy, WorkerMemory};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};

/// One `scan arrangement` line's fields.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Said {
    jobs: u64,
    asked: u64,
    bound_by: String,
    would_hold_bytes: Option<u64>,
}

impl Visit for Said {
    fn record_u64(&mut self, field: &Field, value: u64) {
        match field.name() {
            "jobs" => self.jobs = value,
            "asked" => self.asked = value,
            "would_hold_bytes" => self.would_hold_bytes = Some(value),
            _ => {}
        }
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "bound_by" {
            self.bound_by = value.to_owned();
        }
    }
    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
}

/// Every such line said on the thread it is set for, the leader's.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<Said>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Lines {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        if event.metadata().fields().field("bound_by").is_some() {
            let mut said = Said::default();
            event.record(&mut said);
            self.0.lock().unwrap().push(said);
        }
    }
}

/// The file at `path` mapped as `request` asks by `jobs` workers inside `budget`:
/// what it said of its arrangement, and how many blocks and runs several readers
/// took pieces of.
async fn mapped(
    path: &Path,
    jobs: usize,
    budget: u64,
    request: &StatisticsRequest,
) -> (Option<Said>, usize) {
    let lines = Lines::default();
    let subscriber = tracing_subscriber::registry().with(lines.clone());
    let _default = tracing::subscriber::set_default(subscriber);
    let opened = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
    let shared = Arc::new(AtomicUsize::new(0));
    let heard = Arc::clone(&shared);
    opened.source.holdings().tap(move |told| {
        if let Told::Policy(WaitPolicy::MayWait) = told {
            heard.fetch_add(1, Ordering::Relaxed);
        }
    });
    let arranged = arrangement_of(Parallelism::workers(jobs, budget));
    let (invalid, cancel) = (PostgresInvalidValues::Default, CancellationToken::new());
    map_file(opened, ReadOptions::default(), &arranged, invalid, request, &cancel).await.unwrap();
    let mut said = lines.0.lock().unwrap().clone();
    assert!(said.len() <= 1, "once a pass: {said:?}");
    (said.pop(), shared.load(Ordering::Relaxed))
}

/// What a run gathering the rows of the file at `path` is billed.
async fn bill(path: &Path) -> WorkerMemory {
    let source = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap().source;
    let chunk = ReadOptions::default().chunk_size_bytes;
    source.default_worker_memory(chunk, RowWork::Recorded).unwrap()
}

/// `text` compressed as `suffix` says, in a file of `dir` called `name`.
fn written(dir: &Path, name: &str, text: &[u8], suffix: &str) -> PathBuf {
    let path = dir.join(format!("{name}{suffix}"));
    std::fs::write(&path, pgdt_fixtures::compressed_as(text, suffix)).unwrap();
    path
}

/// Each stream a first pass reads, its rows many chunks long: a dump of a block and
/// of a run under each codec, a tar compressed whole, and an archive's entries.
async fn streams(dir: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let declared = "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n";
    let mut block = format!("{declared}COPY public.t (a, b) FROM stdin;\n");
    let mut run = format!("SET standard_conforming_strings = on;\n\n{declared}");
    for row in 0..750_000 {
        block.push_str(&format!("{row}\tvalue {}\n", row * 7919_u64 % 10_007));
    }
    for row in 0..200_000 {
        run.push_str(&format!("INSERT INTO public.t VALUES ({row}, 'value {}');\n", row % 97));
    }
    block.push_str("\\.\n");
    for suffix in [".gz", ".zst", ".lz4"] {
        paths.push(written(dir, "block.sql", block.as_bytes(), suffix));
    }
    paths.push(written(dir, "run.sql", run.as_bytes(), ".zst"));

    let held = |name: &str| {
        let held = dir.join(name);
        std::fs::create_dir(&held).unwrap();
        held
    };
    let copy = (WideRows::Copy, 350_000);
    // The last of its tables long: a member's length is stated, and one no longer than
    // a reader is billed is not shared. One after it, read once the pass has ended,
    // would be arranged by the index in what the pass was given (`KD267`).
    let tar = std::fs::read(tar_fixture(16, "types", "tar")).unwrap();
    let (mut members, ends) = (tar_members(&tar), "\\.\n\n\n");
    let last = members.iter_mut().rev().find(|(name, bytes)| {
        name.ends_with(".dat") && name != "toc.dat" && bytes.len() > ends.len()
    });
    let (_, rows) = last.unwrap();
    let held_rows = rows.len() - ends.len();
    rows.truncate(held_rows);
    *rows = rows.repeat((32 << 20) / held_rows);
    rows.extend_from_slice(ends.as_bytes());
    paths.push(written(dir, "whole.tar", &tar_of(&members, true), ".zst"));
    for (name, stored, rows) in [
        ("custom", WideStored::Custom(EntryMethod::Gzip), copy),
        ("gz", WideStored::Directory(".gz"), copy),
        ("lz4", WideStored::Directory(".lz4"), copy),
        ("inserts", WideStored::Directory(".zst"), (WideRows::Inserts, 200_000)),
    ] {
        paths.push(wide_archive(&held(name), stored, rows, |stream| stream).await);
    }
    paths
}

/// **A budget a byte short of the pass and one reader says so, and the bytes it
/// says seat what was asked**: a run holding them corrects nothing and shares its
/// rows, and one a byte short of them is short again, by the same number.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_pass_its_budget_alone_holds_back_says_what_seats_what_was_asked() {
    let dir = tempfile::tempdir().unwrap();
    let request = StatisticsRequest::DATA;
    for path in streams(dir.path()).await {
        let bill = bill(&path).await;
        for jobs in [2, 4] {
            let what = format!("{} at {jobs}", path.display());
            let (said, shared) = mapped(&path, jobs, bill.at(2) - 1, &request).await;
            let said = said.expect("it is short of a reader");
            let told = said.would_hold_bytes.expect("the budget's says what would do");
            let short = |delivered| Said {
                jobs: delivered,
                asked: jobs as u64,
                bound_by: "budget".to_owned(),
                would_hold_bytes: Some(told),
            };
            assert_eq!((&said, shared), (&short(1), 0), "{what}");

            let (said, shared) = mapped(&path, jobs, told, &request).await;
            assert_eq!(said, None, "{what}: given what it was told");
            assert_eq!(shared > 0, jobs > 2, "{what}: {shared}");
            let (said, _) = mapped(&path, jobs, told - 1, &request).await;
            assert_eq!(said, Some(short(jobs as u64 - 1)), "{what}: a byte short of it");
        }
        let (said, _) = mapped(&path, 1, bill.at(2) - 1, &request).await;
        assert_eq!(said, None, "{}: one worker is what was asked", path.display());
    }
}

/// **A first pass whose rows are only passed by is one reader's at any budget**, so
/// the source is named, with no bytes, whether or not the budget holds the pass
/// ahead of its readers too.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_pass_its_source_holds_to_one_reader_names_no_budget() {
    let dir = tempfile::tempdir().unwrap();
    for path in streams(dir.path()).await {
        for budget in [bill(&path).await.at(2) - 1, 4 << 30] {
            let (said, shared) = mapped(&path, 4, budget, &StatisticsRequest::METADATA).await;
            let bound_by = "source".to_owned();
            let source = Said { jobs: 1, asked: 4, bound_by, would_hold_bytes: None };
            assert_eq!((said, shared), (Some(source), 0), "{} in {budget}", path.display());
        }
    }
}
