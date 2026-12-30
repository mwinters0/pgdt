//! **What keeps a first parse of a compressed stream to one reader, as `scan
//! arrangement` says it**: the budget where that alone does, with the bytes that
//! seat what was asked, and the source where no budget would seat more
//! (`docs/design/decisions.md`, "D64"). Over a dump, a tar's member and an
//! archive's entry, a block's and a run's. **And what a run says of the tables left
//! once that pass has ended**, which it reads in the pass's budget: nothing of one
//! first read there, and no bytes no allowance provides of one read again.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheMode, Held, colocated_path};
use pgdt_fixtures::{
    EntryMethod, WIDE_TABLE, WideRows, WideStored, tar_fixture, tar_members, tar_of, wide_archive,
};
use pgdt_io::internal::{Told, arrangement_of};
use pgdt_io::{
    Allowance, Arrangement, ArrangementRequest, ByteRangeSource, Jobs, Origin, Parallelism,
    RowWork, WaitPolicy, WorkerMemory,
};
use pgdt_mapping::statistics::{
    StatisticsLevel, StatisticsRequest, StatisticsSelection, StatisticsSizing, StatisticsTarget,
};
use pgdt_mapping::{StoppedIn, map_file};
use pgdt_model::{DataBlock, PostgresInvalidValues, SpanBody};
use tokio_util::sync::CancellationToken;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};

/// One `scan arrangement` line's fields, a count it does not say at zero.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Said {
    jobs: u64,
    ceiling: u64,
    asked: u64,
    bound_by: String,
    would_hold_bytes: Option<u64>,
}

