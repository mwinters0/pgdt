use pgdt_io::OwnedSource;
use std::collections::HashSet;
use std::sync::Arc;

use futures::future::BoxFuture;
use pgdt_core::{BlockHeader, Error, Position};
use pgdt_dump::{ReadOptions, ScanOptions};
use pgdt_io::internal::Told;
use pgdt_io::{BlockingRead, ByteRangeSource};
use pgdt_model::Block;

use super::activate;
use super::plan::{ReplayPlan, resolve_for_query};
use crate::options::QueryOptions;
use crate::predicate::{Expr, PredicateOp};
use crate::stream::tests::two_blocks;

/// **The plan resolves every block before any is read, and activation
/// takes that resolution rather than making its own.** A block's filter
/// or projection refusal refuses the plan.
#[tokio::test]
async fn the_filter_is_resolved_once_per_block_at_plan_time() {
    use crate::predicate::Predicate;
    use pgdt_io::LocalFileSource;

    let dir = tempfile::tempdir().unwrap();
    let source = OwnedSource::from(LocalFileSource::open(two_blocks(dir.path())).unwrap());
    let not_null =
        |column: &str| Expr::all([Predicate { column: column.into(), op: PredicateOp::IsNotNull }]);
    let query_options = QueryOptions {
        filter: not_null("a"),
        projection: Some(vec!["a".into()]),
        ..QueryOptions::default()
    };
    // The whole file, past the first block, which would otherwise settle the
    // table; a file with no `\connect`, so no block names a database.
    let index = pgdt_fixtures::build_index(&source, &ScanOptions::default()).await.unwrap();
    let matches: Vec<Block> = index.blocks().cloned().collect();
    let database: Option<String> = None;
    let [first, second] = &matches[..] else { panic!("two blocks: {matches:?}") };
    let plan_for = |query_options: &QueryOptions| {
        ReplayPlan::new(
            &source,
            None,
            ReadOptions::default(),
            query_options.clone(),
            pgdt_io::Parallelism::default(),
            database.clone(),
            &first.header.qualified_name(),
            &matches,
            index.metadata.clone(),
        )
    };

    // A filter no block can answer refuses the plan, naming the first.
    let refusing = QueryOptions { filter: not_null("c"), ..query_options.clone() };
    assert!(matches!(
        plan_for(&refusing).map(|_| ()),
        Err(Error::UnknownPredicateColumn { header_offset, .. })
            if header_offset == first.address.header()
    ));

    // So does a projection naming a column no block carries.
    let refusing = QueryOptions { projection: Some(vec!["c".into()]), ..query_options.clone() };
    assert!(matches!(
        plan_for(&refusing).map(|_| ()),
        Err(Error::UnknownProjectionColumn { header_offset, .. })
            if header_offset == first.address.header()
    ));

    let plan = plan_for(&query_options).unwrap();
    assert_eq!(
        plan.blocks.keys().cloned().collect::<Vec<_>>(),
        [first.address.id(), second.address.id()]
    );

    // The planned entry is what resolving the block where it is reached
    // would have produced.
    let live = |block: &Block| {
        resolve_for_query(
            &block.header,
            &block.address.header(),
            database.as_deref(),
            &query_options,
            index.metadata.as_deref(),
            &plan.table,
            block.record.unrepresentable(),
        )
    };
    let planned = &plan.blocks[&first.address.id()];
    assert_eq!(format!("{planned:?}"), format!("{:?}", live(first).unwrap()));

    // The second block's `a` is its second field, and it is `a` that
    // feeds the projection.
    assert_eq!(plan.blocks[&second.address.id()].field_targets, [None, Some(0)]);

    // Activating the planned block hands out the plan's own tree.
    let open = |header: &BlockHeader, block: &Block| {
        activate(
            block.address.id(),
            (header.clone(), block.address.header(), block.syntax),
            database.clone(),
            &plan,
            8192,
        )
    };
    let active = open(&first.header, first).unwrap();
    assert!(Arc::ptr_eq(&active.filter, &planned.filter));

    // An activation the entry does not describe resolves for itself.
    let other = open(&second.header, first).unwrap_or_else(|e| panic!("{e}"));
    assert!(!Arc::ptr_eq(&other.filter, &planned.filter));
}

/// A `COPY` block of `public.t`'s rows, then a run of `public.u`'s one-row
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

