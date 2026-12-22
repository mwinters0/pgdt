use super::*;
use pgdt_core::Position;

use pgdt_dump::cache::{CacheMode, colocated_path};
use pgdt_dump::{ReadOptions, ScanOptions};
use pgdt_fixtures::{all_fixtures, per_fixture, refused_field, statistics_fixture};
use pgdt_io::{
    Allowance, Arrangement, ArrangementRequest, ByteRangeSource, DEFAULT_MEMORY_BUDGET, Extent,
    Jobs, Ledger, LocalFileSource, Parallelism, ReadingRun,
};
use pgdt_model::internal::{ColumnStatisticsExt, ColumnStatisticsParts};
use pgdt_model::{ColumnStatistics, GroupSizing};
use tokio_util::sync::CancellationToken;

use crate::interior::width::Width;
use crate::map_file;
use crate::statistics::request::{
    BLOCK_MAX_ROW_GROUPS, ROW_GROUP_DEFAULT_MIN_ROWS, RowGroupSize, StatisticsSelection,
    StatisticsSizing,
};
use crate::statistics::stored::bounded_columns;

/// Where `block`'s data begins.
fn data_of(block: &Block) -> Position {
    block.address.header().at(block.address.data_offset)
}

/// The rows a run's finished read recorded.
fn rows_read(read: Result<Option<run::Read>>) -> u64 {
    match read.unwrap().expect("not stopped") {
        run::Read::Run(_, record) => record.row_count,
        run::Read::NoStatement => panic!("the run holds statements"),
    }
}

/// Every table and column at the data level, gathered at `group_size`.
fn stated(group_size: u64) -> StatisticsRequest {
    let sizing = StatisticsSizing::Stated(RowGroupSize::new(group_size).unwrap());
    StatisticsRequest { selection: StatisticsSelection::DATA, sizing }
}

/// `source` mapped whole under `request`, with no cache.
async fn mapped(source: Arc<dyn ByteRangeSource>, request: &StatisticsRequest) -> DumpIndex {
    // An owner of its own: what is read, not what its pools hold, is checked.
    let opened = CacheMode::DISABLED.open_source(source, &pgdt_io::Holdings::new()).await.unwrap();
    let cancel = CancellationToken::new();
    let serial =
        Arrangement::resolve(&Allowance::NoneFound, ArrangementRequest::recommended(1, None))
            .unwrap();
    let invalid = PostgresInvalidValues::Default;
    map_file(opened, ReadOptions::default(), &serial, invalid, request, &cancel)
        .await
        .unwrap()
        .index
}

/// One read of `block` gathering what `plan` names, under `options` and no
/// allowance: what a back-fill's read of it gathers.
async fn gathered_at(
    source: &Arc<dyn ByteRangeSource>,
    options: ScanOptions,
    metadata: Option<&Arc<DumpMetadata>>,
    database: Option<&str>,
    block: &Block,
    plan: &StatisticsBackfill,
) -> BlockStatistics {
    let (cancel, account, ledger) = (CancellationToken::new(), Arc::default(), Ledger::unlimited());
    let extent = source.extent().await.unwrap();
    let mut reader = Rereads {
        read: ReadContext {
            holdings: &pgdt_io::Holdings::new(),
            archive: None,
            source,
            options: options.read,
            run: ReadingRun::new(options.parallelism),
            ledger: &ledger,
            cancel: &cancel,
            extent,
            width: &Width::fixed(),
        },
        cache_path: None,
        gathering: Gathering {
            request: &StatisticsRequest::DATA,
            account: &account,
            invalid: PostgresInvalidValues::Default,
        },
        loaded: HashSet::new(),
        arrangement_reported: false,
    };
    let reread = reader.reread(metadata, database, block, Some(plan)).await.unwrap();
    let record = reread.expect("nothing fires the token");
    Arc::unwrap_or_clone(record.statistics.expect("an unbounded allowance declines nothing"))
}

/// Each fixture's blocks and those its check counted, summed.
fn summed(each: Vec<(usize, usize)>) -> (usize, usize) {
    each.into_iter().fold((0, 0), |(blocks, counted), (b, c)| (blocks + b, counted + c))
}