impl Visit for Said {
    fn record_u64(&mut self, field: &Field, value: u64) {
        match field.name() {
            "jobs" => self.jobs = value,
            "ceiling" => self.ceiling = value,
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

/// The file at `path` mapped as `request` asks, over what `cache` holds of it and
/// under what `arranged` makes of its source: every line it said of its arrangement,
/// and how many blocks and runs several readers took pieces of. Stopped as the last
/// of `stops` of those ends, where it is stated.
async fn said_of(
    path: &Path,
    cache: &CacheMode,
    arranged: impl FnOnce(&dyn ByteRangeSource) -> Arrangement,
    request: &StatisticsRequest,
    stops: Option<usize>,
) -> (Vec<Said>, usize) {
    let lines = Lines::default();
    let subscriber = tracing_subscriber::registry().with(lines.clone());
    let _default = tracing::subscriber::set_default(subscriber);
    let opened = cache.open(&Origin::local(path)).await.unwrap();
    let (shared, cancel) = (Arc::new(AtomicUsize::new(0)), CancellationToken::new());
    let (heard, stop) = (Arc::clone(&shared), cancel.clone());
    opened.source.holdings().tap(move |told| match told {
        Told::Policy(WaitPolicy::MayWait) => {
            heard.fetch_add(1, Ordering::Relaxed);
        }
        Told::Policy(WaitPolicy::NeverWait) if stops == Some(heard.load(Ordering::Relaxed)) => {
            stop.cancel();
        }
        _ => {}
    });
    let arranged = arranged(opened.source.as_ref());
    let invalid = PostgresInvalidValues::Default;
    let run = map_file(opened, ReadOptions::default(), &arranged, invalid, request, &cancel);
    assert_eq!(run.await.unwrap().interrupted, stops.map(|_| StoppedIn::Mapping));
    let said = lines.0.lock().unwrap().clone();
    (said, shared.load(Ordering::Relaxed))
}

/// [`said_of`] with no cache, by `jobs` workers inside `budget`: its one line.
async fn mapped(
    path: &Path,
    jobs: usize,
    budget: u64,
    request: &StatisticsRequest,
) -> (Option<Said>, usize) {
    let arranged = |_: &dyn ByteRangeSource| arrangement_of(Parallelism::workers(jobs, budget));
    let (mut said, shared) = said_of(path, &CacheMode::DISABLED, arranged, request, None).await;
    assert!(said.len() <= 1, "once a pass: {said:?}");
    (said.pop(), shared)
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
    // Its first table holding rows long: a member's length is stated, and one no longer
    // than a reader is billed is not shared. Those after it are first read once the pass
    // has ended.
    let tar = std::fs::read(tar_fixture(16, "types", "tar")).unwrap();
    let (mut members, ends) = (tar_members(&tar), "\\.\n\n\n");
    let first = members.iter_mut().find(|(name, bytes)| {
        name.ends_with(".dat") && name != "toc.dat" && bytes.len() > ends.len()
    });
    let (_, rows) = first.unwrap();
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
                ..Said::default()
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
            let source = Said { jobs: 1, asked: 4, bound_by, ..Said::default() };
            assert_eq!((said, shared), (Some(source), 0), "{} in {budget}", path.display());
        }
    }
}

/// What a run gathering rows at `jobs` is carved under `allowance` bytes, by what
/// `source` recommends.
fn carved(source: &dyn ByteRangeSource, jobs: Jobs, allowance: u64) -> Arrangement {
    let chunk = ReadOptions::default().chunk();
    let request = ArrangementRequest::of(source, chunk, RowWork::Recorded, None);
    let request = ArrangementRequest { jobs, ..request };
    Arrangement::resolve(&Allowance::Stated(allowance), request).unwrap()
}

/// Room for one reader of no parcel.
const LEAST: u64 = 448 << 20;

/// More than any run here is carved.
const AMPLE: u64 = 16 << 30;

fn ample(jobs: Jobs) -> impl Fn(&dyn ByteRangeSource) -> Arrangement {
    move |source| carved(source, jobs, AMPLE)
}

/// Carved a reader short of the four it states, under the widest allowance that does.
fn a_reader_short(source: &dyn ByteRangeSource) -> Arrangement {
    let four = Jobs::Stated(4);
    let budget = |arrangement: &Arrangement| arrangement.parallelism().budget_bytes();
    let whole = budget(&carved(source, four, AMPLE));
    let steps = (0..).map(|step| carved(source, four, LEAST + step * (16 << 20)));
    steps.take_while(|arrangement| budget(arrangement) < whole).last().unwrap()
}

/// Every table gathered, no group of one holding more rows than any here is gathered
/// at first, so that each long one is read again.
fn read_again() -> StatisticsRequest {
    let sizing = StatisticsSizing::Density { min_rows: None, max_rows: Some(1 << 10) };
    StatisticsRequest { sizing, ..StatisticsRequest::DATA }
}

/// A line of `delivered` readers of four asked for, the budget what is short.
fn short(delivered: u64, would_hold_bytes: Option<u64>) -> Said {
    let bound_by = "budget".to_owned();
    Said { jobs: delivered, asked: 4, bound_by, would_hold_bytes, ..Said::default() }
}

/// A dump of a table for each of `rows`, holding as many rows of a hundred bytes or
/// so, compressed as `suffix` says.
fn dump(dir: &Path, rows: &[u64], suffix: &str) -> PathBuf {
    let (mut ddl, mut blocks) = (String::new(), String::new());
    for (table, rows) in rows.iter().enumerate() {
        let columns = "    a integer,\n    b text\n";
        ddl.push_str(&format!("CREATE TABLE public.t{table} (\n{columns});\n\n"));
        blocks.push_str(&format!("COPY public.t{table} (a, b) FROM stdin;\n"));
        for row in 0..*rows {
            blocks.push_str(&format!("{row}\t{:0>90}\n", row * 7919 % 10_007));
        }
        blocks.push_str("\\.\n\n\n");
    }
    written(dir, &format!("t{}.sql", rows.len()), (ddl + &blocks).as_bytes(), suffix)
}

/// Rows enough for a table to span several pallets.
const LONG: u64 = 700_000;

/// **A table first read once the run's own pass has ended goes unsaid**, though the
/// index it is read by would seat fewer readers in what the pass was given than were
/// asked for: in a dump whose pass ends in its preamble, in a tar's member inside such
/// a one, and in a dump's last few rows, past a table shared among readers. Under a
/// ceiling, what may read is said and nothing short of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_table_first_read_once_the_pass_has_ended_goes_unsaid() {
    let dir = tempfile::tempdir().unwrap();
    let tar = std::fs::read(tar_fixture(16, "types", "tar")).unwrap();
    for (path, ceiling) in [
        // A single pallet, which one reader has whole.
        (dump(dir.path(), &[1_000, 1_000], ".zst"), 1),
        (dump(dir.path(), &[1_000, 1_000], ".lz4"), 1),
        (written(dir.path(), "types.tar", &tar, ".zst"), 1),
        // The pass's thread is one of the four.
        (dump(dir.path(), &[LONG, 10, 10], ".zst"), 3),
    ] {
        let (cache, request) = (CacheMode::DISABLED, StatisticsRequest::DATA);
        let said = async |jobs| said_of(&path, &cache, ample(jobs), &request, None).await.0;
        assert_eq!(said(Jobs::Stated(4)).await, [], "{}", path.display());
        let ceiling = Said { ceiling, ..Said::default() };
        assert_eq!(said(Jobs::Ceiling(4)).await, [ceiling], "{}", path.display());
    }
}