/// **A replay reads and scans every chunk on one thread, kept for its life,
/// under either runtime** (`docs/design/decisions.md`, "D281"): every
/// synchronous read of a `COPY` block and of an `INSERT` run read in many
/// chunks, and every job scanning them, on one thread that is not one the
/// stream is polled on, however many of the runtime's blocking threads idle,
/// its batches cut many times, and no job reading a chunk alone but the
/// segment's first: the job a chunk's events run out in reads the next,
/// draws for it and scans on, so a job ends only at a batch to emit and at
/// the segment's end. A source declining the synchronous read is
/// read on the runtime, and scanned on one thread all the same.
#[test]
fn a_replay_reads_and_scans_every_chunk_on_one_thread() {
    use futures::StreamExt;
    use pgdt_dump::ScanOptions;
    use pgdt_io::{Ledger, LocalFileSource, Parallelism};

    use crate::stream::resume::ResumeToken;
    use crate::stream::table::StreamShared;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("block_and_run.sql");
    std::fs::write(&path, block_and_run()).unwrap();
    let flavors = [
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap(),
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap(),
    ];
    for (flavor, runtime) in ["current_thread", "multi_thread"].into_iter().zip(flavors) {
        runtime.block_on(async {
            idle_blocking_threads(8).await;
            let index = pgdt_fixtures::build_index(
                &LocalFileSource::open(&path).unwrap(),
                &ScanOptions::default(),
            )
            .await
            .unwrap();
            let blocks: Vec<Block> = index.blocks().cloned().collect();
            assert_eq!(blocks.len(), 2, "{flavor}: the block and the run");
            for (block, blocking) in blocks.iter().flat_map(|b| [(b, true), (b, false)]) {
                let arm = format!(
                    "{flavor}, {}, {}",
                    block.header.qualified_name(),
                    match blocking {
                        true => "kept",
                        false => "declined",
                    }
                );
                let (recording, file) =
                    Recording::new(LocalFileSource::open(&path).unwrap(), blocking);
                let threads = Arc::clone(&recording.threads);
                let plan = ReplayPlan::new(
                    &file,
                    None,
                    ReadOptions::default().with_chunk_size(8),
                    QueryOptions::default(),
                    Parallelism::default(),
                    None,
                    &block.header.qualified_name(),
                    std::slice::from_ref(block),
                    index.metadata.clone(),
                )
                .unwrap();
                let plan = Arc::new(plan);
                let segments = plan.segments(block);
                let shared = StreamShared::new(ResumeToken::start(0));
                let stream = super::replay(
                    Arc::clone(&plan),
                    Ledger::unlimited(),
                    7,
                    segments,
                    shared,
                    None,
                    0,
                    None,
                );
                let mut stream = Box::pin(stream);
                let (mut rows, mut batches, mut polled_on) = (0, 0, HashSet::new());
                let draining = async {
                    while let Some(batch) = stream.next().await {
                        polled_on.insert(std::thread::current().id());
                        rows += batch.unwrap().num_rows();
                        batches += 1;
                    }
                };
                let ((), jobs) = pgdt_io::internal::counting_jobs(draining).await;
                assert_eq!(rows, 60, "{arm}");
                assert!(batches > 4, "{arm}: {batches} batches, too few to cut the scan");
                let scanned = plan.scanned_on.lock().unwrap();
                assert!(scanned.len() > batches, "{arm}: {} jobs", scanned.len());
                // The segment's first read, a job ending at each batch, and
                // the last ending at the segment's end, every chunk read,
                // drawn for and scanned in one.
                if blocking {
                    assert_eq!(jobs, 1 + batches + 1, "{arm}: {jobs} jobs");
                }
                let scanned_on: HashSet<_> = scanned.iter().copied().collect();
                let read_on: HashSet<_> = threads.lock().unwrap().iter().copied().collect();
                assert_eq!(scanned_on.len(), 1, "{arm}: scanned on {scanned_on:?}");
                assert!(scanned_on.is_disjoint(&polled_on), "{arm}: scanned where polled");
                match blocking {
                    true => assert_eq!(read_on, scanned_on, "{arm}: read on {read_on:?}"),
                    false => assert!(read_on.is_empty(), "{arm}: no synchronous read"),
                }
            }
        });
    }
}

