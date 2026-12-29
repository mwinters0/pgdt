//! Partitioned replay: one map, N sub-streams
//! (`docs/design/decisions.md`, "D51").
//!
//! **The whole file is one differential test in several shapes.** A
//! partitioned replay has no output of its own to assert against — its
//! contract is that it returns exactly what a cold serial query returns, in
//! exactly that order, however the file was cut. So the tests
//! here that read rows take the serial rows as the oracle, each varying one
//! thing: the worker count, the source's own partitioning advice (a plain
//! file says anywhere, a seekable `.xz` says block boundaries, a single-block
//! `.xz` declines), the filter, the projection, and the block count.
//!
//! What that buys over asserting fixed row lists is that the cut points move
//! with the worker count and land wherever they land — mid-row, mid-header,
//! two inside one row — and every one of those has to come back with the same
//! rows. The `edge_cases` dump is small enough that a high worker count cuts
//! it into pieces of a few bytes, which is where the tiling rules earn their
//! keep.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use futures::StreamExt;
use pgdt_dump::{ReadOptions, ScanOptions};
use pgdt_io::{BuiltOver, OwnedSource};
use pgdt_io::{
    ByteRangeSource, CompressedFileSource, DEFAULT_MEMORY_BUDGET, LocalFileSource, Parallelism,
};
use pgdt_model::Finding;
use pgdt_query::{
    Expr, PlanLever, PlanNoteKind, Predicate, PredicateOp, QueryOptions, TablePartitions,
};

mod common;
use common::{
    Cold, arranged_as, dump_over, edge_cases, mapped, partitions_fixture, rows_of, types_fixture,
};

type Rows = Vec<Vec<Option<String>>>;

/// `path` opened as a local source a cold query reads, kept concrete so a
/// test can ask it what it charges.
fn local(path: impl AsRef<Path>) -> Arc<LocalFileSource> {
    Arc::new(LocalFileSource::open(path).unwrap())
}

/// Every row a cold serial query under `cold` yields, in file order — the
/// oracle.
async fn serial_rows_in(
    cold: &Cold,
    source: OwnedSource,
    table: &str,
    options: QueryOptions,
) -> Rows {
    let mut rows = Rows::new();
    let Some(mut stream) = cold.stream(source, table, options).await.unwrap() else {
        return rows;
    };
    while let Some(batch) = stream.next().await {
        rows.extend(rows_of(&batch.unwrap()));
    }
    rows
}

/// [`serial_rows_in`] under the default cold query.
async fn serial_rows(source: OwnedSource, table: &str, options: QueryOptions) -> Rows {
    serial_rows_in(&Cold::default(), source, table, options).await
}

/// `table`'s cold plan under `scan` and `options`, its replay cut as
/// `replay` allows, which must find it.
async fn plan_of(
    source: OwnedSource,
    table: &str,
    scan: ScanOptions,
    options: QueryOptions,
    replay: Parallelism,
) -> TablePartitions {
    let cold = Cold { scan, replay, ..Cold::default() };
    cold.plan(source, table, options).await.unwrap().expect("the dump holds the table")
}

/// Every row of every partition of `plan`, drained one after another in
/// partition order, at `max_rows` a batch.
async fn drained(plan: &TablePartitions, max_rows: usize) -> Rows {
    let mut rows = Rows::new();
    for partition in 0..plan.len() {
        let mut stream = plan.stream(partition, max_rows);
        while let Some(batch) = stream.next().await {
            rows.extend(rows_of(&batch.unwrap()));
        }
    }
    rows
}

/// What one concurrent reader costs `source` resident at the chunk size the
/// query reads by — the first term of the sub-stream divisor
/// (`docs/design/decisions.md`, "D4").
///
/// **Asked of the source rather than restated as a chunk count.** What a
/// plain file bills a reader is the library's to choose, so a test that
/// spelled it out would be asserting the constant rather than the arithmetic
/// that divides by it. The answer scales with the read chunk, which is the
/// caller's own `ReadOptions::chunk_size_bytes`, for the reason the span's
/// floor is (`docs/design/decisions.md`, "D84").
fn partition_unit(source: &LocalFileSource, scan: &ScanOptions) -> u64 {
    source.partitions(0..1, scan.read.chunk(), scan.parallelism.budget_bytes()).partition_bytes()
}

/// Every row `jobs` sub-streams yield, drained one after another in the order
/// the split handed them back — which is file order, so this is directly
/// comparable to [`serial_rows`].
///
/// Draining them sequentially is deliberate: it is the arrangement the design
/// says must be indistinguishable from the serial path
/// (`docs/design/decisions.md`, "D51"), and running them concurrently would test
/// the executor rather than the split.
async fn partitioned_rows_in(
    cold: &Cold,
    source: OwnedSource,
    table: &str,
    options: QueryOptions,
    jobs: usize,
) -> (Rows, usize) {
    let cold = Cold { replay: Parallelism::workers(jobs, 1 << 30), ..cold.clone() };
    let plan = cold.plan(source, table, options).await.unwrap().expect("the dump holds the table");
    (drained(&plan, cold.max_rows).await, plan.len())
}

/// [`partitioned_rows_in`] under the default cold query.
async fn partitioned_rows(
    source: OwnedSource,
    table: &str,
    options: QueryOptions,
    jobs: usize,
) -> (Rows, usize) {
    partitioned_rows_in(&Cold::default(), source, table, options, jobs).await
}

/// The central property, on a plain source, which advises `Anywhere` — so the
/// cuts are arbitrary byte offsets and land mid-row on almost every worker
/// count. No row is dropped, none is emitted twice, and the order is the
/// file's.
#[tokio::test]
async fn a_plain_source_splits_into_the_same_rows_in_the_same_order() {
    let source = local(edge_cases());
    let expected = serial_rows(
        pgdt_io::OwnedSource::built(source.clone()),
        "public.widgets",
        QueryOptions::default(),
    )
    .await;
    assert!(!expected.is_empty(), "the oracle must have rows for this to mean anything");

    for jobs in [1usize, 2, 3, 4, 7, 8, 64] {
        let (rows, count) = partitioned_rows(
            pgdt_io::OwnedSource::built(source.clone()),
            "public.widgets",
            QueryOptions::default(),
            jobs,
        )
        .await;
        assert_eq!(rows, expected, "jobs {jobs}");
        assert!(count <= jobs, "jobs {jobs} gave {count} sub-streams");
        if jobs > 1 {
            assert!(count > 1, "jobs {jobs} must actually split a 371-byte data region");
        }
    }
}

/// The sub-streams are polled **interleaved** rather than one after another,
/// which is the arrangement a caller running them concurrently produces — and
/// the rows are still each partition's own, so nothing about a sub-stream's
/// state travels through the shared source.
///
/// It is `join_all` on one task rather than spawned threads: what this
/// exercises is concurrent *reads* against one source, which is where the
/// compressed source's own concurrency lives.
#[tokio::test]
async fn sub_streams_polled_interleaved_keep_their_own_rows() {
    let source = local(types_fixture(16, "default"));
    let serial = serial_rows(
        pgdt_io::OwnedSource::built(source.clone()),
        "public.t_int",
        QueryOptions::default(),
    )
    .await;

    let options = QueryOptions { max_bytes: None, ..Default::default() };
    let replay = Parallelism::workers(4, 1 << 30);
    let plan = plan_of(
        pgdt_io::OwnedSource::built(source),
        "public.t_int",
        ScanOptions::default(),
        options,
        replay,
    )
    .await;
    let streams = (0..plan.len()).map(|partition| plan.stream(partition, 1));

    let drained = futures::future::join_all(streams.map(|mut stream| async move {
        let mut rows = Rows::new();
        while let Some(batch) = stream.next().await {
            rows.extend(rows_of(&batch.unwrap()));
        }
        rows
    }))
    .await;
    assert_eq!(drained.concat(), serial);
}

