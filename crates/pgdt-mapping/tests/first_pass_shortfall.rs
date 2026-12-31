//! **What keeps a first parse of a compressed stream to one reader, as `scan
//! arrangement` says it**: the budget where that alone does, with the bytes that
//! seat what was asked, and the source where no budget would seat more
//! (`docs/design/decisions.md`, "D64"). Over a dump, a tar's member and an
//! archive's entry, a block's and a run's. **And what a run says of the tables left
//! once that pass has ended**, which it reads in the pass's budget: nothing of one
//! first read there, and no bytes no allowance provides of one read again.
//!
//! **And that the line says of a run what is the run's**: over an indexed file as over
//! a stream still being indexed, no reader there is no piece for, no entry of a piece
//! or few and no table a run gathering others passes by, the table behind them that is
//! short said instead; and bytes that seat the count typed over every table.

use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheMode, Held, Opened, colocated_path};
use pgdt_dump::internal::block_source;
use pgdt_fixtures::{
    EntryMethod, WIDE_TABLE, WideRows, WideStored, archive_fixture, recompressed_archive,
    tar_fixture, tar_members, tar_of, wide_archive, with_stream, zstd_windowed,
};
use pgdt_io::internal::{Told, arrangement_of, zstd_indexed_in_memory};
use pgdt_io::{
    Allowance, Arrangement, ArrangementRequest, ByteRangeSource, CompressedFileSource,
    CompressionIndex, Jobs, Origin, OwnedSource, Parallelism, RowWork, WaitPolicy, WorkerMemory,
};
use pgdt_mapping::statistics::{
    StatisticsLevel, StatisticsRequest, StatisticsSelection, StatisticsSizing, StatisticsTarget,
};
use pgdt_mapping::{StoppedIn, map_file};
use pgdt_model::{DataBlock, EntryData, PostgresInvalidValues, SpanBody};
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
    said_by(cache.open(&Origin::local(path)).await.unwrap(), arranged, request, stops).await
}

/// [`said_of`] the file `opened` holds.
async fn said_by(
    opened: Opened,
    arranged: impl FnOnce(&dyn ByteRangeSource) -> Arrangement,
    request: &StatisticsRequest,
    stops: Option<usize>,
) -> (Vec<Said>, usize) {
    let lines = Lines::default();
    let subscriber = tracing_subscriber::registry().with(lines.clone());
    let _default = tracing::subscriber::set_default(subscriber);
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
            assert_eq!((said, shared), (Some(uncut()), 0), "{} in {budget}", path.display());
        }
    }
}

/// A line of a source leaving one reader of four asked for, at any budget.
fn uncut() -> Said {
    Said { jobs: 1, asked: 4, bound_by: "source".to_owned(), ..Said::default() }
}