/// **Blocks read again once the pass has ended name the budget and no bytes**, no
/// allowance carving the run as many as would seat what was asked; and a dump indexed
/// before the run, carved by its index, seats it, or names the bytes that do.
#[tokio::test(flavor = "multi_thread")]
async fn blocks_read_again_name_only_bytes_an_allowance_provides() {
    let dir = tempfile::tempdir().unwrap();
    let path = dump(dir.path(), &[LONG], ".zst");
    let request = read_again();
    let said =
        async |jobs| said_of(&path, &CacheMode::DISABLED, ample(jobs), &request, None).await.0;
    assert_eq!(said(Jobs::Stated(4)).await, [short(3, None)]);
    let under = |ceiling, asked, bound_by: &str| {
        let bound_by = bound_by.to_owned();
        Said { ceiling, asked, bound_by, ..Said::default() }
    };
    // The pass's thread is one of the four it may read at.
    let ceilings = [under(3, 0, ""), under(3, 4, "budget")];
    assert_eq!(said(Jobs::Ceiling(4)).await, ceilings);
    // Under a budget holding no parcel of the index, its source is what is short of
    // one, and no allowance seats four of it either.
    let tight = |source: &dyn ByteRangeSource| carved(source, Jobs::Stated(4), LEAST);
    let (said, _) = said_of(&path, &CacheMode::DISABLED, tight, &request, None).await;
    let bound_by = "source".to_owned();
    let uncut = Said { jobs: 1, asked: 4, bound_by, ..Said::default() };
    assert_eq!((said.len(), said.last()), (2, Some(&uncut)), "{said:?}");

    let cache = CacheMode::enabled(colocated_path(&path));
    said_of(&path, &cache, ample(Jobs::Stated(4)), &StatisticsRequest::METADATA, None).await;
    let source = cache.open(&Origin::local(&path)).await.unwrap().source;
    let chunk = ReadOptions::default().chunk();
    let index = source.default_worker_memory(chunk, RowWork::Recorded).unwrap().at(4);
    let held = std::fs::read(colocated_path(&path)).unwrap();
    let (said, shared) =
        said_of(&path, &cache, a_reader_short, &StatisticsRequest::DATA, None).await;
    assert_eq!((said, shared), (vec![short(3, Some(index))], 1));
    // As a block its map lists and no pass has read is, a first read of it.
    let opened = cache.open(&Origin::local(&path)).await.unwrap();
    let Held::Loaded(loaded) = opened.cache else { panic!("the parse left a cache") };
    let mut map = loaded.index;
    for span in &mut map.spans {
        if let SpanBody::Data(DataBlock::Rows(block)) = &span.body {
            span.body = SpanBody::Data(DataBlock::Unread(block.unread()));
        }
    }
    opened.writer.finish(&opened.watch, &opened.source, &map).await.unwrap();
    drop((opened.source, opened.writer));
    let (said, shared) =
        said_of(&path, &cache, a_reader_short, &StatisticsRequest::DATA, None).await;
    assert_eq!((said, shared), (vec![short(3, Some(index))], 1), "first read");
    std::fs::write(colocated_path(&path), held).unwrap();
    let four = ample(Jobs::Stated(4));
    let (said, shared) = said_of(&path, &cache, four, &StatisticsRequest::DATA, None).await;
    assert_eq!((said, shared), (vec![], 1));
}