/// A scan reading 64 bytes at a time, serially.
fn serial() -> ScanOptions {
    ScanOptions { read: ReadOptions::default().with_chunk_size(64), ..ScanOptions::default() }
}

/// **A block past its cap gathers, split by the leader, what the serial pass
/// gathers, and that is what gathering exactly at the size it reaches
/// gathers** — every block of every fixture but the table holding a field
/// PostgreSQL refuses, re-read at a group size of a few bytes under a cap of
/// two groups, so most blocks merge, at chunks the
/// leader cuts inside a group. What reaches the cap
/// under a request is [`StatisticsRequest::backfill`]'s answer, asserted
/// first.
#[test]
fn every_fixture_block_past_its_cap_gathers_what_its_final_size_gathers() {
    const BASE: u64 = 8;
    const CAP: usize = 2;
    let (unstated, stated) = (&StatisticsRequest::DATA, &stated(BASE));
    let each = per_fixture(all_fixtures(), |fixture| async move {
        let (mut blocks, mut merged) = (0, 0);
        let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(&fixture).unwrap());
        let index = mapped(source.clone(), &StatisticsRequest::METADATA).await;
        let held = index.metadata.as_ref();
        let metadata = held.map(Arc::as_ref);
        let refused = refused_field(&fixture).map(|r| r.table);
        // A block holding a field PostgreSQL refuses is refused by every
        // re-read (`pgdt-query`'s `tests/decode.rs`,
        // `every_refused_field_fails_a_data_level_parse_reading_it`).
        for (database, block) in index
            .blocks_with_database()
            .filter(|(_, b)| refused != Some(b.header.qualified_name().as_str()))
        {
            let backfill = unstated
                .backfill(block, metadata, database, None)
                .expect("the block holds no statistics");
            assert_eq!(backfill.group_cap, Some(BLOCK_MAX_ROW_GROUPS));
            assert_eq!(stated.backfill(block, metadata, database, None).unwrap().group_cap, None);
            let capped = StatisticsBackfill {
                group_size: BASE,
                group_cap: Some(CAP),
                min_rows: None,
                ..backfill
            };
            let gather = |options: ScanOptions, plan: StatisticsBackfill| {
                let source = &source;
                async move { gathered_at(source, options, held, database, block, &plan).await }
            };
            let reference = gather(serial(), capped.clone()).await;
            let label = format!("{}: {}", fixture.display(), block.header.table);
            assert!(reference.groups.len() <= CAP, "{label}");
            let exact = StatisticsBackfill {
                group_size: reference.group_size,
                group_cap: None,
                ..capped.clone()
            };
            assert_eq!(gather(serial(), exact).await, reference, "{label}");
            for jobs in [3, 8] {
                let parallelism = Parallelism::workers(jobs, DEFAULT_MEMORY_BUDGET);
                let parallel = ScanOptions { parallelism, ..serial() };
                let split = gather(parallel, capped.clone()).await;
                assert_eq!(split, reference, "{label}: {jobs} jobs");
            }
            blocks += 1;
            merged += usize::from(reference.group_size > BASE);
        }
        (blocks, merged)
    });
    let (blocks, merged) = summed(each);
    assert!(merged * 2 > blocks, "only {merged} of {blocks} blocks merged");
}

/// The merges the density minimum must choose over a block gathered exactly
/// at its base size, written as `scripts/row_density.py` chooses: the first
/// size, from the base to a single group, whose upper middle group holds
/// `min_rows`, else the single group.
fn chosen_merges(rows: &[u64], min_rows: u64) -> u32 {
    let mut level = rows.to_vec();
    let mut merges = 0;
    loop {
        let mut sorted = level.clone();
        sorted.sort_unstable();
        if level.len() <= 1 || sorted[sorted.len() / 2] >= min_rows {
            return merges;
        }
        level = level.chunks(2).map(|pair| pair.iter().sum()).collect();
        merges += 1;
    }
}