/// **A replay's job ends on a draw that waits, its line still waiting under
/// its key** (`docs/design/decisions.md`, "D281"): over a block whose row
/// grows well past its chunks, behind an earlier line, the segment's first
/// read, one job scanning to the first draw for the row,
/// which waits, the chunk that draw dropped read again once it is admitted,
/// one job scanning on to each of the block's two batches, the long row
/// ending the first (`docs/design/decisions.md`, "D159"), and one to the
/// segment's end.
#[tokio::test(flavor = "current_thread")]
async fn a_replay_s_job_ends_on_a_draw_that_waits() {
    use futures::StreamExt;
    use pgdt_io::{LocalFileSource, Parallelism};

    use crate::stream::resume::ResumeToken;
    use crate::stream::table::StreamShared;

    let mut text = String::from("SET standard_conforming_strings = on;\n\n");
    text.push_str("COPY public.t (a) FROM stdin;\n1\n2\n");
    let line = text.len() as u64;
    text.push_str(&format!("{}\n3\n\\.\n\n", "y".repeat(1000)));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.sql");
    std::fs::write(&path, &text).unwrap();
    let index =
        pgdt_fixtures::build_index(&LocalFileSource::open(&path).unwrap(), &ScanOptions::default())
            .await
            .unwrap();
    let block = index.blocks().next().expect("the block").clone();
    let (recording, file) = Recording::new(LocalFileSource::open(&path).unwrap(), true);
    let threads = Arc::clone(&recording.threads);
    let plan = ReplayPlan::new(
        &file,
        None,
        ReadOptions::default().with_chunk_size(8),
        QueryOptions::default(),
        Parallelism::default(),
        None,
        &block.header.qualified_name(),
        std::slice::from_ref(&block),
        index.metadata.clone(),
    )
    .unwrap();
    let plan = Arc::new(plan);
    // Room for every line but the long row, at the query's factor.
    let (ledger, earlier) = pgdt_io::internal::waiting_ledger(256);
    let segments = plan.segments(&block);
    let shared = StreamShared::new(ResumeToken::start(0));
    let stream =
        super::replay(Arc::clone(&plan), ledger.clone(), 7, segments, shared, None, 0, None);
    let draining = async {
        let mut stream = Box::pin(stream);
        let mut rows = Vec::new();
        while let Some(batch) = stream.next().await {
            rows.push(batch.unwrap().num_rows());
        }
        rows
    };
    let (rows, jobs) = pgdt_io::internal::waits_behind(
        draining,
        &ledger,
        earlier,
        Position::in_file(line),
        "a replay",
    )
    .await;
    assert_eq!(rows, [3, 1], "the long row, drawn for past its chunk, ends its batch");
    let reads = threads.lock().unwrap().len();
    assert!(reads > 8, "{reads} reads");
    assert_eq!(jobs, 6, "{jobs} jobs over {reads} reads");
}

/// **A replay reads each block through the block's own source**
/// (`docs/design/decisions.md`, "D299"): where a plan's two blocks lie in two
/// sources that are neither the file's, one sub-stream going on from the first
/// block to the second reads each in its own, telling it what its reads will
/// be once with the ledger's floor, every read on the thread it keeps, and
/// the file's source is not read. **Planning tells none of them anything**: a
/// source may be reading for another run meanwhile ("D7").
#[tokio::test]
async fn a_replay_reads_each_block_through_its_own_source() {
    use futures::StreamExt;
    use pgdt_io::{Ledger, LocalFileSource, Parallelism};
    use std::sync::atomic::Ordering::Relaxed;

    use crate::stream::resume::ResumeToken;
    use crate::stream::table::StreamShared;

    const CHUNK: usize = 8;
    let dir = tempfile::tempdir().unwrap();
    let path = two_blocks(dir.path());
    let recorded = || Recording::new(LocalFileSource::open(&path).unwrap(), true);
    let index =
        pgdt_fixtures::build_index(&LocalFileSource::open(&path).unwrap(), &ScanOptions::default())
            .await
            .unwrap();
    let blocks: Vec<Block> = index.blocks().cloned().collect();
    let ((shared, file), [(one, on_one), (two, on_two)]) = (recorded(), [recorded(), recorded()]);
    let own = [one, two];
    let mut plan = ReplayPlan::new(
        &file,
        None,
        ReadOptions::default().with_chunk_size(CHUNK),
        QueryOptions::default(),
        Parallelism::default(),
        None,
        &blocks[0].header.qualified_name(),
        &blocks,
        index.metadata.clone(),
    )
    .unwrap();
    for (block, source) in blocks.iter().zip([on_one, on_two]) {
        plan.sources.blocks.insert(block.address.id(), source);
    }
    let (groups, ..) = super::partition::plan_partitions(
        &plan.sources,
        &blocks,
        &plan.kept,
        plan.run.parallelism(),
        None,
        CHUNK,
    );
    assert!(!groups.is_empty());
    let span =
        super::partition::span_term(&file, index.archive.as_deref(), &blocks, Some(64), CHUNK);
    assert_eq!(span.unwrap(), pgdt_io::BatchSpan::new(CHUNK as u64, 64).narrowing_one(true));
    for source in [&shared, &own[0], &own[1]] {
        assert!(source.chunks.lock().unwrap().is_empty(), "a plan announces no chunk");
        assert!(source.runs.lock().unwrap().is_empty(), "nor registers a run");
        assert_eq!(source.floors.load(Relaxed), 0, "nor a floor");
    }

    let run = plan.run;
    let plan = Arc::new(plan);
    let segments = blocks.iter().flat_map(|block| plan.segments(block)).collect();
    let position = StreamShared::new(ResumeToken::start(0));
    let ledger = Ledger::unlimited();
    let stream = super::replay(Arc::clone(&plan), ledger, 8192, segments, position, None, 0, None);
    let batches: Vec<_> = Box::pin(stream).map(Result::unwrap).collect().await;
    assert_eq!(batches.iter().map(|batch| batch.num_rows()).sum::<usize>(), 3);
    assert!(shared.threads.lock().unwrap().is_empty(), "the file's is not read");
    let mut read_on = HashSet::new();
    for source in &own {
        let threads = source.threads.lock().unwrap();
        assert!(threads.len() > 1, "{} reads", threads.len());
        read_on.extend(threads.iter().copied());
        assert_eq!(*source.chunks.lock().unwrap(), [CHUNK], "told once, as it is read");
        assert_eq!(*source.runs.lock().unwrap(), [(run, true), (run, false)]);
        assert_eq!(source.floors.load(Relaxed), 1);
    }
    assert_eq!(read_on.len(), 1, "every read on one thread");
}