/// `Parallelism::Serial` is one sub-stream and one only — the serial replay,
/// reached as a property of the value rather than by a branch
/// (`docs/design/decisions.md`, "I/O, memory and parallelism").
#[tokio::test]
async fn serial_parallelism_is_exactly_one_sub_stream() {
    let source = local(edge_cases());
    let serial = Parallelism::default();
    let plan = plan_of(
        pgdt_io::OwnedSource::built(source.clone()),
        "public.widgets",
        ScanOptions::default(),
        Default::default(),
        serial,
    )
    .await;
    assert_eq!(plan.len(), 1);

    // `--jobs 1` is the same value, so it is the same one sub-stream.
    let (_, count) = partitioned_rows(
        pgdt_io::OwnedSource::built(source),
        "public.widgets",
        QueryOptions::default(),
        1,
    )
    .await;
    assert_eq!(count, 1);
}

/// A stated `--jobs` the memory budget cannot afford in full says so,
/// naming the numbers that would raise it — **and it says it only after the
/// batch span has been spent** (`docs/design/decisions.md`, "D84"). The
/// library's defaults reach this case: `QueryOptions::max_source_span`'s
/// 64 MiB alone meets `DEFAULT_MEMORY_BUDGET`'s 64 MiB, so forty-eight
/// workers asked for are unaffordable at the stated span, the span narrows to
/// the announced read chunk, and what that buys — thirty-two of the
/// forty-eight — is what the shortfall is reported against.
///
/// Two notes, in that order, and the arithmetic of both is pinned: the span
/// at its floor beside a 1 MiB footprint is 2 MiB a sub-stream, which
/// `DEFAULT_MEMORY_BUDGET` affords thirty-two of.
#[tokio::test]
async fn a_budget_bound_worker_count_announces_why() {
    let source = local(edge_cases());
    let scan = ScanOptions::default();
    let floor = scan.read.chunk_size_bytes as u64;
    let options = QueryOptions::default();
    let replay = Parallelism::workers(48, DEFAULT_MEMORY_BUDGET);
    let plan = plan_of(
        pgdt_io::OwnedSource::built(source.clone()),
        "public.widgets",
        scan,
        options.clone(),
        replay,
    )
    .await;
    let footprint = partition_unit(&source, &scan);
    let planned = (DEFAULT_MEMORY_BUDGET / (footprint + floor)) as usize;
    assert_eq!(planned, 32, "the floored span leaves room for thirty-two of the forty-eight");
    assert_eq!(plan.len(), planned, "the budget affords exactly this many sub-streams");
    let diagnostics = plan.plan_notes().to_vec();
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    let PlanNoteKind::BatchSpanNarrowed { stated_bytes, planned_bytes, workers, memory_bytes } =
        &diagnostics[0].kind
    else {
        panic!("{diagnostics:?}")
    };
    assert_eq!(*stated_bytes, options.max_source_span.unwrap() as u64);
    assert_eq!(*planned_bytes, floor, "nothing narrows past the floor");
    assert_eq!(*workers, planned);
    assert_eq!(*memory_bytes, DEFAULT_MEMORY_BUDGET);
    let PlanNoteKind::ParallelismBudgetLimited {
        requested,
        planned: planned_workers,
        footprint: charged_footprint,
        max_source_span,
        memory_bytes,
    } = &diagnostics[1].kind
    else {
        panic!("{diagnostics:?}")
    };
    assert_eq!(*requested, 48);
    assert_eq!(*planned_workers, planned);
    assert_eq!(*charged_footprint, footprint);
    assert_eq!(
        *max_source_span,
        Some(floor),
        "the shortfall is named against the span actually charged, not the one stated"
    );
    assert_eq!(*memory_bytes, DEFAULT_MEMORY_BUDGET);
    // Every sub-stream carries the same facts: the property being tested is
    // that the caller need not pick which sub-stream to ask.
    for partition in 0..plan.len() {
        assert_eq!(plan.stream(partition, 8192).plan_notes(), diagnostics);
    }
}

/// **The below-reserve arrangement is pinned here, and it is what a 256 MiB
/// cgroup resolves to.** `limit − MEMORY_RESERVE` is zero at or under the
/// reserve, and a serial count means `ParallelismBudgetLimited` cannot fire —
/// `requested` is one and one is what runs — so without
/// [`PlanNoteKind::AllocationBelowFloor`] a user in a tight allocation is told
/// only that its batches are smaller (`docs/design/decisions.md`, "D3").
///
/// **The rows are the assertion beside it.** Three floors turn a budget of
/// zero into one reader on the streaming path, and a later change to any of
/// them must not silently make this something else: the note names the same
/// unit the source charges, and the answer is still the serial oracle's.
#[tokio::test]
async fn a_budget_below_one_readers_worth_says_the_allocation_bound_it() {
    let source = local(edge_cases());
    let unit = partition_unit(&source, &ScanOptions::default());
    let options = QueryOptions::default();
    let replay = Parallelism::workers(1, 0);
    let plan = plan_of(
        pgdt_io::OwnedSource::built(source.clone()),
        "public.widgets",
        ScanOptions::default(),
        options,
        replay,
    )
    .await;
    assert_eq!(plan.len(), 1, "a budget of zero is one reader, not none");
    let notes = plan.plan_notes();
    assert_eq!(notes.len(), 2, "the count note cannot fire at a serial request: {notes:?}");
    let PlanNoteKind::BatchSpanNarrowed { planned_bytes, .. } = &notes[1].kind else {
        panic!("{notes:?}")
    };
    let chunk = ScanOptions::default().read.chunk_size_bytes as u64;
    assert_eq!(*planned_bytes, chunk, "its batches on the floor as well");
    let PlanNoteKind::AllocationBelowFloor { unit_bytes, memory_bytes } = &notes[0].kind else {
        panic!("{notes:?}")
    };
    assert_eq!(*memory_bytes, 0);
    assert_eq!(*unit_bytes, unit, "the note charges what the source charges");
    assert!(
        notes[0].message().contains("one-slot floor"),
        "the message names the arrangement: {}",
        notes[0].message()
    );
    // Where the budget came from is the caller's to say
    // (`docs/design/decisions.md`, "D64"), so the sentence names its levers
    // and not the budget's origin; at zero the chunk is not among them.
    assert_eq!(notes[0].levers, vec![PlanLever::LargerAllowance]);
    assert!(
        notes[0].message().ends_with("which a larger allowance raises"),
        "the message claims no provenance: {}",
        notes[0].message()
    );

    let rows = drained(&plan, 8192).await;
    assert_eq!(
        rows,
        serial_rows(pgdt_io::OwnedSource::built(source), "public.widgets", QueryOptions::default())
            .await
    );
}

/// A budget that affords a whole reader is silent about the floor: the note is
/// for the starved allocation, not for every plan that could have had more.
#[tokio::test]
async fn a_budget_that_affords_one_reader_says_nothing_about_a_floor() {
    let source = local(edge_cases());
    let unit = partition_unit(&source, &ScanOptions::default());
    let replay = Parallelism::workers(1, unit);
    let plan = plan_of(
        pgdt_io::OwnedSource::built(source),
        "public.widgets",
        ScanOptions::default(),
        Default::default(),
        replay,
    )
    .await;
    // Its batches are narrowed, what the budget holds being its chunk alone.
    let [note] = plan.plan_notes() else { panic!("{:?}", plan.plan_notes()) };
    assert!(matches!(note.kind, PlanNoteKind::BatchSpanNarrowed { .. }), "{note:?}");
}