/// A line of a run stating no count, that may read at `ceiling` and no more.
fn ceiling(ceiling: u64) -> Said {
    Said { ceiling, ..Said::default() }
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

/// Rows enough for an archive's entry to span more pallets than that too.
const ENTRY: u64 = 3_600_000;

/// More than any run here is carved.
const AMPLE: u64 = 16 << 30;

fn ample(jobs: Jobs) -> impl Fn(&dyn ByteRangeSource) -> Arrangement {
    move |source| carved(source, jobs, AMPLE)
}

/// Carved a reader short of the four it states, under the widest allowance that does.
fn a_reader_short(source: &dyn ByteRangeSource) -> Arrangement {
    let whole = carved(source, Jobs::Stated(4), AMPLE).parallelism().budget_bytes();
    short_of(source, whole)
}

/// Four stated, carved a budget short of `bytes` under the widest allowance that does.
fn short_of(source: &dyn ByteRangeSource, bytes: u64) -> Arrangement {
    let steps = (0..).map(|step| carved(source, Jobs::Stated(4), (400 + step) << 20));
    let short = |run: &Arrangement| run.parallelism().budget_bytes() < bytes;
    steps.take_while(short).last().unwrap()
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

/// The same under a ceiling, the pass's thread one of the four and a reader more missing.
fn under_a_ceiling() -> Said {
    Said { ceiling: 3, asked: 4, bound_by: "budget".to_owned(), ..Said::default() }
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

/// Rows enough for a table to span more pallets than any run here seats readers.
const LONG: u64 = 1_100_000;

/// Rows enough for as many pallets as a run a reader short of four seats.
const THREE_PALLETS: u64 = 600_000;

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
        assert_eq!(said(Jobs::Ceiling(4)).await, [self::ceiling(ceiling)], "{}", path.display());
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
    // The pass's thread is one of the four it may read at.
    let ceilings = [ceiling(3), under_a_ceiling()];
    assert_eq!(said(Jobs::Ceiling(4)).await, ceilings);
    // With no count typed a larger allowance raises the count with the budget: one
    // holding what four would is asked for more.
    let few = |source: &dyn ByteRangeSource| {
        let run = carved(source, Jobs::Ceiling(24), 600 << 20);
        assert_eq!((run.parallelism().jobs(), run.most_budget() > None), (4, true));
        run
    };
    let (unstated, _) = said_of(&path, &CacheMode::DISABLED, few, &request, None).await;
    assert_eq!(unstated, ceilings);
    // A budget holding no parcel of the index leaves one reader of it, and no
    // allowance seats four of it either.
    let tight = |source: &dyn ByteRangeSource| carved(source, Jobs::Stated(4), LEAST);
    let (said, _) = said_of(&path, &CacheMode::DISABLED, tight, &request, None).await;
    assert_eq!((said.len(), said.last()), (2, Some(&short(1, None))), "{said:?}");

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

/// **A file no budget would cut names the source and no bytes**, whichever run indexed
/// it: a dump of a single pallet, and a tar in one, whose every member is as short.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_of_one_pallet_names_no_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let tar = std::fs::read(tar_fixture(16, "types", "tar")).unwrap();
    let tar = written(dir.path(), "types.tar", &tar, ".zst");
    for path in [dump(dir.path(), &[1_000], ".zst"), tar] {
        let cache = CacheMode::enabled(colocated_path(&path));
        let four = || ample(Jobs::Stated(4));
        said_of(&path, &cache, four(), &StatisticsRequest::METADATA, None).await;
        let (said, _) = said_of(&path, &cache, four(), &StatisticsRequest::DATA, None).await;
        assert_eq!(said, [uncut()], "{}", path.display());
    }
}

/// **An archive's entry this run indexed and reads again names the bytes where an
/// allowance provides them**: where an earlier run indexed another as long, by which
/// this one was carved too, and not where none was.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_read_again_names_bytes_where_the_archive_was_carved_by_an_index() {
    let dir = tempfile::tempdir().unwrap();
    let stored = WideStored::Directory(".zst");
    let path = wide_archive(dir.path(), stored, (WideRows::Copy, ENTRY), |stream| stream).await;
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
    assert_eq!(rows.collect::<Vec<_>>(), [3, 2, ENTRY]);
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

/// **A dump read again is short of no reader it has no pallet for**: one of three, of
/// which a run a reader short of four seats a reader each.
#[tokio::test(flavor = "multi_thread")]
async fn a_dump_read_again_is_short_only_of_readers_it_has_pallets_for() {
    let dir = tempfile::tempdir().unwrap();
    let path = dump(dir.path(), &[THREE_PALLETS], ".zst");
    let said =
        async |jobs| said_of(&path, &CacheMode::DISABLED, ample(jobs), &read_again(), None).await.0;
    assert_eq!(said(Jobs::Stated(4)).await, []);
    assert_eq!(said(Jobs::Ceiling(4)).await, [ceiling(3), ceiling(3)]);
}

/// How far apart the pallets of an indexed file here start, and an entry's.
const SPACING: NonZeroU64 = NonZeroU64::new(4 << 20).unwrap();

/// The file at `path`, a zstd one of one frame, opened by its index, its pallets
/// `spacing` apart, over what `cache` holds of it.
async fn by_index(path: &Path, spacing: NonZeroU64, cache: &CacheMode) -> Opened {
    let file = std::fs::read(path).unwrap();
    let index = CompressionIndex::Zstd(zstd_indexed_in_memory(&file, 1, spacing.get()));
    let source = CompressedFileSource::with_index(path, index).unwrap();
    cache.open_source(OwnedSource::built(Arc::new(source))).await.unwrap()
}

/// How many pieces `source` is cut into at any budget, and what readers of it hold.
async fn pieces(source: &dyn ByteRangeSource) -> (Option<usize>, WorkerMemory) {
    let (size, chunk) = (source.extent().await.unwrap().exact(), ReadOptions::default().chunk());
    let whole = source.partitions(0..size.unwrap(), chunk, u64::MAX);
    (whole.max_partitions(), whole.mapping_memory(chunk))
}

/// **An indexed file its budget is short for names the budget, and only of readers it
/// has pieces for**: one whose block the budget does not hold among them, a reader of
/// it decoding as it goes, and none where every piece has a reader. The bytes are those
/// of the count asked for, which seat it.
#[tokio::test(flavor = "multi_thread")]
async fn an_indexed_file_is_short_only_of_readers_it_has_pieces_for() {
    let dir = tempfile::tempdir().unwrap();
    let path = dump(dir.path(), &[300_000], ".zst");
    let spacing = NonZeroU64::new(12 << 20).unwrap();
    let opened = async || by_index(&path, spacing, &CacheMode::DISABLED).await;
    let (cut, bill) = pieces(opened().await.source.as_ref()).await;
    assert_eq!(cut, Some(3));
    let said = async |budget, request: &StatisticsRequest| {
        let arranged = |_: &dyn ByteRangeSource| arrangement_of(Parallelism::workers(24, budget));
        said_by(opened().await, arranged, request, None).await
    };
    let bound_by = "budget".to_owned();
    let budget = Said { asked: 24, bound_by, would_hold_bytes: Some(bill.at(24)), ..uncut() };
    for request in [&StatisticsRequest::DATA, &gathering("public.nosuch")] {
        for (seats, shared) in [(24, 1), (5, 1), (3, 1)] {
            assert_eq!(said(bill.at(seats), request).await, (vec![], shared), "{seats} seated");
        }
        let two = Said { jobs: 2, ..budget.clone() };
        assert_eq!(said(bill.at(3) - 1, request).await, (vec![two], 1));
        assert_eq!(said(bill.at(1) - 1, request).await, (vec![budget.clone()], 0));
    }
}

/// **A plain file is short of every reader asked for, whoever's rows it reads**, no
/// index stating its pieces: a table a run gathering others passes by is as short as
/// they are.
#[tokio::test(flavor = "multi_thread")]
async fn a_plain_file_is_short_whoever_s_rows_it_reads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plain.sql");
    let rows = "0\t1\n".repeat(1 << 20);
    let table = |t: u8| format!("COPY public.t{t} (a, b) FROM stdin;\n{rows}\\.\n\n\n");
    std::fs::write(&path, table(0) + &table(1)).unwrap();
    for request in [&StatisticsRequest::DATA, &gathering("public.t1")] {
        let (said, _) = mapped(&path, 4, 2 << 20, request).await;
        assert_eq!(said, Some(short(2, Some(4 << 20))));
    }
}

/// A request gathering `table` alone.
fn gathering(table: &str) -> StatisticsRequest {
    let overrides = vec![(StatisticsTarget::Table(table.to_owned()), StatisticsLevel::Data)];
    let selection = StatisticsSelection { overrides, ..StatisticsSelection::METADATA };
    StatisticsRequest { selection, ..StatisticsRequest::METADATA }
}

/// **A table whose rows a run gathering others passes by says nothing of the run**,
/// though its first pass keeps one reader: the table behind it that is short is said,
/// at a stated count and under a ceiling. A run coming to none it was asked to gather
/// says nothing either.
#[tokio::test(flavor = "multi_thread")]
async fn a_table_passed_by_leaves_the_line_to_one_that_is_gathered() {
    let dir = tempfile::tempdir().unwrap();
    for suffix in [".gz", ".zst", ".lz4"] {
        let path = dump(dir.path(), &[100_000, LONG], suffix);
        let most = bill(&path).await.at(4);
        let request = gathering("public.t1");
        let (said, shared) = mapped(&path, 4, most - 1, &request).await;
        assert_eq!((said, shared), (Some(short(3, Some(most))), 1), "{suffix}");
        let four = ample(Jobs::Ceiling(4));
        let (said, _) = said_of(&path, &CacheMode::DISABLED, four, &request, None).await;
        assert_eq!(said, [ceiling(3)], "{suffix}");
        for jobs in [Jobs::Stated(4), Jobs::Ceiling(4)] {
            let (cache, none) = (CacheMode::DISABLED, gathering("public.nosuch"));
            let (said, _) = said_of(&path, &cache, ample(jobs), &none, None).await;
            assert_eq!(said, [], "{suffix}");
        }
    }
}

/// How an archive here is stored: a file each, a member each of a tar compressed
/// whole, or in a custom archive's chunks, under a compression of the entry or of the
/// whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Directory,
    Tar,
    Custom,
    Framed,
}