/// **A block sized by its density minimum gathers, split by the leader, what
/// the serial pass gathers, at the size the rows its base size gathered
/// choose, and that is what gathering exactly at that size gathers** — every
/// block of every fixture but the table holding a field PostgreSQL refuses,
/// re-read at a group size of a few bytes under a
/// minimum of a few rows, so most blocks coarsen. What sizes a block under a
/// request is [`StatisticsRequest::backfill`]'s answer, asserted first.
#[test]
fn every_fixture_block_sized_by_its_minimum_gathers_what_its_final_size_gathers() {
    const BASE: u64 = 8;
    const MIN_ROWS: u64 = 3;
    let (unstated, stated) = (&StatisticsRequest::DATA, &stated(BASE));
    let each = per_fixture(all_fixtures(), |fixture| async move {
        let (mut blocks, mut coarsened) = (0, 0);
        let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(&fixture).unwrap());
        let index = mapped(source.clone(), &StatisticsRequest::METADATA).await;
        let held = index.metadata.as_ref();
        let metadata = held.map(Arc::as_ref);
        let refused = refused_field(&fixture).map(|r| r.table);
        // A block holding a field PostgreSQL refuses is refused by every
        // re-read (`pgdt-query`'s `tests/decode.rs`,
        // `every_refused_field_fails_a_data_level_parse_reading_it`).
        for (database, block) in index
            .blocks_with_database()
            .filter(|(_, b)| refused != Some(b.header.qualified_name().as_str()))
        {
            let backfill = unstated
                .backfill(block, metadata, database, None)
                .expect("the block holds no statistics");
            let default_sizing =
                GroupSizing::Density { min_rows: ROW_GROUP_DEFAULT_MIN_ROWS, max_rows: None };
            assert_eq!(backfill.min_rows, Some(ROW_GROUP_DEFAULT_MIN_ROWS));
            assert_eq!(backfill.sizing, default_sizing);
            let exact_request = stated.backfill(block, metadata, database, None).unwrap();
            assert_eq!((exact_request.min_rows, exact_request.sizing), (None, GroupSizing::Stated));
            let sized = StatisticsBackfill {
                group_size: BASE,
                group_cap: None,
                min_rows: Some(MIN_ROWS),
                ..backfill
            };
            let gather = |options: ScanOptions, plan: StatisticsBackfill| {
                let source = &source;
                async move { gathered_at(source, options, held, database, block, &plan).await }
            };
            let label = format!("{}: {}", fixture.display(), block.header.table);
            let reference = gather(serial(), sized.clone()).await;
            assert_eq!(reference.sizing, default_sizing, "{label}: the record is the plan's");
            let exact =
                |group_size| StatisticsBackfill { group_size, min_rows: None, ..sized.clone() };
            let base = gather(serial(), exact(BASE)).await;
            let rows: Vec<u64> = base.groups.iter().map(|g| g.rows).collect();
            let merges = chosen_merges(&rows, MIN_ROWS);
            assert_eq!(reference.group_size, BASE << merges, "{label}: {rows:?}");
            assert_eq!(gather(serial(), exact(reference.group_size)).await, reference, "{label}");
            for jobs in [3, 8] {
                let parallelism = Parallelism::workers(jobs, DEFAULT_MEMORY_BUDGET);
                let parallel = ScanOptions { parallelism, ..serial() };
                let split = gather(parallel, sized.clone()).await;
                assert_eq!(split, reference, "{label}: {jobs} jobs");
            }
            blocks += 1;
            coarsened += usize::from(merges > 0);
        }
        (blocks, coarsened)
    });
    let (blocks, coarsened) = summed(each);
    assert!(coarsened * 2 > blocks, "only {coarsened} of {blocks} blocks coarsened");
}