/// A budget that affords every requested worker says nothing: the diagnostic
/// is for the case the budget actually declined a worker, not a running
/// commentary on every plan.
#[tokio::test]
async fn a_budget_that_affords_every_worker_is_silent() {
    let source = local(types_fixture(16, "default"));
    let replay = Parallelism::workers(4, 1 << 30);
    let plan = plan_of(
        pgdt_io::OwnedSource::built(source),
        "public.t_int",
        ScanOptions::default(),
        Default::default(),
        replay,
    )
    .await;
    assert!((0..plan.len()).all(|partition| plan.stream(partition, 8192).plan_notes().is_empty()));
}

/// A worker count above one really does hand out more than one sub-stream on
/// a file that can be split — otherwise every equality above would be
/// comparing the serial path to itself.
#[tokio::test]
async fn a_split_actually_happens() {
    let source = local(types_fixture(16, "default"));
    let expected = serial_rows(
        pgdt_io::OwnedSource::built(source.clone()),
        "public.t_int",
        QueryOptions::default(),
    )
    .await;
    let (rows, count) = partitioned_rows(
        pgdt_io::OwnedSource::built(source),
        "public.t_int",
        QueryOptions::default(),
        4,
    )
    .await;
    assert!(count > 1, "four workers over a splittable block must yield more than one sub-stream");
    assert_eq!(rows, expected);
}

/// A table whose data is several `COPY` blocks (I2) partitions across the
/// blocks as well as inside them, and still comes back in file order.
#[tokio::test]
async fn a_multi_block_table_splits_across_and_inside_its_blocks() {
    for version in pgdt_fixtures::SAMPLED_VERSIONS {
        let source = local(partitions_fixture(version, "default"));
        let cold = Cold { extent: pgdt_query::ScanExtent::Full, ..Cold::default() };
        let options = QueryOptions::default();
        let expected = serial_rows_in(
            &cold,
            pgdt_io::OwnedSource::built(source.clone()),
            "public.feel",
            options.clone(),
        )
        .await;
        assert!(!expected.is_empty(), "v{version}: the oracle must have rows");
        for jobs in [2usize, 3, 8] {
            let (rows, count) = partitioned_rows_in(
                &cold,
                pgdt_io::OwnedSource::built(source.clone()),
                "public.feel",
                options.clone(),
                jobs,
            )
            .await;
            assert_eq!(rows, expected, "v{version}, jobs {jobs}");
            assert!(count > 1, "v{version}, jobs {jobs}: two blocks must reach two sub-streams");
        }
    }
}

/// The filter and the projection are resolved per block, and a sub-stream
/// that starts *inside* a block resolves them off the map's own copy of the
/// header rather than off a header line it never sees. Both have to give the
/// serial answer.
#[tokio::test]
async fn a_filtered_and_projected_query_splits_to_the_same_rows() {
    let source = local(types_fixture(16, "default"));
    let options = QueryOptions {
        projection: Some(vec!["v_integer".to_string()]),
        filter: Expr::Term(Predicate {
            column: "v_integer".to_string(),
            op: PredicateOp::IsNotNull,
        }),
        ..Default::default()
    };
    let expected =
        serial_rows(pgdt_io::OwnedSource::built(source.clone()), "public.t_int", options.clone())
            .await;
    for jobs in [2usize, 5, 16] {
        let (rows, _) = partitioned_rows(
            pgdt_io::OwnedSource::built(source.clone()),
            "public.t_int",
            options.clone(),
            jobs,
        )
        .await;
        assert_eq!(rows, expected, "jobs {jobs}");
    }
}

/// A batch size small enough to flush several times inside one sub-stream
/// still tiles: a piece's last row is flushed at the piece's limit rather
/// than at a `CopyEnd` it never reaches.
#[tokio::test]
async fn a_small_batch_size_flushes_at_a_piece_boundary_without_losing_a_row() {
    let source = local(types_fixture(16, "default"));
    let options = QueryOptions { max_bytes: None, ..Default::default() };
    let cold = Cold { max_rows: 1, ..Cold::default() };
    let expected = serial_rows_in(
        &cold,
        pgdt_io::OwnedSource::built(source.clone()),
        "public.t_int",
        options.clone(),
    )
    .await;
    for jobs in [2usize, 3, 9] {
        let (rows, _) = partitioned_rows_in(
            &cold,
            pgdt_io::OwnedSource::built(source.clone()),
            "public.t_int",
            options.clone(),
            jobs,
        )
        .await;
        assert_eq!(rows, expected, "jobs {jobs}");
    }
}

/// **The key a caller merges the sub-streams back on.** A `RecordBatch`
/// carries no position, so `TableStream::batch_position` is what the
/// merge into file order (`TablePartitions::in_file_order`) sorts
/// one-batch-per-partition on (`docs/design/decisions.md`, "D51").
///
/// The sub-streams are drained **round-robin**, which is the arrival order a
/// caller polling them concurrently sees — and it is asserted here to be
/// something other than file order, so that the sort below is doing work
/// rather than re-confirming an order the draining already had. That is why
/// the fixture is the six-row `edge_cases` widgets against two sub-streams
/// rather than a table with one row per partition, where round-robin *is*
/// file order and the assertion would hold for the wrong reason.
#[tokio::test]
async fn batches_sorted_on_their_source_offset_are_the_serial_order() {
    let source = local(edge_cases());
    let options = QueryOptions { max_bytes: None, ..Default::default() };
    let cold = Cold { max_rows: 1, ..Cold::default() };
    let expected = serial_rows_in(
        &cold,
        pgdt_io::OwnedSource::built(source.clone()),
        "public.widgets",
        options.clone(),
    )
    .await;
    assert!(expected.len() > 3, "the oracle needs several rows per partition");

    let replay = Parallelism::workers(2, 1 << 30);
    let plan = plan_of(
        pgdt_io::OwnedSource::built(source),
        "public.widgets",
        ScanOptions::default(),
        options,
        replay,
    )
    .await;
    let mut streams: Vec<_> = (0..plan.len()).map(|partition| plan.stream(partition, 1)).collect();
    assert!(streams.len() > 1, "one sub-stream would make this the serial path");

    // One batch per live sub-stream per pass, which is the merge's own fill
    // round: nothing is ever held beyond a batch apiece.
    let mut arrived: Vec<(u64, Rows)> = Vec::new();
    let mut live = vec![true; streams.len()];
    while live.iter().any(|l| *l) {
        for (index, stream) in streams.iter_mut().enumerate() {
            if !live[index] {
                continue;
            }
            match stream.next().await {
                Some(batch) => {
                    arrived.push((stream.batch_position().offset(), rows_of(&batch.unwrap())));
                }
                None => live[index] = false,
            }
        }
    }

    let unsorted: Rows = arrived.iter().flat_map(|(_, rows)| rows.clone()).collect();
    assert_ne!(unsorted, expected, "round-robin arrival was already file order");

    arrived.sort_by_key(|(offset, _)| *offset);
    let offsets: Vec<u64> = arrived.iter().map(|(offset, _)| *offset).collect();
    assert!(
        offsets.windows(2).all(|pair| pair[0] < pair[1]),
        "two batches claim one start, so the key does not order them: {offsets:?}"
    );
    let merged: Rows = arrived.into_iter().flat_map(|(_, rows)| rows).collect();
    assert_eq!(merged, expected);
}