/// Leave `threads` of the runtime's blocking threads idle, each having run a
/// job, so a job the pool is handed goes to whichever its condvar wakes.
async fn idle_blocking_threads(threads: usize) {
    let barrier = Arc::new(std::sync::Barrier::new(threads));
    let jobs: Vec<_> = (0..threads)
        .map(|_| {
            let barrier = Arc::clone(&barrier);
            tokio::task::spawn_blocking(move || {
                barrier.wait();
            })
        })
        .collect();
    for job in jobs {
        job.await.unwrap();
    }
}

/// Answers exactly what it wraps, recording the thread each synchronous read
/// ran on and what it and its owner are told, or declining that read, as a
/// fetched source does.
struct Recording {
    inner: Arc<dyn ByteRangeSource>,
    threads: Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>,
    /// The read sizes announced to its owner, each a read loop's.
    chunks: Arc<std::sync::Mutex<Vec<usize>>>,
    /// Each registration of a run with its owner, and each one's end.
    runs: Arc<std::sync::Mutex<Vec<(pgdt_io::ReadingRun, bool)>>>,
    /// The floors it was told of, each a replay's.
    floors: Arc<std::sync::atomic::AtomicUsize>,
    blocking: bool,
}

impl Recording {
    /// `file` recorded, and the recording paired with `file`'s owner.
    fn new(file: pgdt_io::LocalFileSource, blocking: bool) -> (Arc<Self>, OwnedSource) {
        let chunks: Arc<std::sync::Mutex<Vec<usize>>> = Arc::default();
        let runs: Arc<std::sync::Mutex<Vec<_>>> = Arc::default();
        let (heard_chunks, heard_runs) = (Arc::clone(&chunks), Arc::clone(&runs));
        let file = OwnedSource::from(file);
        file.holdings().tap(move |told| match told {
            Told::ReadSize(len) => heard_chunks.lock().unwrap().push(len),
            Told::Run(run, reading) => heard_runs.lock().unwrap().push((run, reading)),
            Told::Parked(_) | Told::Unseated(_) | Told::Policy(_) | Told::Scanning => {}
        });
        file.wrapped(|inner| {
            let (threads, floors) = (Arc::default(), Arc::default());
            Self { inner, threads, chunks, runs, floors, blocking }
        })
    }
}

/// A [`Recording`]'s synchronous read: its source's, its thread recorded.
struct RecordedRead {
    inner: Arc<dyn BlockingRead>,
    threads: Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>,
}

impl BlockingRead for RecordedRead {
    fn read_range(&self, offset: u64, len: usize) -> pgdt_core::Result<bytes::Bytes> {
        self.threads.lock().unwrap().push(std::thread::current().id());
        self.inner.read_range(offset, len)
    }
    fn read_at_most(&self, offset: u64, len: usize) -> pgdt_core::Result<bytes::Bytes> {
        self.threads.lock().unwrap().push(std::thread::current().id());
        self.inner.read_at_most(offset, len)
    }
    fn holding(self: Arc<Self>, hold: &Arc<pgdt_io::ParcelHold>) -> Arc<dyn BlockingRead> {
        let inner = Arc::clone(&self.inner).holding(hold);
        Arc::new(Self { inner, threads: Arc::clone(&self.threads) })
    }
}

impl ByteRangeSource for Recording {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> BoxFuture<'_, pgdt_core::Result<bytes::Bytes>> {
        self.inner.read_range(offset, len)
    }
    fn extent(&self) -> BoxFuture<'_, pgdt_core::Result<pgdt_io::Extent>> {
        self.inner.extent()
    }
    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        let inner = self.inner.blocking_read().filter(|_| self.blocking)?;
        Some(Arc::new(RecordedRead { inner, threads: Arc::clone(&self.threads) }))
    }
    fn partitions(
        &self,
        range: std::ops::Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> pgdt_io::Partitioning {
        self.inner.partitions(range, chunk, budget)
    }
    fn hint_floor(&self, _floor: Option<pgdt_io::RunFloor>) {
        self.floors.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}