/// **A held column lacks bounds only where gathering keeps them**
/// (`docs/design/decisions.md`, "D79"): every column of `ordered` is bounded,
/// as its text where no DDL declares it; with one column's bounds stripped,
/// the block lacks them and is re-read at the size and under the record it
/// holds, and where no column is bounded it lacks nothing.
#[tokio::test]
async fn a_held_column_lacks_bounds_only_where_gathering_keeps_them() {
    let dump = statistics_fixture(16, "default");
    let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(&dump).unwrap());
    let index = mapped(source, &StatisticsRequest::DATA).await;
    let metadata = index.metadata.as_deref();
    let ordered = index.blocks().find(|b| b.header.matches("public.ordered")).unwrap();
    let bounded = bounded_columns(ordered, metadata, None);
    assert!(bounded.iter().all(|&b| b), "every column of `ordered` is bounded: {bounded:?}");
    assert_eq!(bounded_columns(ordered, None, None), bounded, "no DDL, bounded as its text");
    let request = StatisticsRequest::DATA;
    assert_eq!(
        request.backfill(ordered, metadata, None, None),
        None,
        "as gathered, it lacks nothing"
    );

    let mut unbounded = ordered.clone();
    let mut held = BlockStatistics::clone(unbounded.record.statistics.as_deref().unwrap());
    let column = held.columns[11].as_mut().unwrap();
    *column = ColumnStatistics::from_parts(ColumnStatisticsParts {
        bounds: None,
        ..column.clone().into_parts()
    });
    Arc::make_mut(&mut unbounded.record).statistics = Some(Arc::new(held.clone()));
    let backfill = request
        .backfill(&unbounded, metadata, None, None)
        .expect("a bounded column held without bounds lacks them");
    assert_eq!((backfill.group_size, backfill.sizing), (held.group_size, held.sizing));
    assert_eq!(
        request.backfill_bounded(&unbounded, None, || vec![false; bounded.len()]),
        None,
        "a column bounded nowhere lacks nothing"
    );
}

/// A [`ByteRangeSource`] answering a read at or past `trip` as a source whose
/// wait is a request answers a cancellation: it fires `cancel` and **drops the
/// read**, failing it with [`Error::ScanCancelled`] instead of handing back
/// bytes (`docs/design/decisions.md`, "D26").
struct DropsPast {
    inner: Arc<dyn ByteRangeSource>,
    trip: u64,
    cancel: CancellationToken,
}

impl ByteRangeSource for DropsPast {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bytes::Bytes>> + Send + '_>>
    {
        if offset >= self.trip {
            self.cancel.cancel();
            let dropped = Err(Error::ScanCancelled { scanned_through: offset });
            return Box::pin(std::future::ready(dropped));
        }
        self.inner.read_range(offset, len)
    }

    fn extent(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Extent>> + Send + '_>> {
        self.inner.extent()
    }