/// The offset a batch reports is **where its first row starts**, not where
/// its sub-stream stopped: the byte before it is the LF that ended the
/// previous line. Checked against the file's own bytes, since nothing else
/// in the library would notice the two being swapped — they order identically
/// within one stream.
#[tokio::test]
async fn a_reported_offset_is_the_start_of_a_row() {
    let path = types_fixture(16, "default");
    let bytes = std::fs::read(&path).unwrap();
    let options = QueryOptions { max_bytes: None, ..Default::default() };
    let cold = Cold { max_rows: 1, ..Cold::default() };
    let stream =
        cold.stream(pgdt_io::OwnedSource::built(local(&path)), "public.t_int", options).await;
    let mut stream = stream.unwrap().unwrap();

    let mut seen = 0usize;
    let mut previous: Option<u64> = None;
    while let Some(batch) = stream.next().await {
        batch.unwrap();
        let offset = stream.batch_position().offset();
        assert!(offset > 0 && (offset as usize) < bytes.len(), "offset {offset} is off the file");
        assert_eq!(bytes[offset as usize - 1], b'\n', "offset {offset} does not follow an LF");
        if let Some(previous) = previous {
            assert!(previous < offset, "{previous} then {offset}");
        }
        previous = Some(offset);
        seen += 1;
    }
    assert!(seen > 1, "one batch would say nothing about the ordering");
}

/// A table the dump does not carry settles no table, and so has no plan to
/// partition: the cold pass says "no such table" as `None`, where a table
/// with no rows is a plan whose partitions yield nothing.
#[tokio::test]
async fn a_table_that_is_not_in_the_dump_settles_no_plan() {
    let cold = Cold { replay: Parallelism::workers(8, 1 << 30), ..Cold::default() };
    let plan = cold
        .plan(
            pgdt_io::OwnedSource::built(local(edge_cases())),
            "public.not_a_table",
            Default::default(),
        )
        .await;
    assert!(plan.unwrap().is_none());
}

/// A sub-stream's resume token is refused by
/// [`TablePartitions::resume`] rather than silently resuming as a whole
/// stream would — which would hand back every row from that offset on, not
/// the ones that partition had left (`docs/design/decisions.md`, "D51").
#[tokio::test]
async fn a_sub_streams_resume_token_is_refused_by_the_whole_stream() {
    let source = local(types_fixture(16, "default"));
    let options = QueryOptions { max_bytes: None, ..Default::default() };
    let replay = Parallelism::workers(4, 1 << 30);
    let plan = plan_of(
        pgdt_io::OwnedSource::built(source),
        "public.t_int",
        ScanOptions::default(),
        options,
        replay,
    )
    .await;
    let mut first = plan.stream(0, 1);
    first.next().await.expect("the first sub-stream has rows").unwrap();
    let token = first.resume_token();

    assert!(
        matches!(plan.resume(token, 1), Err(pgdt_core::Error::ResumeQueryMismatch)),
        "a partition's token must not resume as a whole stream"
    );
}

/// `path` compressed with `args` into a file of its own, the way `tests/cache.rs` does —
/// `xz` is `mise`-pinned nowhere, so a missing binary fails loudly rather
/// than the test skipping (`docs/design/roadmap.md`, "A test may assume the
/// tools `mise` pins").
fn xz_compress(path: &Path, args: &[&str]) -> tempfile::NamedTempFile {
    let out = Command::new("xz")
        .args(args)
        .arg("-c")
        .arg(path)
        .output()
        .expect("`xz` is not runnable, so this test cannot build its fixture; install it.");
    assert!(out.status.success(), "xz failed: {}", String::from_utf8_lossy(&out.stderr));
    let mut compressed = tempfile::NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut compressed, &out.stdout).unwrap();
    compressed
}

/// **The same code for a plain source and a compressed one.** A seekable
/// `.xz` advises cuts at its own block boundaries, so the pieces are
/// block-aligned rather than evenly sized — and the rows are still the plain
/// file's, in the plain file's order.
///
/// **64, not `tests/cache.rs`'s 512**: what has to fall inside the range is a
/// block boundary *within the queried block's data*, and `public.widgets`
/// occupies bytes 1,607–1,978 of this 2,352-byte fixture — which the 512-byte
/// blocks straddle without ever landing in. At 64 the fixture has 37 blocks
/// and several boundaries inside that range. The seekability and the split are
/// both asserted rather than assumed, since either failing would make this
/// test the serial path compared to itself.
#[tokio::test]
async fn a_seekable_xz_splits_at_its_own_block_boundaries() {
    let expected = serial_rows(
        pgdt_io::OwnedSource::built(local(edge_cases())),
        "public.widgets",
        QueryOptions::default(),
    )
    .await;

    let compressed = xz_compress(&edge_cases(), &["--block-size=64"]);
    let xz = Arc::new(CompressedFileSource::open(compressed.path()).unwrap());
    assert!(
        xz.dump().compression_index().unwrap().is_seekable(),
        "a single-block fixture would advise one partition and pass for the wrong reason"
    );

    let mut split_at_least_once = false;
    for jobs in [2usize, 3, 8] {
        let (rows, count) = partitioned_rows(
            pgdt_io::OwnedSource::built(xz.clone()),
            "public.widgets",
            QueryOptions::default(),
            jobs,
        )
        .await;
        assert_eq!(rows, expected, "jobs {jobs}");
        split_at_least_once |= count > 1;
    }
    assert!(
        split_at_least_once,
        "the block boundaries inside this block's data must have produced a real split, or the \
         equality above is the serial path compared to itself"
    );
}

/// **The span term is charged per source, not universally.** A parcel-path
/// `.xz` retains by the *partition*: a batch holding views into a decoded
/// block pins that block, which `partition_bytes` has already charged for, so
/// adding `max_source_span` on top would count the same bytes twice
/// (`docs/design/decisions.md`, "D46").
///
/// One budget, one span and one job count, put to both source shapes:
///
/// - the compressed source is charged what one reader holds and nothing more,
///   so a budget of exactly four such readers affords the four workers asked
///   for, has no span to spend and **says nothing at all**;
/// - the plain source is charged that budget against its own partition **plus**
///   the shipped 64 MiB span, which swamps it, so the plan spends the span
///   down to what four readers leave and says so
///   ([`PlanNoteKind::BatchSpanNarrowed`]; `docs/design/decisions.md`, "D84").
///
/// **The narrowing note is what the per-source charge is observed through**,
/// now that spending the span is what a chunk-shaped source does before its
/// count is cut: the same budget, the same stated span and the same job count
/// produce a note on one shape and silence on the other, which is the
/// accounting difference and nothing else.
///
/// The rows are the plain file's either way, which is what keeps this a
/// statement about the *accounting* rather than about what gets read.
#[tokio::test]
async fn a_block_shaped_source_is_not_charged_the_batch_span() {
    let plain = local(edge_cases());
    let expected = serial_rows(
        pgdt_io::OwnedSource::built(plain.clone()),
        "public.widgets",
        QueryOptions::default(),
    )
    .await;

    let compressed = xz_compress(&edge_cases(), &["--block-size=64"]);
    let xz = Arc::new(CompressedFileSource::open(compressed.path()).unwrap());
    assert!(
        xz.dump().compression_index().unwrap().is_seekable(),
        "a single-block fixture would advise one partition and pass for the wrong reason"
    );
    // **The budget is four of the compressed source's own reader charges**,
    // read off the source rather than restated here, so this stays a test of
    // the accounting when the terms of that charge move. It is asked at the
    // chunk the run will read by, that being one of the terms.
    let chunk = ScanOptions::default().read.chunk();
    let reader =
        xz.parcel_decode_bytes(chunk).expect("a compressed source states its parcel-path cost");
    let budget = 4 * reader;
    let options = QueryOptions::default();
    let replay = Parallelism::workers(4, budget);

    let plan = plan_of(
        pgdt_io::OwnedSource::built(plain),
        "public.widgets",
        ScanOptions::default(),
        options.clone(),
        replay,
    )
    .await;
    match plan.plan_notes() {
        [note] => {
            let PlanNoteKind::BatchSpanNarrowed {
                stated_bytes, planned_bytes, memory_bytes, ..
            } = &note.kind
            else {
                panic!("{note:?}")
            };
            assert_eq!(
                *stated_bytes,
                options.max_source_span.unwrap() as u64,
                "a chunk-shaped source is charged the span, and the note names what was stated"
            );
            assert!(
                *planned_bytes < *stated_bytes,
                "the span was spent to seat the workers: {planned_bytes} of {stated_bytes}"
            );
            assert_eq!(*memory_bytes, budget);
        }
        other => panic!("expected exactly one plan note, got {other:?}"),
    }

    let plan = plan_of(
        pgdt_io::OwnedSource::built(xz),
        "public.widgets",
        ScanOptions::default(),
        options,
        replay,
    )
    .await;
    assert!(
        (0..plan.len()).all(|partition| plan.stream(partition, 8192).plan_notes().is_empty()),
        "the span is not charged here, so the budget affords every worker: {:?}",
        plan.plan_notes()
    );
    assert!(plan.len() > 1, "and the plan really did hand out more than one sub-stream");

    assert_eq!(drained(&plan, 8192).await, expected);
}