/// The table of [`archive`]'s entry read ahead of [`WIDE_TABLE`]'s, past two of a few
/// rows.
const AHEAD: &str = "public.empty_table";

/// An archive of `kind` whose [`AHEAD`] and [`WIDE_TABLE`] hold as many rows as
/// stated, each entry under a zstd window of the log beside it where it is compressed
/// by itself, and every other a few.
async fn archive(dir: &Path, kind: Kind, held: [(u64, u32); 2]) -> PathBuf {
    let named = [AHEAD, WIDE_TABLE].into_iter().zip(held);
    let text = |rows| WideRows::Copy.text(rows).into_bytes();
    let entries = async |path: &Path| {
        let opened = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
        opened.contents.unwrap().index.archive.unwrap().entries.clone()
    };
    match kind {
        Kind::Directory => {
            let stored = WideStored::Directory(".zst");
            let path = wide_archive(dir, stored, (WideRows::Copy, 1), |stream| stream).await;
            for entry in entries(&path).await {
                let mut named = named.clone();
                let Some((_, (rows, log))) =
                    named.find(|(table, _)| entry.name.table.as_deref() == Some(table))
                else {
                    continue;
                };
                let file = path.join(entry.file.unwrap().found.unwrap());
                std::fs::write(file, zstd_windowed(&text(rows), log)).unwrap();
            }
            path
        }
        Kind::Tar => {
            let from = tar_fixture(16, "edge_cases", "tar");
            let mut members = tar_members(&std::fs::read(&from).unwrap());
            for entry in entries(&from).await {
                let member = format!("{}.dat", entry.name.dump_id);
                for (table, (rows, _)) in named.clone() {
                    if entry.name.table.as_deref() == Some(table) {
                        members.iter_mut().find(|(name, _)| *name == member).unwrap().1 =
                            text(rows);
                    }
                }
            }
            written(dir, "held.tar", &tar_of(&members, true), ".zst")
        }
        Kind::Custom | Kind::Framed => {
            let method = if kind == Kind::Custom { EntryMethod::Zstd } else { EntryMethod::None };
            let (from, _) = archive_fixture(16, "edge_cases", "custom-uncompressed");
            let path = dir.join("held.dump");
            std::fs::copy(&from, &path).unwrap();
            let place = |data| match data {
                EntryData::At(at) => Some(at),
                EntryData::None | EntryData::Unplaced | EntryData::Cut => None,
            };
            let mut bytes = std::fs::read(&path).unwrap();
            let places: Vec<u64> =
                entries(&path).await.iter().filter_map(|entry| place(entry.data)).collect();
            bytes = recompressed_archive(&bytes, &places, method, |_| 4096);
            for (table, (rows, log)) in named {
                std::fs::write(&path, &bytes).unwrap();
                let held = entries(&path).await;
                let places: Vec<u64> = held.iter().filter_map(|entry| place(entry.data)).collect();
                let entry = held.iter().find(|entry| entry.name.table.as_deref() == Some(table));
                let stream = match kind {
                    Kind::Custom => zstd_windowed(&text(rows), log),
                    _ => text(rows),
                };
                let at = place(entry.unwrap().data).unwrap();
                bytes = with_stream(&bytes, &places, at, &stream, 4096);
            }
            std::fs::write(&path, &bytes).unwrap();
            match kind {
                Kind::Custom => path,
                _ => written(dir, "held.dump", &bytes, ".zst"),
            }
        }
    }
}