    fn modified(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Option<std::time::SystemTime>>> + Send + '_>,
    > {
        self.inner.modified()
    }

    /// The three the leader reads, forwarded so the re-read is cut as it would
    /// be through the file itself: the default `partitions` declines to advise,
    /// and a source that declines is never split.
    fn hint_read_size(&self, len: usize) {
        self.inner.hint_read_size(len);
    }

    fn partitions(
        &self,
        range: std::ops::Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> pgdt_io::Partitioning {
        self.inner.partitions(range, chunk, budget)
    }

    fn hint_run(&self, run: ReadingRun, reading: bool) {
        self.inner.hint_run(run, reading);
    }
}

/// **A read the leader dispatched, dropped by a cancellation, interrupts the
/// back-fill as the mapping pass's does** (`docs/design/decisions.md`, "D26"):
/// a block long enough to split is mapped at the metadata level, then asked
/// for its statistics at four jobs over a source dropping every read of its
/// rows, the first of them a worker's. The run is interrupted, not an
/// [`Error::ScanCancelled`]; its cache stays the whole map it was, and the
/// next run back-fills the block.
#[tokio::test]
async fn a_dropped_read_the_leader_dispatched_interrupts_the_backfill() {
    let mut file = b"COPY public.t (a) FROM stdin;\n".to_vec();
    let data_offset = file.len() as u64;
    for i in 0..2000 {
        file.extend_from_slice(format!("{i}\n").as_bytes());
    }
    file.extend_from_slice(b"\\.\n\nSELECT 1;\n");
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql");
    std::fs::write(&dump, &file).unwrap();
    let local_file = LocalFileSource::open(&dump).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let mode = CacheMode::enabled(colocated_path(&dump));
    let invalid = PostgresInvalidValues::Default;
    let serial =
        Arrangement::resolve(&Allowance::NoneFound, ArrangementRequest::recommended(1, None))
            .unwrap();
    let parallel = Arrangement::resolve(
        &Allowance::NoneFound,
        ArrangementRequest { jobs: Jobs::Stated(4), ..ArrangementRequest::recommended(4, None) },
    )
    .unwrap();
    let (read, never) = (ReadOptions::default(), CancellationToken::new());
    let opened = mode.open_source(Arc::clone(&source), &holdings).await.unwrap();
    let bare = map_file(opened, read, &serial, invalid, &StatisticsRequest::METADATA, &never)
        .await
        .unwrap();
    assert!(bare.interrupted.is_none() && bare.index.is_complete(file.len() as u64));

    let cancel = CancellationToken::new();
    let dropping =
        DropsPast { inner: Arc::clone(&source), trip: data_offset, cancel: cancel.clone() };
    let opened = mode.open_source(Arc::new(dropping), &holdings).await.unwrap();
    let chunked = ReadOptions::default().with_chunk_size(64);
    let run = map_file(opened, chunked, &parallel, invalid, &StatisticsRequest::DATA, &cancel)
        .await
        .expect("a dropped read is an interrupted run, not an error");
    assert_eq!(run.interrupted, Some(crate::StoppedIn::Backfill), "a cancelled back-fill says so");
    assert_eq!((run.lacking_statistics, run.backfilled), (1, 0));
    assert!(run.index.is_complete(file.len() as u64), "the map is whole; the re-read is not");

    let opened = mode.open_source(Arc::clone(&source), &holdings).await.unwrap();
    let resumed =
        map_file(opened, read, &serial, invalid, &StatisticsRequest::DATA, &never).await.unwrap();
    assert!(resumed.interrupted.is_none());
    assert_eq!((resumed.resumed_from, resumed.backfilled), (file.len() as u64, 1));
    assert!(resumed.index.blocks().all(|block| block.record.statistics.is_some()));
}

/// A `COPY` block of one column's rows, then a run of `public.u`'s one-row
/// statements, each long enough to be read in many 8-byte chunks.
fn block_and_run() -> String {
    let mut file =
        String::from("SET standard_conforming_strings = on;\n\nCOPY public.t (a) FROM stdin;\n");
    for i in 0..60 {
        file.push_str(&format!("{i}\n"));
    }
    file.push_str("\\.\n\n");
    for i in 0..60 {
        file.push_str(&format!("INSERT INTO public.u (a, b) VALUES ({i}, 'q{i}');\n"));
    }
    file.push_str("\n\n--\n-- end\n--\n\n");
    file
}

/// **A back-fill's re-read reads and scans every chunk on one thread, kept
/// for its life**, however many of the runtime's blocking threads idle, as
/// the serial loop does (`docs/design/decisions.md`, "D281"): a `COPY`
/// block's serial read, the one its back-fill takes where the split
/// declines, and an `INSERT` run's, each read in many chunks, every
/// synchronous read and every field its census tests on one thread that is
/// not the runtime's, a stretch of chunks whose draws wait on nothing one
/// job, each read and drawn for where the last was scanned. A source
/// declining the synchronous read is read on the runtime, and scanned on one
/// thread all the same.
#[tokio::test(flavor = "current_thread")]
async fn a_back_fill_reads_and_scans_every_chunk_on_one_thread() {
    use crate::interior::tests::{
        Recording, ScannedOn, idle_blocking_threads, one_job_a_stretch, scheduled,
    };
    use crate::open::Opener;
    use pgdt_model::internal::{FieldCount, Kept};

    idle_blocking_threads(8).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("block_and_run.sql");
    let text = block_and_run();
    std::fs::write(&path, &text).unwrap();
    let file: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(&path).unwrap());
    let index = mapped(file, &StatisticsRequest::METADATA).await;
    let copy = index.blocks().find(|b| !b.syntax.is_insert()).expect("the block");
    let run = index.blocks().find(|b| b.syntax.is_insert()).expect("the run");
    let declared =
        crate::open::open_run(&run.header.qualified_name(), index.metadata.as_deref(), None);
    let runtime = std::thread::current().id();
    for blocking in [true, false] {
        let arm = if blocking { "kept" } else { "declined" };
        let recording = Recording::new(LocalFileSource::open(&path).unwrap(), None);
        let recording = Arc::new(if blocking { recording } else { recording.declining() });
        let file: Arc<dyn ByteRangeSource> = recording.clone();
        // One job, so a block's re-read is its serial one.
        let scan = scheduled(&recording.inner, 1);
        let (ledger, cancel, width) =
            (Ledger::unlimited(), CancellationToken::new(), Width::fixed());
        let extent = Extent::Exact(text.len() as u64);
        let ctx = ReadContext {
            holdings: &pgdt_io::Holdings::new(),
            source: &file,
            archive: None,
            options: scan.read,
            run: ReadingRun::new(scan.parallelism),
            ledger: &ledger,
            cancel: &cancel,
            extent,
            width: &width,
        };
        let scanned = || {
            let scanned = ScannedOn {
                tested: vec![(0, Kept::Whole)],
                threads: std::sync::Mutex::new(Vec::new()),
            };
            Arc::new(scanned)
        };
        // Each reader's synchronous reads and the threads its census tested
        // fields on.
        let threads_of = |scanned: &ScannedOn, reader: &str| {
            let read_on: HashSet<_> = recording.threads.lock().unwrap().drain(..).collect();
            let scanned_on: HashSet<_> = scanned.threads.lock().unwrap().iter().copied().collect();
            let label = format!("{arm}: {reader}");
            assert_eq!(scanned_on.len(), 1, "{label}: scanned on {scanned_on:?}");
            assert!(!scanned_on.contains(&runtime), "{label}: scanned on the runtime's thread");
            match blocking {
                true => assert_eq!(read_on, scanned_on, "{label}: read on {read_on:?}"),
                false => assert!(read_on.is_empty(), "{label}: no synchronous read"),
            }
        };

        let on_copy = scanned();
        let counter: Arc<dyn FieldCount> = Arc::clone(&on_copy) as Arc<dyn FieldCount>;
        let recorder = Recorder::new(data_of(copy), copy.address.line)
            .with_census(copy.header.columns.len(), counter);
        let listed = copy.unread();
        let rows = record_rows(&ctx, &listed, recorder, true);
        let (rows, jobs) = pgdt_io::internal::counting_jobs(rows).await;
        let (end, _) = rows.unwrap().expect("not stopped");
        assert_eq!(end.row_count, copy.record.row_count, "{arm}");
        let chunks = recording.reads.lock().unwrap().drain(..).count();
        assert!(chunks > 4, "{arm}: {chunks} reads of the block, too few to rotate");
        one_job_a_stretch(blocking, jobs, chunks, &format!("{arm}: the block"));
        threads_of(&on_copy, "the block");

        let on_run = scanned();
        let counter: Arc<dyn FieldCount> = Arc::clone(&on_run) as Arc<dyn FieldCount>;
        let opening = Opener::new(move |header: &pgdt_core::BlockHeader, (offset, line)| {
            let counter = Arc::clone(&counter);
            OpenBlock {
                recorder: Recorder::new(offset, line).with_census(header.columns.len(), counter),
                streams: false,
                offers_interior: false,
            }
        })
        .within(None, None);
        let told = run::Told { opening, declared: declared.clone(), group_size: None };
        let reading = run::RunReading::new(&ctx, &run.unread(), told).held_to(run.clone());
        let moved = || panic!("{arm}: the run reads as recorded");
        let reread = run::read_run(&ctx, reading, moved);
        let (reread, jobs) = pgdt_io::internal::counting_jobs(reread).await;
        assert_eq!(rows_read(reread), run.record.row_count, "{arm}");
        let chunks = recording.reads.lock().unwrap().drain(..).count();
        assert!(chunks > 4, "{arm}: {chunks} reads of the run, too few to rotate");
        one_job_a_stretch(blocking, jobs, chunks, &format!("{arm}: the run"));
        threads_of(&on_run, "the run");
    }
}

/// **A back-fill's job ends on a draw that waits, its line still waiting
/// under its key** (`docs/design/decisions.md`, "D281"), a `COPY` block's
/// serial re-read and an `INSERT` run's alike: over a row or a statement
/// growing well past its chunks, the first read's job, one scanning to the
/// first draw for it that waits, the chunk that draw dropped read again
/// once it is admitted, and one scanning on to the block's or the run's end.
#[tokio::test(flavor = "current_thread")]
async fn a_back_fill_s_job_ends_on_a_draw_that_waits() {
    use crate::interior::tests::{Recording, scheduled};
    use crate::open::Opener;
    use pgdt_io::internal::{waiting_ledger, waits_behind};

    // A row and a statement each long past every other line, the rows a
    // run's line writes beside it.
    let long = "y".repeat(400);
    let mut text = String::from("SET standard_conforming_strings = on;\n\n");
    text.push_str("COPY public.t (a) FROM stdin;\n1\n2\n");
    let row = text.len() as u64;
    text.push_str(&format!("{long}\n3\n\\.\n\n"));
    text.push_str("INSERT INTO public.u (a, b) VALUES (1, 'q1');\n");
    let statement = text.len() as u64;
    text.push_str(&format!("INSERT INTO public.u (a, b) VALUES (2, '{long}');\n"));
    text.push_str("INSERT INTO public.u (a, b) VALUES (3, 'q3');\n\n\n--\n-- end\n--\n\n");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.sql");
    std::fs::write(&path, &text).unwrap();
    let file: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(&path).unwrap());
    let index = mapped(file, &StatisticsRequest::METADATA).await;
    let copy = index.blocks().find(|b| !b.syntax.is_insert()).expect("the block");
    let run = index.blocks().find(|b| b.syntax.is_insert()).expect("the run");
    let declared =
        crate::open::open_run(&run.header.qualified_name(), index.metadata.as_deref(), None);
    let recording = Arc::new(Recording::new(LocalFileSource::open(&path).unwrap(), None));
    let file: Arc<dyn ByteRangeSource> = recording.clone();
    let scan = scheduled(&recording.inner, 1);
    let (cancel, width) = (CancellationToken::new(), Width::fixed());
    let extent = Extent::Exact(text.len() as u64);