/// A source that declines to be split is not split, whatever `--jobs` says —
/// the single-block `.xz`, whose piecewise arm would make two readers
/// each force the other's restart (`docs/design/decisions.md`, "D15"). One
/// sub-stream, and the same rows.
#[tokio::test]
async fn a_single_block_xz_declines_to_be_split() {
    let expected = serial_rows(
        pgdt_io::OwnedSource::built(local(edge_cases())),
        "public.widgets",
        QueryOptions::default(),
    )
    .await;

    let compressed = xz_compress(&edge_cases(), &[]);
    let xz = Arc::new(CompressedFileSource::open(compressed.path()).unwrap());
    assert!(
        !xz.dump().compression_index().unwrap().is_seekable(),
        "fixture must actually be single-block for this test to mean anything"
    );

    let (rows, count) = partitioned_rows(
        pgdt_io::OwnedSource::built(xz),
        "public.widgets",
        QueryOptions::default(),
        8,
    )
    .await;
    assert_eq!(count, 1, "a declining source yields one sub-stream");
    assert_eq!(rows, expected);
}

/// A multi-block `.xz` whose blocks the stated budget cannot hold is
/// read through the streaming decoder, and the plan says so — naming the
/// file's largest block beside the budget that declined it, which is the
/// number the read-buffer budget has to clear.
///
/// **Multi-block on purpose.** The decline is about a file that *does* have
/// seekability to lose; a single-block file has none at any budget and earns
/// `DiagnosticKind::NonSeekableCompressedSource` instead, which is a property
/// of the file and reaches a different channel.
#[tokio::test]
async fn a_budget_declined_parcel_path_announces_the_pallet_to_budget_for() {
    let compressed = xz_compress(&edge_cases(), &["--block-size=512"]);
    let xz = Arc::new(CompressedFileSource::open(compressed.path()).unwrap());
    let index = xz.dump().compression_index().unwrap();
    assert!(index.is_seekable(), "the decline is only interesting on a file with blocks to lose");

    // A budget below one block, so no whole block can be held.
    let budget = index.largest_pallet() - 1;
    let replay = Parallelism::workers(4, budget);
    let plan = plan_of(
        pgdt_io::OwnedSource::built(xz.clone()),
        "public.widgets",
        ScanOptions::default(),
        Default::default(),
        replay,
    )
    .await;
    let notes = plan.plan_notes();
    let declined = notes
        .iter()
        .find_map(|n| match &n.kind {
            PlanNoteKind::CompressedParcelPathDeclined {
                codec,
                pallet_count,
                largest_parcel,
                reader_bytes,
                memory_bytes,
            } => Some((*codec, *pallet_count, *largest_parcel, *reader_bytes, *memory_bytes)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{notes:?}"));
    // A compressed source recommends what its readers cost, so a larger
    // allowance raises its budget, and the note lists that lever alone.
    let levers = notes
        .iter()
        .find(|n| matches!(n.kind, PlanNoteKind::CompressedParcelPathDeclined { .. }))
        .map(|n| n.levers.clone());
    assert_eq!(levers, Some(vec![PlanLever::LargerAllowance]), "{notes:?}");
    // The recourse the note names is the source's own number, not a multiple
    // this test re-derives: one reader's block with the retention list the
    // pool keeps beside it, the chunk buffer a straddling read is assembled
    // into, and the decoder's own retention. The assertion is a lower bound.
    let chunk = ScanOptions::default().read.chunk();
    let reader =
        xz.parcel_decode_bytes(chunk).expect("a compressed source states its parcel-path cost");
    assert!(
        reader > 2 * index.largest_pallet(),
        "the chunk and the decoder are inside it too, not just the two blocks: {reader}"
    );
    assert_eq!(declined, ("xz", index.pallet_count(), index.largest_parcel(), reader, budget));

    // The rows are unaffected — the fallback is slower on a backward read,
    // never a different answer.
    let expected = serial_rows(
        pgdt_io::OwnedSource::built(local(edge_cases())),
        "public.widgets",
        QueryOptions::default(),
    )
    .await;
    assert_eq!(drained(&plan, 8192).await, expected);
}

/// The three shapes that say nothing: a budget that affords a whole block, a
/// plain source (no container to decline), and a single-block `.xz` (nothing
/// to seek by at any budget, which is the file-level warning's case and not
/// this one).
#[tokio::test]
async fn a_parcel_path_that_was_taken_is_silent() {
    let declines = |notes: &[pgdt_query::PlanNote]| {
        notes.iter().any(|n| matches!(n.kind, PlanNoteKind::CompressedParcelPathDeclined { .. }))
    };

    let compressed = xz_compress(&edge_cases(), &["--block-size=512"]);
    let xz = Arc::new(CompressedFileSource::open(compressed.path()).unwrap());
    let (affordable, replay) = (QueryOptions::default(), Parallelism::workers(4, 1 << 30));
    let plan = plan_of(
        pgdt_io::OwnedSource::built(xz),
        "public.widgets",
        ScanOptions::default(),
        affordable.clone(),
        replay,
    )
    .await;
    assert!(!declines(plan.plan_notes()), "{:?}", plan.plan_notes());

    let plain = local(edge_cases());
    let plan = plan_of(
        pgdt_io::OwnedSource::built(plain),
        "public.widgets",
        ScanOptions::default(),
        affordable.clone(),
        replay,
    )
    .await;
    assert!(!declines(plan.plan_notes()), "{:?}", plan.plan_notes());

    // A single-block file, under a budget far too small to hold its one
    // block: still silent here, because it has nothing to seek by whatever
    // the budget says.
    let single = xz_compress(&edge_cases(), &[]);
    let xz = Arc::new(CompressedFileSource::open(single.path()).unwrap());
    let replay = Parallelism::workers(4, 64);
    let plan = plan_of(
        pgdt_io::OwnedSource::built(xz),
        "public.widgets",
        ScanOptions::default(),
        Default::default(),
        replay,
    )
    .await;
    assert!(!declines(plan.plan_notes()), "{:?}", plan.plan_notes());
}

/// A dump of a small table ahead of a large one, written beside its gzip
/// member by `flate2` at the default level, flushed every `flush` bytes so
/// its deflate blocks end there: the plaintext file and the `.gz` one.
fn gzip_dump(dir: &Path, flush: usize) -> (std::path::PathBuf, std::path::PathBuf) {
    use std::io::Write as _;
    let mut plain = String::from("SET client_encoding = 'UTF8';\n\n");
    for (table, rows) in [("small", 50u64), ("large", 120_000)] {
        plain.push_str(&format!(
            "CREATE TABLE public.{table} (\n    id integer,\n    name text\n);\n\n\
             COPY public.{table} (id, name) FROM stdin;\n"
        ));
        for id in 1..=rows {
            plain.push_str(&format!(
                "{id}\trow {id} of {table}, {}\n",
                id.wrapping_mul(7919) % 10_007
            ));
        }
        plain.push_str("\\.\n\n");
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    for piece in plain.as_bytes().chunks(flush) {
        encoder.write_all(piece).unwrap();
        encoder.flush().unwrap();
    }
    let (plain_path, gz) = (dir.join("dump.sql"), dir.join("dump.sql.gz"));
    std::fs::write(&plain_path, &plain).unwrap();
    std::fs::write(&gz, encoder.finish().unwrap()).unwrap();
    (plain_path, gz)
}

/// **A gzip file's first pass says it reads serially**: a cold plan over a
/// file no cache indexed, its mapping pass stopped at a table well before the
/// end, has an index reaching only as far as the pass has decoded, so the
/// plan is one sub-stream whatever `--jobs` says, and its note says why and
/// what ends it — never the decline, which is about a budget. Once a read
/// has reached the end, the indexed source answers, and the same plan says
/// nothing of either.
#[tokio::test]
async fn a_gzip_first_pass_plan_says_it_reads_serially_until_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let (plain, gz) = gzip_dump(dir.path(), 256 * 1024);
    let expected = serial_rows(
        pgdt_io::OwnedSource::built(local(&plain)),
        "public.small",
        QueryOptions::default(),
    )
    .await;
    let opened = || async {
        let origin = pgdt_io::Origin::local(&gz);
        match pgdt_io::open(
            &origin,
            pgdt_io::KnownCompression::Unknown,
            &pgdt_io::WindowStore::default(),
        )
        .await
        .unwrap()
        {
            pgdt_io::Recognized::Source(source) => source,
            pgdt_io::Recognized::Mismatch => unreachable!("claiming nothing is never a mismatch"),
        }
    };
    let (options, replay) = (QueryOptions::default(), Parallelism::workers(4, 1 << 30));
    let first_pass = |notes: &[pgdt_query::PlanNote]| {
        notes.iter().find_map(|n| match &n.kind {
            PlanNoteKind::CompressedFirstPass { codec } => {
                Some((*codec, n.severity(), n.message()))
            }
            _ => None,
        })
    };

    let source = opened().await;
    let plan =
        plan_of(source.clone(), "public.small", ScanOptions::default(), options.clone(), replay)
            .await;
    let notes = plan.plan_notes();
    let (codec, severity, message) = first_pass(notes).unwrap_or_else(|| panic!("{notes:?}"));
    assert_eq!(codec, "gzip");
    assert_eq!(severity, pgdt_model::Severity::Info);
    assert!(message.starts_with("this gzip source has no complete index yet"), "{message}");
    assert!(
        !notes.iter().any(|n| matches!(n.kind, PlanNoteKind::CompressedParcelPathDeclined { .. })),
        "{notes:?}"
    );
    assert_eq!(plan.len(), 1, "a first pass is one sub-stream");
    assert_eq!(drained(&plan, 8192).await, expected);

    // Read to the end, which hands the pass over to the indexed source.
    let mut offset = 0u64;
    loop {
        let read = source.read_at_most(offset, 1 << 20).await.unwrap();
        if read.is_empty() {
            break;
        }
        offset += read.len() as u64;
    }
    assert!(source.dump().compression_index().unwrap().is_complete());
    let plan = plan_of(source, "public.small", ScanOptions::default(), options, replay).await;
    assert!(first_pass(plan.plan_notes()).is_none(), "{:?}", plan.plan_notes());
    assert_eq!(drained(&plan, 8192).await, expected);
}

/// **A gzip decline speaks gzip's words, and is noted wherever the file is not
/// warned of few places to read from**: a file indexed at a spacing its blocks
/// end within, read under a budget below one parcel, is declined as an `.xz`
/// file is, naming its pallets and parcels rather than blocks — every place
/// kept, or one left out of many, which widens a pallet past twice the spacing
/// and warns of nothing. Where a budget left out as many places as it kept, the
/// warning speaks and the note does not (`docs/design/decisions.md`, "D19").
#[tokio::test]
async fn a_gzip_decline_names_its_pallets_wherever_no_warning_speaks() {
    const SPACING: u64 = 128 << 10;
    let dir = tempfile::tempdir().unwrap();
    // A flush no multiple of the spacing, so two parcels pass twice it.
    let (plain, gz) = gzip_dump(dir.path(), 48 * 1024);
    let expected = serial_rows(
        pgdt_io::OwnedSource::built(local(&plain)),
        "public.large",
        QueryOptions::default(),
    )
    .await;
    let every = pgdt_io::internal::gzip_indexed_in_memory(&std::fs::read(&gz).unwrap(), SPACING);
    let every = pgdt_io::CompressionIndex::Gzip(every);
    let places = every.pallet_count() - 1;
    assert!(places > 4, "{places} places");
    for left_out in [0, 1, places.div_ceil(2)] {
        let index = pgdt_io::internal::index_withdrawing(&every, |n| n <= left_out);
        assert!(index.pallet_count() > 1, "more than one pallet, so a count to lose");
        assert_eq!(index.largest_pallet() > 2 * SPACING, left_out > 0, "{left_out} left out");
        let warned = index.few_places().is_some();
        assert_eq!(warned, left_out > 1, "{left_out} left out of {places}");
        let (pallets, budget) = (index.pallet_count(), index.largest_parcel() - 1);
        let source = Arc::new(CompressedFileSource::with_index(&gz, index).unwrap());
        let replay = Parallelism::workers(4, budget);
        let plan = plan_of(
            pgdt_io::OwnedSource::built(source),
            "public.large",
            ScanOptions::default(),
            Default::default(),
            replay,
        )
        .await;
        let notes = plan.plan_notes();
        let declined = notes.iter().find(|n| {
            matches!(n.kind, PlanNoteKind::CompressedParcelPathDeclined { codec: "gzip", .. })
        });
        assert_eq!(declined.is_some(), !warned, "{left_out} left out: {notes:?}");
        if let Some(declined) = declined {
            let message = declined.message();
            let begins = format!("this gzip source has {pallets} ");
            assert!(message.starts_with(&begins), "{message}");
            assert!(message.ends_with("to read it a parcel at a time"), "{message}");
        }
        assert_eq!(drained(&plan, 8192).await, expected, "{left_out} left out");
    }
}

/// A stated byte budget caps the sub-stream count below the stated `--jobs`,
/// which is the arithmetic a memory-bounded caller states both numbers for
/// (`docs/design/decisions.md`, "D4"). The
/// rows are unaffected.
///
/// **The divisor is two terms, not one**: what a concurrent reader costs the
/// source (`partition_bytes`) plus what a sub-stream's held batch pins
/// (`max_source_span`, charged here because a plain file retains by the read
/// chunk). **The second term is a ceiling the plan spends before it cuts the
/// count** (`docs/design/decisions.md`, "D84"), so a budget of six
/// reader-units against eight jobs narrows a two-unit span to the announced
/// read chunk and then affords three workers — the count binds only once the
/// span has nothing left to give.
///
/// **The unit is read off the source rather than restated**
/// ([`partition_unit`]), so the arithmetic below stays the arithmetic under
/// test when the plain source's own reader charge moves.
///
/// **The plan says why, too**: [`PlanNoteKind::ParallelismBudgetLimited`]
/// names the same two divisor terms and the budget that declined them, so this
/// exact arithmetic is checked against the diagnostic as well as against the
/// sub-stream count.
#[tokio::test]
async fn a_tight_budget_hands_out_fewer_sub_streams_than_jobs() {
    let source = local(types_fixture(16, "default"));
    let expected = serial_rows(
        pgdt_io::OwnedSource::built(source.clone()),
        "public.t_int",
        QueryOptions::default(),
    )
    .await;

    // One reader-unit read plus a floored span pinned makes a budget of six
    // such units afford three workers however many jobs are asked for.
    let scan = ScanOptions::default();
    let floor = scan.read.chunk_size_bytes as u64;
    let chunk = partition_unit(&source, &scan);
    let budget = 6 * chunk;
    let planned = (budget / (chunk + floor)) as usize;
    assert_eq!(planned, 3, "eight jobs at this budget plan down to three");
    let options = QueryOptions { max_source_span: Some(2 * chunk as usize), ..Default::default() };
    let plan = plan_of(
        pgdt_io::OwnedSource::built(source),
        "public.t_int",
        scan,
        options,
        Parallelism::workers(8, budget),
    )
    .await;
    assert_eq!(plan.len(), planned, "the budget binds before the job count does");
    match plan.plan_notes() {
        [narrowed, d] => {
            let PlanNoteKind::BatchSpanNarrowed { stated_bytes, planned_bytes, .. } =
                &narrowed.kind
            else {
                panic!("{narrowed:?}")
            };
            assert_eq!(*stated_bytes, 2 * chunk);
            assert_eq!(*planned_bytes, floor);
            let PlanNoteKind::ParallelismBudgetLimited {
                requested,
                planned: planned_workers,
                footprint,
                max_source_span,
                memory_bytes,
            } = &d.kind
            else {
                panic!("{d:?}")
            };
            assert_eq!(*requested, 8);
            assert_eq!(*planned_workers, planned);
            assert_eq!(*footprint, chunk);
            assert_eq!(*max_source_span, Some(floor));
            assert_eq!(*memory_bytes, budget);
        }
        other => panic!("expected the narrowing note and the count note, got {other:?}"),
    }

    assert_eq!(drained(&plan, 8192).await, expected);
}

/// **The span's floor is the chunk this query announced, not the shipped
/// default** (`docs/design/decisions.md`, "D84"): what a held batch pins is its
/// span rounded out to the unit the source retains, and that unit is the read
/// size the replay loop announces (`ReadOptions::chunk_size_bytes`).
///
/// The shape is the test above at a sixteenth of the shipped chunk and at a
/// budget leaving the readers asked for under a unit of span each, so the
/// floor is the whole answer. The plain source's reader charge follows the announced chunk down, the floor does too, and the
/// budget seats seven of the eight; at the shipped 1 MiB the span would have
/// floored sixteen times above the unit a batch actually pins and six of those
/// seven would have been declined for bytes nothing holds — which is the defect
/// this pins.
#[tokio::test]
async fn the_span_floors_at_the_announced_chunk_not_the_shipped_one() {
    let source = local(types_fixture(16, "default"));
    let expected = serial_rows(
        pgdt_io::OwnedSource::built(source.clone()),
        "public.t_int",
        QueryOptions::default(),
    )
    .await;

    let scan = ScanOptions {
        read: ReadOptions::default().with_chunk_size(64 << 10),
        ..ScanOptions::default()
    };
    let floor = scan.read.chunk_size_bytes as u64;
    let shipped_floor = ScanOptions::default().read.chunk_size_bytes as u64;
    let unit = partition_unit(&source, &scan);
    assert!(unit < shipped_floor, "the reader charge follows the announced chunk down: {unit}");
    let budget = 14 * unit;
    let planned = (budget / (unit + floor)) as usize;
    assert_eq!(planned, 7, "seven of the eight, at the announced floor");
    assert!(
        budget / (unit + shipped_floor) <= 1,
        "one at most at the shipped floor, which is what makes this test discriminating"
    );

    // Eight readers of one unit inside fourteen units: the count is afforded
    // with under a unit of span each, so what the span narrows to is the floor
    // and nothing else.
    let replay = Parallelism::workers(8, budget);
    let plan = plan_of(
        pgdt_io::OwnedSource::built(source),
        "public.t_int",
        scan,
        Default::default(),
        replay,
    )
    .await;
    assert_eq!(plan.len(), planned);
    match plan.plan_notes() {
        [narrowed, limited] => {
            let PlanNoteKind::BatchSpanNarrowed { planned_bytes, workers, .. } = &narrowed.kind
            else {
                panic!("{narrowed:?}")
            };
            assert_eq!(*planned_bytes, floor, "narrowed to the announced chunk");
            assert_eq!(*workers, planned);
            let PlanNoteKind::ParallelismBudgetLimited { requested, max_source_span, .. } =
                &limited.kind
            else {
                panic!("{limited:?}")
            };
            assert_eq!(*requested, 8);
            assert_eq!(*max_source_span, Some(floor));
        }
        other => panic!("expected the narrowing note and the count note, got {other:?}"),
    }

    let rows = drained(&plan, 8192).await;
    assert_eq!(rows, expected, "the rows are the serial oracle's whatever the chunk");
}

/// **A plan over a complete cache prices its readers at its own chunk**: the
/// plan asks the source's advice at the chunk it reads in, so a source
/// nothing has read yet — a cache's, opened with no mapping pass — sizes a
/// reader from that chunk rather than from its pool's ceiling. The
/// note at the shipped chunk advises a smaller one, and planned again at that
/// smaller one over the same, still unread, source the budget seats seven of
/// the eight sub-streams; priced at the ceiling it seats one.
#[tokio::test]
async fn a_plan_over_a_complete_cache_prices_its_own_chunk() {
    let path = types_fixture(16, "default");
    let expected = serial_rows(
        pgdt_io::OwnedSource::built(local(&path)),
        "public.t_int",
        QueryOptions::default(),
    )
    .await;

    let small = ReadOptions::default().with_chunk_size(64 << 10);
    let scan = ScanOptions { read: small, ..ScanOptions::default() };
    let unit = partition_unit(&local(&path), &scan);
    // A unit and its floored span apiece, seven of them.
    let replay = arranged_as(Parallelism::workers(8, 14 * unit));

    let mapper = local(&path);
    let index = pgdt_fixtures::build_index(mapper.as_ref(), &ScanOptions::default()).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dump =
        dump_over(pgdt_io::OwnedSource::built(local(&path)), &index, dir.path()).await.unwrap();
    let table = dump.table(&common::selector("public.t_int")).unwrap().unwrap();

    let shipped = table.plan(ReadOptions::default(), QueryOptions::default(), &replay).unwrap();
    let advised = shipped
        .plan_notes()
        .iter()
        .find(|note| matches!(note.kind, PlanNoteKind::ParallelismBudgetLimited { .. }))
        .unwrap_or_else(|| panic!("{:?}", shipped.plan_notes()));
    assert!(advised.levers.contains(&PlanLever::SmallerReadChunk), "{advised:?}");

    let plan = table.plan(small, QueryOptions::default(), &replay).unwrap();
    assert_eq!(plan.len(), 7, "the smaller chunk seats what the note advised it for");
    assert_eq!(drained(&plan, 8192).await, expected);
}

/// **`max_source_span: None` opts a query out of the span term entirely**,
/// falling back to the decode-footprint-only divisor a discovery worker's own
/// call uses — an unbounded batch has no number to add, and pretending it
/// were zero would silently under-count what a sub-stream can grow to hold.
/// So the same budget that a stated span would have clamped to one worker
/// affords two once the span is left unbounded.
///
/// The diagnostic agrees: `max_source_span` reads back `None` rather than a
/// number that was never charged.
#[tokio::test]
async fn an_unbounded_span_falls_back_to_the_decode_footprint_alone() {
    let source = local(types_fixture(16, "default"));
    let expected = serial_rows(
        pgdt_io::OwnedSource::built(source.clone()),
        "public.t_int",
        QueryOptions::default(),
    )
    .await;

    let chunk = partition_unit(&source, &ScanOptions::default());
    let options = QueryOptions { max_source_span: None, ..Default::default() };
    let replay = Parallelism::workers(8, 2 * chunk);
    let plan = plan_of(
        pgdt_io::OwnedSource::built(source),
        "public.t_int",
        ScanOptions::default(),
        options,
        replay,
    )
    .await;
    assert_eq!(plan.len(), 2, "an unbounded span divides by the decode footprint alone");
    match plan.plan_notes() {
        [d] => {
            let PlanNoteKind::ParallelismBudgetLimited {
                requested,
                planned,
                footprint,
                max_source_span,
                memory_bytes,
            } = &d.kind
            else {
                panic!("{d:?}")
            };
            assert_eq!(*requested, 8);
            assert_eq!(*planned, 2);
            assert_eq!(*footprint, chunk);
            assert_eq!(*max_source_span, None);
            assert_eq!(*memory_bytes, 2 * chunk);
        }
        other => panic!("expected exactly one plan note, got {other:?}"),
    }

    assert_eq!(drained(&plan, 8192).await, expected);
}

/// **A `Dump`'s plan replays what a cold query's own mapping pass would**: the
/// same partitions, the same rows, a schema known before any is read — and
/// each partition started afresh as often as it is asked for, at whatever
/// batch size. A map short of the file's end builds no `Dump`, and so is
/// refused before a byte is read.
#[tokio::test]
async fn a_dump_s_plan_replays_as_the_mapping_pass_would() {
    use pgdt_core::Error;
    use pgdt_fixtures::build_index;
    use pgdt_mapping::statistics::StatisticsRequest;

    let path = partitions_fixture(16, "load-via-partition-root");
    let source = OwnedSource::from(LocalFileSource::open(&path).unwrap());
    let dump = mapped(source.clone(), &StatisticsRequest::DATA).await;
    let options = QueryOptions::default();
    let replay = arranged_as(Parallelism::workers(4, 1 << 30));

    let mut compared = 0;
    for name in dump.tables() {
        let table = dump.table(&name.into()).unwrap().unwrap();
        // A partition written through its root refuses, there and cold
        // alike (`KD158`).
        if let Err(Error::PartitionThroughRoot { .. }) = table.schema(&options) {
            continue;
        }
        let (expected, count) =
            partitioned_rows(source.clone(), &name.qualified_name(), QueryOptions::default(), 4)
                .await;
        let plan = table.plan(ReadOptions::default(), options.clone(), &replay).unwrap();
        assert_eq!(plan.len(), count, "{}", name.qualified_name());
        let schema = table.schema(&options).unwrap();
        assert_eq!(plan.resolved_schema().schema(), schema.schema());
        for _ in 0..2 {
            let mut rows = Rows::new();
            for partition in 0..plan.len() {
                let mut stream = plan.stream(partition, 1);
                while let Some(batch) = stream.next().await {
                    let batch = batch.unwrap();
                    assert!(batch.num_rows() <= 1);
                    assert_eq!(batch.schema(), *schema.schema());
                    rows.extend(rows_of(&batch));
                }
            }
            assert_eq!(rows, expected, "{}", name.qualified_name());
        }
        compared += 1;
    }
    assert!(compared > 1);

    // A map claiming less than the whole file: nothing is scanned to finish it.
    let mut partial = build_index(&source, &ScanOptions::default()).await.unwrap();
    partial.scanned_through = 1;
    let dir = tempfile::tempdir().unwrap();
    let refused = dump_over(source, &partial, dir.path()).await.err().unwrap();
    assert!(matches!(refused, Error::MapIncomplete { scanned_through: 1, .. }), "{refused}");
}

/// The local file underneath, every read it answers recorded as `(offset,
/// len)`; its advice is forwarded, a source declining to advise being never
/// cut.
impl Recording {
    /// It, paired with its file's owner.
    fn owned(self: &Arc<Self>) -> OwnedSource {
        OwnedSource::built(Arc::clone(&self.inner)).wrap(|_| Arc::clone(self) as _)
    }
}

struct Recording {
    inner: Arc<LocalFileSource>,
    reads: std::sync::Mutex<Vec<(u64, usize)>>,
}

impl ByteRangeSource for Recording {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>,
    > {
        self.reads.lock().unwrap().push((offset, len));
        self.inner.read_range(offset, len)
    }
    fn extent(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<pgdt_io::Extent>> + Send + '_>,
    > {
        self.inner.extent()
    }
    fn partitions(
        &self,
        range: std::ops::Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> pgdt_io::Partitioning {
        self.inner.partitions(range, chunk, budget)
    }
}

/// **A segment inside a line searches for its first row only to its own
/// limit**: the line's owner reads it once, each segment cut inside it
/// reads its own bytes and owns no row, so the replay reads the line about
/// twice however many segments it is cut into — where a search run on to the
/// line's end reads it once more for each — and answers the serial rows.
#[tokio::test]
async fn a_segment_inside_a_line_reads_only_to_its_limit() {
    const LONG: usize = 16 << 10;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.sql");
    let mut file = b"COPY public.t (a) FROM stdin;\na\n".to_vec();
    file.extend(std::iter::repeat_n(b'x', LONG));
    file.extend_from_slice(b"\nb\n\\.\n");
    std::fs::write(&path, &file).unwrap();

    let chunk = 64usize;
    let scan = ScanOptions {
        read: ReadOptions::default().with_chunk_size(chunk),
        ..ScanOptions::default()
    };
    let options = QueryOptions {
        schema_mode: pgdt_codec::SchemaMode::Strings,
        max_source_span: None,
        ..QueryOptions::default()
    };
    let source = Arc::new(Recording {
        inner: Arc::new(LocalFileSource::open(&path).unwrap()),
        reads: std::sync::Mutex::new(Vec::new()),
    });
    let cold = Cold { scan, ..Cold::default() };
    let expected = serial_rows_in(&cold, source.owned(), "public.t", options.clone()).await;
    assert_eq!(expected.len(), 3, "`a`, the long row and `b`");

    let replay = Parallelism::workers(16, 1 << 30);
    let plan = plan_of(source.owned(), "public.t", scan, options, replay).await;
    assert!(plan.len() > 4, "the line is cut into several segments: {}", plan.len());
    source.reads.lock().unwrap().clear();
    assert_eq!(drained(&plan, 8192).await, expected);
    let read: usize = source.reads.lock().unwrap().iter().map(|&(_, len)| len).sum();
    let bound = 2 * file.len() + plan.len() * chunk;
    assert!(read <= bound, "{read} bytes read replaying a {}-byte file, past {bound}", file.len());
}