/// **A dump no budget would cut names no bytes**, whichever run indexed it: one of a
/// single pallet, whose only reader nothing is short of.
#[tokio::test(flavor = "multi_thread")]
async fn a_dump_of_one_pallet_names_no_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dump(dir.path(), &[1_000], ".zst");
    let cache = CacheMode::enabled(colocated_path(&path));
    let four = || ample(Jobs::Stated(4));
    said_of(&path, &cache, four(), &StatisticsRequest::METADATA, None).await;
    let (said, _) = said_of(&path, &cache, four(), &StatisticsRequest::DATA, None).await;
    let bound_by = "source".to_owned();
    assert_eq!(said, [Said { jobs: 1, asked: 4, bound_by, ..Said::default() }]);
}

/// **An archive's entry this run indexed and reads again names the bytes where an
/// allowance provides them**: where an earlier run indexed another as long, by which
/// this one was carved too, and not where none was.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_read_again_names_bytes_where_the_archive_was_carved_by_an_index() {
    let dir = tempfile::tempdir().unwrap();
    let stored = WideStored::Directory(".zst");
    let path = wide_archive(dir.path(), stored, (WideRows::Copy, 1_500_000), |stream| stream).await;
    // A second table as long, whose columns are the first's, ahead of it.
    let opened = CacheMode::DISABLED.open(&Origin::local(&path)).await.unwrap();
    let entries = opened.contents.unwrap().index.archive.unwrap().entries.clone();
    let file = |table: &str| {
        let entry = entries.iter().find(|entry| entry.name.table.as_deref() == Some(table));
        path.join(entry.unwrap().file.as_ref().unwrap().found.as_ref().unwrap())
    };
    let ahead = "public.empty_table";
    std::fs::copy(file(WIDE_TABLE), file(ahead)).unwrap();

    // The one ahead read once, so that only the other is read again.
    let ahead = StatisticsTarget::Table(ahead.to_owned());
    let overrides = vec![(ahead, StatisticsLevel::Metadata)];
    let selection = StatisticsSelection { overrides, ..StatisticsSelection::DATA };
    let request = StatisticsRequest { selection, ..read_again() };
    let four = || ample(Jobs::Stated(4));
    let (said, _) = said_of(&path, &CacheMode::DISABLED, four(), &request, None).await;
    assert_eq!(said.last(), Some(&short(3, None)), "{said:?}");

    let cache = CacheMode::enabled(colocated_path(&path));
    // Sized as the run after it asks, so that nothing it read is read again there. Two
    // short tables lie ahead of the long one.
    said_of(&path, &cache, four(), &read_again(), Some(3)).await;
    let Held::Loaded(held) = cache.open(&Origin::local(&path)).await.unwrap().cache else {
        panic!("the parse left a cache")
    };
    let rows = held.index.blocks().map(|block| block.record.row_count);
    assert_eq!(rows.collect::<Vec<_>>(), [3, 2, 1_500_000]);
    let (said, _) = said_of(&path, &cache, a_reader_short, &request, None).await;
    let told = said.last().and_then(|said| said.would_hold_bytes);
    assert!(told.is_some(), "{said:?}");
    assert_eq!(said.last(), Some(&short(3, told)), "{said:?}");
}

/// **A budget no source's cost was carved for names bytes only within itself**: an
/// embedder stating a cost of its own, or none, is told that the budget is short and
/// not of bytes a larger allowance leaves out of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_budget_an_embedder_states_outright_names_none_past_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dump(dir.path(), &[LONG], ".zst");
    let bill = bill(&path).await;
    let stating = |each: u64| {
        move |_: &dyn ByteRangeSource| {
            let cost = Some(WorkerMemory::per_worker(each));
            let request = ArrangementRequest::recommended(4, cost);
            let request = ArrangementRequest { jobs: Jobs::Stated(4), ..request };
            Arrangement::resolve(&Allowance::Stated(AMPLE), request).unwrap()
        }
    };
    let (cache, request) = (CacheMode::DISABLED, StatisticsRequest::DATA);
    let each = (bill.at(4) - 1) / 4;
    let (said, _) = said_of(&path, &cache, stating(each), &request, None).await;
    assert_eq!(said, [short(3, None)]);
    let (said, _) = said_of(&path, &cache, stating(each + 1), &request, None).await;
    assert_eq!(said, []);
}