    let (ledger, earlier) = waiting_ledger(64);
    let ctx = ReadContext {
        holdings: &pgdt_io::Holdings::new(),
        source: &file,
        archive: None,
        options: scan.read,
        run: ReadingRun::new(scan.parallelism),
        ledger: &ledger,
        cancel: &cancel,
        extent,
        width: &width,
    };
    let recorder = Recorder::new(data_of(copy), copy.address.line);
    let listed = copy.unread();
    let rows = record_rows(&ctx, &listed, recorder, false);
    let (rows, jobs) =
        waits_behind(rows, &ledger, earlier, Position::in_file(row), "the block").await;
    let (end, _) = rows.unwrap().expect("not stopped");
    assert_eq!(end.row_count, copy.record.row_count);
    let chunks = recording.reads.lock().unwrap().drain(..).count();
    assert!(chunks > 8, "the block: {chunks} reads");
    assert_eq!(jobs, 4, "the block: {jobs} jobs over {chunks} reads");

    let (ledger, earlier) = waiting_ledger(512);
    let ctx = ReadContext {
        holdings: &pgdt_io::Holdings::new(),
        source: &file,
        archive: None,
        options: scan.read,
        run: ReadingRun::new(scan.parallelism),
        ledger: &ledger,
        cancel: &cancel,
        extent,
        width: &width,
    };
    let opening = Opener::new(|_: &pgdt_core::BlockHeader, (offset, line)| OpenBlock {
        recorder: Recorder::new(offset, line),
        streams: false,
        offers_interior: false,
    })
    .within(None, None);
    let told = run::Told { opening, declared, group_size: None };
    let reading = run::RunReading::new(&ctx, &run.unread(), told).held_to(run.clone());
    let reread = run::read_run(&ctx, reading, || panic!("the run reads as recorded"));
    let (reread, jobs) =
        waits_behind(reread, &ledger, earlier, Position::in_file(statement), "the run").await;
    assert_eq!(rows_read(reread), run.record.row_count);
    let chunks = recording.reads.lock().unwrap().len();
    assert!(chunks > 8, "the run: {chunks} reads");
    assert_eq!(jobs, 4, "the run: {jobs} jobs over {chunks} reads");
}