/// [`archive`]'s file at `path` opened over what `cache` holds of it, its entries'
/// pallets [`SPACING`] apart, and its own where it is compressed whole.
async fn reopened(path: &Path, kind: Kind, cache: &CacheMode) -> Opened {
    let opened = match kind {
        Kind::Directory | Kind::Custom => cache.open(&Origin::local(path)).await.unwrap(),
        Kind::Tar | Kind::Framed => by_index(path, SPACING, cache).await,
    };
    opened.source.dump().space_entries(SPACING);
    opened
}

/// [`archive`]'s file at `path`, indexed: opened over a cache holding every place in it
/// and nothing of its rows, each time it is asked.
struct Indexed {
    path: PathBuf,
    kind: Kind,
    cache: CacheMode,
    held: Vec<u8>,
}

impl Indexed {
    async fn of(path: PathBuf, kind: Kind) -> Self {
        let cache = CacheMode::enabled(colocated_path(&path));
        let opened = reopened(&path, kind, &cache).await;
        said_by(opened, ample(Jobs::Stated(1)), &StatisticsRequest::METADATA, None).await;
        let held = std::fs::read(colocated_path(&path)).unwrap();
        Self { path, kind, cache, held }
    }

    async fn opened(&self) -> Opened {
        std::fs::write(colocated_path(&self.path), &self.held).unwrap();
        reopened(&self.path, self.kind, &self.cache).await
    }

    /// What a run gathering its rows says, as `arranged`.
    async fn said(&self, arranged: impl Fn(&dyn ByteRangeSource) -> Arrangement) -> Vec<Said> {
        said_by(self.opened().await, arranged, &StatisticsRequest::DATA, None).await.0
    }

    /// [`pieces`] of the entry of `table`.
    async fn pieces(&self, table: &str) -> (Option<usize>, WorkerMemory) {
        let Opened { source, cache, .. } = self.opened().await;
        let Held::Loaded(held) = cache else { panic!("the parse left a cache") };
        let mut blocks = held.index.blocks();
        let block = blocks.find(|block| block.header.qualified_name() == table).unwrap();
        let archive = held.index.archive.as_deref();
        pieces(block_source(&source, archive, &block.unread().start).unwrap().as_ref()).await
    }
}

/// Rows of an entry of two pieces at [`SPACING`], and of one of more than a run here
/// seats readers.
const TWO_PIECES: u64 = 270_000;
const MANY_PIECES: u64 = 1_200_000;

/// **An entry of one piece, or of no more than the readers seated, says nothing of its
/// run**: the one behind it that is short is said, a member of a file cut into more
/// and an entry of a stream of its own alike, at a stated count and under a ceiling;
/// and an archive holding none else says nothing at all, but for one compressed whole
/// into one piece, of which every entry is as short.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_of_few_pieces_leaves_the_line_to_one_of_more() {
    for kind in [Kind::Directory, Kind::Tar, Kind::Custom, Kind::Framed] {
        for (ahead, cut) in [(1, 1), (TWO_PIECES, 2)] {
            for long in [false, true] {
                let what = format!("{kind:?} of {cut}, {long}");
                let dir = tempfile::tempdir().unwrap();
                let held = [ahead, if long { MANY_PIECES } else { 1 }].map(|rows| (rows, 17));
                let indexed = Indexed::of(archive(dir.path(), kind, held).await, kind).await;
                let (few, bill) = indexed.pieces(AHEAD).await;
                let (behind, longer) = indexed.pieces(WIDE_TABLE).await;
                assert_eq!((few, behind > Some(4)), (Some(cut), long), "{what}: {behind:?}");
                let bill = if long { longer } else { bill };
                // An archive of short entries compressed whole is one piece itself.
                let whole = matches!(kind, Kind::Tar | Kind::Framed) && cut == 1 && !long;
                let line = |short: Said, source: Said| match (long, whole) {
                    (true, _) => vec![short],
                    (false, true) => vec![source],
                    (false, false) => vec![],
                };
                let budget = Parallelism::workers(4, bill.at(4) - 1);
                let said = indexed.said(|_| arrangement_of(budget)).await;
                assert_eq!(said, line(short(3, Some(bill.at(4))), uncut()), "{what}");
                let said = indexed.said(ample(Jobs::Ceiling(4))).await;
                assert_eq!(
                    said,
                    line(ceiling(4), Said { jobs: 0, ceiling: 1, ..uncut() }),
                    "{what}"
                );
            }
        }
    }
}

/// **Nor does one read again in the budget its first pass was given**, which seats fewer
/// readers of an index than were asked for under a ceiling too: two pieces ahead of an
/// entry of more, whose line is still said, and of none.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_of_two_pieces_read_again_leaves_the_line_too() {
    for (long, stated, under) in [
        (ENTRY, vec![short(3, None)], vec![ceiling(3), under_a_ceiling()]),
        (1, vec![], vec![ceiling(3)]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = archive(dir.path(), Kind::Directory, [(1_900_000, 21), (long, 21)]).await;
        for (jobs, lines) in [(Jobs::Stated(4), stated), (Jobs::Ceiling(4), under)] {
            let (cache, request) = (CacheMode::DISABLED, read_again());
            let (said, _) = said_of(&path, &cache, ample(jobs), &request, None).await;
            assert_eq!(said, lines, "{long} rows behind it, {jobs:?}");
        }
    }
}

/// **The bytes named seat the count typed over every entry**, the first short one's a
/// narrow window and a wide one behind it: a run holding them corrects nothing, where
/// the narrow one's own would leave the wide one short.
#[tokio::test(flavor = "multi_thread")]
async fn the_bytes_named_seat_every_entry_of_an_archive() {
    let dir = tempfile::tempdir().unwrap();
    let path = archive(dir.path(), Kind::Directory, [(MANY_PIECES, 17), (MANY_PIECES, 20)]).await;
    let indexed = Indexed::of(path, Kind::Directory).await;
    let (narrow, wide) = (indexed.pieces(AHEAD).await.1, indexed.pieces(WIDE_TABLE).await.1);
    let said = indexed.said(|source| short_of(source, narrow.at(4))).await;
    let told = said.first().and_then(|said| said.would_hold_bytes).unwrap();
    assert_eq!(said, [short(said[0].jobs, Some(told))]);
    let holding =
        async |bytes| indexed.said(|_| arrangement_of(Parallelism::workers(4, bytes))).await;
    assert_eq!(holding(told).await, []);
    assert_eq!(holding(narrow.at(4)).await, [short(1, Some(wide.at(4)))]);
}

/// **An uncompressed entry of a custom archive, read first, is its source's to leave to
/// one reader whoever's rows it reads**, as every other of them is.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_its_archive_walks_first_names_the_source_whoever_s_rows_it_reads() {
    let dir = tempfile::tempdir().unwrap();
    let path = archive(dir.path(), Kind::Framed, [(TWO_PIECES, 17), (TWO_PIECES, 17)]).await;
    for request in [StatisticsRequest::DATA, gathering("public.nosuch")] {
        let opened = reopened(&path, Kind::Framed, &CacheMode::DISABLED).await;
        let (said, _) = said_by(opened, ample(Jobs::Stated(4)), &request, None).await;
        assert_eq!(said, [uncut()]);
    }
}
