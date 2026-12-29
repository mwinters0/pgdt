//! `pgdt_mapping::map_file` — `pgdt parse`'s scan
//! (`docs/design/decisions.md`, "The CLI").
//!
//! **The claim these tests exist for**: a scan that stopped partway leaves a
//! cache that a later `map_file` finishes, and the finished index is
//! indistinguishable from one `build_index` produced in a single pass. That is
//! the property that would fail *silently* — a resumed scan that dropped a
//! span, mis-seamed a boundary, or lost a census would still print a plausible
//! listing.
//!
//! **Every scan here is at the data level** (`StatisticsRequest::DATA`, a
//! fixture's refused column at the metadata level as every sweep maps it:
//! `common::sweep_request`), so it censuses as the eager producer does, and its statistics are dropped
//! before the two are compared, the eager producer gathering none
//! ([`assert_matches_eager`]). A gathering scan's statistics are compared
//! against a serial one's instead, by `tests/statistics.rs` and
//! `crates/pgdt/tests/determinism.rs`. The back-fill tests start from a map at the
//! metadata level (`StatisticsRequest::METADATA`) over a dropping or a
//! cancelling source, to see what an interrupted back-fill banks and reports.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::datatypes::{DataType, TimeUnit};
use futures::StreamExt;
use pgdt_codec::{ColumnResolution, SchemaMode, resolve_columns};
use pgdt_dump::cache::{CacheMode, CacheStatus, LoadedCache};
use pgdt_dump::{ReadOptions, ScanOptions, cache, check_tiling, preamble_only};
use pgdt_fixtures::build_index;
use pgdt_fixtures::{INSERT_FLAG_SETS, OpenUntilEnd, arranged, remove_cache};
use pgdt_io::OwnedSource;
use pgdt_io::{ByteRangeSource, LocalFileSource};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{StoppedIn, map_file};
use pgdt_model::PostgresInvalidValues;
use pgdt_model::{DataBlock, DumpIndex, SpanBody, StandardStrings};
use pgdt_query::QueryOptions;

/// A cancellation already asked for, so the scan under it stops at its first
/// poll rather than at a moment a test would have to arrange.
fn already_cancelled() -> CancellationToken {
    let cancel = CancellationToken::new();
    cancel.cancel();
    cancel
}

/// A private copy of the hand-written `edge_cases.sql` in a fresh tempdir, so each
/// test may freely write the colocated `.pgdt` beside it — same fixture and
/// same convention as `tests/query_cache.rs`, which is what makes the "a query
/// stops at its target" setup below behave identically here.
mod common;
use common::Cold;
use common::sandboxed_edge_cases as sandboxed;
use tokio_util::sync::CancellationToken;

/// What `mode`'s cache holds for `source`, as a run saved it — `None` where
/// nothing readable is there.
async fn saved(mode: &CacheMode, source: &OwnedSource) -> Option<DumpIndex> {
    let path = mode.path().expect("an enabled cache");
    match pgdt_dump::internal::load(path, source.dump()).await.unwrap() {
        CacheStatus::Loaded(loaded) => Some(loaded.index),
        _ => None,
    }
}

/// `index` with every block's statistics dropped, as the eager pass leaves it.
fn without_statistics(index: &DumpIndex) -> DumpIndex {
    let mut index = index.clone();
    for span in &mut index.spans {
        if let SpanBody::Data(DataBlock::Rows(block)) = &mut span.body {
            Arc::make_mut(&mut block.record).statistics = None;
        }
    }
    index
}

/// Assert that a resumed/finished index is what a single eager pass produces,
/// once the statistics the eager pass never gathers are dropped from it.
/// Field by field before the whole-struct comparison, so a failure names which
/// half drifted rather than dumping two entire indexes.
fn assert_matches_eager(actual: &DumpIndex, eager: &DumpIndex, label: &str) {
    let actual = &without_statistics(actual);
    assert_eq!(actual.scanned_through, eager.scanned_through, "{label}: scanned_through");
    assert_eq!(actual.spans.len(), eager.spans.len(), "{label}: span count");
    for (i, (a, e)) in actual.spans.iter().zip(&eager.spans).enumerate() {
        assert_eq!(a, e, "{label}: span {i}");
    }
    assert_eq!(actual.metadata, eager.metadata, "{label}: metadata");
    assert_eq!(actual.roles, eager.roles, "{label}: roles");
    assert_eq!(actual.tablespaces, eager.tablespaces, "{label}: tablespaces");
    assert_eq!(actual, eager, "{label}");
}

/// A cold `map_file` against a file with no cache at all is `build_index` by
/// another route — the baseline the resumed cases below are measured against
/// — its `INSERT` runs' columns founded over the same DDL.
#[tokio::test]
async fn a_cold_map_file_matches_build_index() {
    let flag_sets = ["default", "data-only", "schema-only"].into_iter().chain(INSERT_FLAG_SETS);
    for schema_dir in ["edge_cases", "emitters", "objects", "partitions", "statistics", "types"] {
        for flag_set in flag_sets.clone() {
            let fixture = common::fixture(16, schema_dir, flag_set);
            if !fixture.exists() {
                continue;
            }
            let dir = tempfile::tempdir().unwrap();
            let dump = dir.path().join("dump.sql");
            std::fs::copy(&fixture, &dump).unwrap();
            let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
            let mode = CacheMode::enabled(cache::colocated_path(&dump));

            let run = map_file(
                mode.open_source(source.clone()).await.unwrap(),
                ReadOptions::default(),
                &arranged(1),
                PostgresInvalidValues::Default,
                &common::sweep_request(&fixture),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
            assert_eq!(run.resumed_from, 0, "{schema_dir}/{flag_set}: nothing to resume from");
            assert!(run.interrupted.is_none());
            let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
            assert_matches_eager(&run.index, &eager, &format!("{schema_dir}/{flag_set}"));
        }
    }
}

/// **What `--jobs` buys a `parse`, and the property it must not cost.** The
/// mapping pass offers every open `COPY` region to the leader's scheduler, so a
/// block large enough to cut is scanned by workers that split its interior —
/// and the index that comes out is still, span for span and census for census,
/// what one serial eager pass gives (`docs/design/decisions.md`, "D52").
///
/// **A fixture is small, so the chunk size is announced small.** The local
/// source's partition is a fixed multiple of the read chunk, so at the shipped
/// 1 MiB every block here is inside one partition and none is cut — which would
/// make this the serial path compared to
/// itself. At 64 bytes the scheduler takes every block past a chunk and cuts
/// those past a partition, at 512 it takes the larger ones and
/// leaves the rest to the serial scanner, so the mixed case — a scan that
/// alternates between the two paths — is in here too. `tests/wait_policy.rs` is
/// where "the leader was actually reached under these options" is asserted, off
/// the one announcement only its scheduler makes.
#[tokio::test]
async fn a_parallel_mapping_pass_builds_the_index_a_serial_one_does() {
    for schema_dir in ["edge_cases", "emitters", "objects", "partitions", "statistics", "types"] {
        for flag_set in ["default", "data-only"] {
            let fixture = common::fixture(16, schema_dir, flag_set);
            if !fixture.exists() {
                continue;
            }
            let dir = tempfile::tempdir().unwrap();
            let dump = dir.path().join("dump.sql");
            std::fs::copy(&fixture, &dump).unwrap();
            let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
            let eager = build_index(&source, &ScanOptions::default()).await.unwrap();

            for chunk_size in [64usize, 512] {
                for jobs in [2usize, 3, 8] {
                    let label =
                        format!("{schema_dir}/{flag_set}, {jobs} jobs, {chunk_size}B chunk");
                    let mode =
                        CacheMode::enabled(dir.path().join(format!("{chunk_size}-{jobs}.pgdt")));
                    let options = ReadOptions::default().with_chunk_size(chunk_size);
                    let run = map_file(
                        mode.open_source(source.clone()).await.unwrap(),
                        options,
                        &arranged(jobs),
                        PostgresInvalidValues::Default,
                        &StatisticsRequest::DATA,
                        &CancellationToken::new(),
                    )
                    .await
                    .unwrap();
                    assert!(run.interrupted.is_none(), "{label}");
                    assert_matches_eager(&run.index, &eager, &label);
                }
            }
        }
    }
}

/// **The central claim of resuming.** A query that stopped at its target leaves a
/// genuinely partial cache; `map_file` finishes it, and the result is span for
/// span — census included — what one eager pass gives.
#[tokio::test]
async fn a_partial_cache_is_finished_into_the_same_index_an_eager_scan_builds() {
    let (_dir, dump) = sandboxed();
    let cache_path = cache::colocated_path(&dump);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let size = source.extent().await.unwrap().exact().unwrap();
    let mode = CacheMode::enabled(cache_path.clone());

    // A cold query stops once `widgets` is settled, well short of EOF.
    let cold = Cold { cache: mode.clone(), ..Cold::default() };
    let stream = cold.stream(source.clone(), "public.widgets", QueryOptions::default()).await;
    let mut stream = stream.unwrap().unwrap();
    while stream.next().await.is_some() {}
    let Some(partial) = saved(&mode, &source).await else { panic!("the query wrote a cache") };
    assert!(partial.scanned_through < size, "sanity: the query really did stop short");

    let run = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(run.resumed_from, partial.scanned_through, "resumed at the cache's own frontier");
    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    assert!(
        partial.blocks().count() < eager.blocks().count(),
        "sanity: the query left blocks unmapped for this to find"
    );
    assert_matches_eager(&run.index, &eager, "resumed from a query's partial cache");

    // And what landed on disk is the finished index, not the partial one.
    let Some(reloaded) = saved(&mode, &source).await else { panic!("the map wrote a cache") };
    assert_eq!(reloaded.scanned_through, size);
    assert_eq!(without_statistics(&reloaded).spans, eager.spans);
}

/// **A cold query of a run's table stops at the run's end**, as at a `COPY`
/// block's `\.`: over every generated `INSERT` set of `types`, the first
/// run's table read cold saves a map through that run and no further, every
/// row of it streamed, and `map_file` finishes that map into the one an
/// eager pass builds — the line it resumes numbering from the run's end's.
#[tokio::test]
async fn a_cold_query_of_a_run_s_table_stops_at_its_end() {
    for flag_set in INSERT_FLAG_SETS {
        let label = format!("types/{flag_set}");
        let dir = tempfile::tempdir().unwrap();
        let dump = dir.path().join("dump.sql");
        std::fs::copy(common::fixture(16, "types", flag_set), &dump).unwrap();
        let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
        let size = source.extent().await.unwrap().exact().unwrap();
        let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
        let first = eager.blocks().find(|b| b.syntax.is_insert() && b.record.row_count > 0);
        let run = first.unwrap_or_else(|| panic!("{label}: a run holding rows"));
        let mode = CacheMode::enabled(cache::colocated_path(&dump));
        let cold = Cold { cache: mode.clone(), ..Cold::default() };
        let name = run.header.qualified_name();
        let stream = cold.stream(source.clone(), &name, QueryOptions::default()).await;
        let mut stream = stream.unwrap().unwrap();
        let mut rows = 0;
        while let Some(batch) = stream.next().await {
            rows += batch.unwrap().num_rows() as u64;
        }
        assert_eq!(rows, run.record.row_count, "{label}: {name}'s rows");
        let partial = saved(&mode, &source).await.expect("the query wrote a cache");
        assert_eq!(partial.scanned_through, run.address.end_offset, "{label}: {name}");
        assert!(partial.scanned_through < size, "{label}: the query stopped short");
        let text = std::fs::read(&dump).unwrap();
        let before = &text[..partial.scanned_through as usize];
        let line = before.iter().filter(|&&byte| byte == b'\n').count() as u64 + 1;
        assert_eq!(partial.line.get(), line, "{label}: the line the map stands on");
        let finished = map_file(
            mode.open_source(source.clone()).await.unwrap(),
            ReadOptions::default(),
            &arranged(1),
            PostgresInvalidValues::Default,
            &StatisticsRequest::DATA,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(finished.resumed_from, partial.scanned_through, "{label}");
        assert_matches_eager(&finished.index, &eager, &label);
        assert_eq!(finished.index.line, eager.line, "{label}: the line at the file's end");
    }
}

/// A block-rich dump with one three-row `COPY` block per table, the schema
/// section first the way `pg_dump` orders a plain dump. The shape koji cannot
/// show — block-rich and byte-poor — at a size a test can afford, and the one
/// the save throttle's gate is for: each block takes far less to read than a
/// save to write.
fn block_rich(dir: &Path, tables: usize) -> PathBuf {
    let mut sql = String::from("SET client_encoding = 'UTF8';\n\n");
    for i in 0..tables {
        sql.push_str(&format!("CREATE TABLE public.t{i} (id integer, v text);\n\n"));
    }
    for i in 0..tables {
        sql.push_str(&format!("COPY public.t{i} (id, v) FROM stdin;\n"));
        for row in 0..3 {
            sql.push_str(&format!("{row}\tvalue {row} of t{i}\n"));
        }
        sql.push_str("\\.\n\n\n");
    }
    let dump = dir.join("block_rich.sql");
    std::fs::write(&dump, sql).unwrap();
    dump
}

/// **A map of many blocks, most of them closing where no save fell due**
/// (`docs/design/decisions.md`, "D62"), which no fixture with three blocks
/// shows:
///
/// - **The early stop.** `target_settled` reads the map, so a query of the
///   *last* table stops on its block, short of EOF.
/// - **The map is whole.** The cache the query banks holds all 40 blocks, and
///   finishing it reproduces the eager index span for span.
#[tokio::test]
async fn a_query_settles_on_a_late_block_and_banks_every_block_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let dump = block_rich(dir.path(), 40);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let size = source.extent().await.unwrap().exact().unwrap();
    let mode = CacheMode::enabled(cache::colocated_path(&dump));

    let cold = Cold { cache: mode.clone(), ..Cold::default() };
    let stream = cold.stream(source.clone(), "public.t39", QueryOptions::default()).await;
    let mut stream = stream.unwrap().unwrap();
    let mut rows = 0;
    while let Some(batch) = stream.next().await {
        rows += batch.unwrap().num_rows();
    }
    assert_eq!(rows, 3, "the last table's rows");

    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    let last_end = eager.blocks().last().expect("40 blocks").address.end_offset;
    assert!(last_end < size, "sanity: the file does not end at the last block");

    let Some(banked) = saved(&mode, &source).await else { panic!("the query wrote a cache") };
    assert_eq!(banked.scanned_through, last_end, "stopped on the settling block, not at EOF");
    assert_eq!(banked.blocks().count(), 40, "every block before it is in the map too");

    let run = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_matches_eager(&run.index, &eager, "finished from a query's cache");
}

/// **An interrupt banks every block that closed before it**, whether or not a
/// save fell due there (`docs/design/decisions.md`, "D62"): the flag trips
/// inside the 31st of 40 small blocks,
/// and the map and the cache both end at the 30th's end.
#[tokio::test]
async fn an_interrupt_banks_every_block_that_closed() {
    let dir = tempfile::tempdir().unwrap();
    let dump = block_rich(dir.path(), 40);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let size = source.extent().await.unwrap().exact().unwrap();
    let mode = CacheMode::enabled(cache::colocated_path(&dump));
    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    let addresses: Vec<_> = eager.blocks().map(|block| block.address.clone()).collect();
    let (last_closed, open) = (addresses[29].end_offset, addresses[30].data_offset);

    let cancel = CancellationToken::new();
    let tripping =
        CancelsPast { inner: Arc::clone(source.source()), trip: open, cancel: cancel.clone() };
    let run = map_file(
        mode.open_source(source.wrap(|_| Arc::new(tripping))).await.unwrap(),
        ReadOptions::default().with_chunk_size(1),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &cancel,
    )
    .await
    .unwrap();
    assert_eq!(run.interrupted, Some(StoppedIn::Mapping));
    let saved = saved(&mode, &source).await.expect("the interrupt banked the map");
    for (index, which) in [(&run.index, "the map"), (&saved, "the cache")] {
        assert_eq!(index.scanned_through, last_closed, "{which}");
        assert_eq!(index.blocks().count(), 30, "{which}");
        assert_eq!(check_tiling(&index.spans, size), vec![], "{which}");
    }
}

/// **A read dropped as the pass reads its spans' text back, the scan at the
/// file's end, leaves the map where its last block closed**, tiling the file
/// with neither the statement past that block nor its own text in it, so a
/// resumed run reads the end again and attaches every span's text.
#[tokio::test]
async fn a_read_dropped_attaching_the_text_leaves_the_map_at_its_last_block() {
    let dir = tempfile::tempdir().unwrap();
    let dump = block_rich(dir.path(), 3);
    let mut sql = std::fs::read(&dump).unwrap();
    sql.extend_from_slice(b"CREATE INDEX t0_id ON public.t0 USING btree (id);\n");
    std::fs::write(&dump, sql).unwrap();
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let size = source.extent().await.unwrap().exact().unwrap();
    let mode = CacheMode::enabled(cache::colocated_path(&dump));
    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    let last_end = eager.blocks().last().unwrap().address.end_offset;
    assert!(
        !matches!(eager.spans.last().unwrap().body, SpanBody::Data(_)),
        "sanity: a span opens past the last block, for the pass to take back"
    );

    // The text's reads go back to the file's start, the scan having read its
    // end; the prepass's own come before any read of it. **Put in place past
    // the open**, whose check for an archive reads a file this small whole.
    let cancel = CancellationToken::new();
    let at_end = std::sync::atomic::AtomicBool::new(false);
    let dropping = Drops {
        ahead: None,
        inner: Arc::clone(source.source()),
        when: Box::new(move |offset, len| {
            use std::sync::atomic::Ordering::Relaxed;
            at_end.fetch_or(offset + len as u64 >= size, Relaxed) && offset == 0
        }),
        completing: false,
        cancel: cancel.clone(),
    };
    let mut opened = mode.open_source(source.clone()).await.unwrap();
    opened.source = opened.source.wrap(|_| Arc::new(dropping));
    let run = map_file(
        opened,
        ReadOptions::default().with_chunk_size(16),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &cancel,
    )
    .await
    .expect("a dropped read is an interrupted run, not an error");
    assert_eq!(run.interrupted, Some(StoppedIn::Mapping));
    let saved = saved(&mode, &source).await.expect("the interrupt banked the map");
    for (index, which) in [(&run.index, "the map"), (&saved, "the cache")] {
        assert_eq!(index.scanned_through, last_end, "{which}");
        assert_eq!(check_tiling(&index.spans, size), vec![], "{which}");
        let tail = index.spans.last().unwrap();
        assert!(matches!(tail.body, SpanBody::Unscanned), "{which}: {tail:?}");
        assert_eq!(tail.start, last_end, "{which}");
    }

    let resumed = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(resumed.resumed_from, last_end);
    assert_matches_eager(&resumed.index, &eager, "resumed after a dropped read of the text");
}

/// **A file opening on blank lines ahead of its first block maps from byte
/// 0**: no span opens on them and the preamble holds none to extend, so the
/// block's reaches back over them.
#[tokio::test]
async fn blank_lines_ahead_of_the_first_block_are_the_block_s() {
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql");
    std::fs::write(&dump, b"\n\nCOPY public.t (a) FROM stdin;\n1\n\\.\n\nSELECT 1;\n").unwrap();
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let size = source.extent().await.unwrap().exact().unwrap();
    let run = map_file(
        CacheMode::DISABLED.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(check_tiling(&run.index.spans, size), vec![]);
}

/// The other shape of partial cache: `--preamble-only`, which stops at the
/// first `COPY` header and leaves an `Unscanned` tail covering everything
/// after it. Resuming from it must splice onto the prepass's spans rather than
/// starting a second, parallel map.
#[tokio::test]
async fn a_preamble_only_cache_is_finished_into_the_same_index() {
    let (_dir, dump) = sandboxed();
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let mode = CacheMode::enabled(cache::colocated_path(&dump));

    preamble_only(mode.open_source(source.clone()).await.unwrap(), &ScanOptions::default())
        .await
        .unwrap();
    let Some(preamble_cache) = saved(&mode, &source).await else {
        panic!("preamble_only wrote a cache")
    };
    assert!(preamble_cache.scanned_through > 0);
    assert!(preamble_cache.blocks().next().is_none(), "the prepass stops before the first block");

    let run = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(run.resumed_from, preamble_cache.scanned_through);
    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    assert_matches_eager(&run.index, &eager, "resumed from a preamble-only cache");
}

/// A second `map_file` over an already-complete cache scans nothing — it
/// reports the frontier it found rather than a resume point — and still hands
/// back the same index, diagnostics included. Diagnostics are the interesting
/// half: they are `#[serde(skip)]`, so an index that came wholly off disk
/// carries none until this recomputes them.
#[tokio::test]
async fn a_complete_cache_is_reported_without_rescanning() {
    let (_dir, dump) = sandboxed();
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let size = source.extent().await.unwrap().exact().unwrap();
    let mode = CacheMode::enabled(cache::colocated_path(&dump));

    let first = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap()
    .index;
    let second = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert_eq!(second.resumed_from, size, "the cache already covered the file");
    assert_eq!(first, second.index);
    assert!(
        !second.index.diagnostics.is_empty(),
        "the TOC-coverage figure is recomputed, not read back from a cache that never stored it"
    );
}

/// A [`ByteRangeSource`] that refuses a read starting at or past `fail_at` — the
/// killed `pgdt parse` these tests cannot produce with a signal. One starting
/// below reads whole, so the scan makes real progress and banks real
/// saves before it dies.
struct FailsPast {
    inner: Arc<dyn ByteRangeSource>,
    fail_at: u64,
}

impl ByteRangeSource for FailsPast {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>,
    > {
        Box::pin(async move {
            if offset >= self.fail_at {
                return Err(pgdt_core::Error::Io(std::io::Error::other("simulated interruption")));
            }
            self.inner.read_range(offset, len).await
        })
    }

    fn extent(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<pgdt_io::Extent>> + Send + '_>,
    > {
        self.inner.extent()
    }
}

/// **The write-per-block claim, and the reason resuming is worth building.**
/// Every completed block is a `CopyEnd` watermark, a resumable point by
/// construction, and the first is banked, the save throttle starting due — an
/// interrupted scan leaves something to resume from and something to report,
/// rather than nothing at all.
///
/// The interruption is cut exactly one byte past the first block's end, with
/// one-byte reads so that boundary is a read boundary: the block's own save has
/// happened, nothing after it has.
#[tokio::test]
async fn an_interrupted_map_file_leaves_a_resumable_cache() {
    let (_dir, dump) = sandboxed();
    let cache_path = cache::colocated_path(&dump);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let size = source.extent().await.unwrap().exact().unwrap();
    let mode = CacheMode::enabled(cache_path.clone());

    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    let first_block_end = eager.blocks().next().expect("the fixture has blocks").address.end_offset;
    assert!(first_block_end < size, "sanity: there is a file left after the first block");

    let dying = FailsPast { inner: Arc::clone(source.source()), fail_at: first_block_end };
    let slow = ReadOptions::default().with_chunk_size(1);
    let err = map_file(
        mode.open_source(source.wrap(|_| Arc::new(dying))).await.unwrap(),
        slow,
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .expect_err("the source dies mid-scan");
    assert!(matches!(err, pgdt_core::Error::Io(_)), "{err:?}");

    let status = pgdt_dump::internal::load(&cache_path, source.dump()).await.unwrap();
    let CacheStatus::Loaded(LoadedCache {
        index, extent: pgdt_io::Extent::Exact(total_size), ..
    }) = status
    else {
        panic!("an interrupted scan must leave an incomplete cache, got {status:?}");
    };
    assert!(!index.is_complete(total_size));
    assert_eq!(total_size, size);
    assert_eq!(index.scanned_through, first_block_end, "banked exactly the block that completed");
    assert_eq!(index.blocks().count(), 1);

    // Finishing it from there agrees with one eager pass, like any other
    // partial cache.
    let run = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(run.resumed_from, first_block_end);
    assert_matches_eager(&run.index, &eager, "resumed from an interrupted scan");
}

/// **A pass resuming past the preamble lexes under the setting the file
/// stated** (`docs/design/decisions.md`, "D176"): over a hand-written
/// `standard_conforming_strings = off` file, whose `'it\'s $$ here'` past its
/// first block opens a dollar-quoted body under `on` and whose run's `'x\'y'`
/// ends its first statement elsewhere, a cold `map_file` — resuming at the
/// prepass's end — and one resumed from a cache banked at the first block's
/// end each build what one eager pass does, the run's two rows included.
#[tokio::test]
async fn a_resumed_pass_lexes_under_the_strings_the_file_stated() {
    let text = "SET standard_conforming_strings = off;\n\
        CREATE TABLE public.a (id integer);\n\
        CREATE TABLE public.b (id integer);\n\
        CREATE TABLE public.c (v text);\n\n\
        COPY public.a (id) FROM stdin;\n1\n\\.\n\n\
        COMMENT ON TABLE public.a IS 'it\\'s $$ here';\n\n\
        COPY public.b (id) FROM stdin;\n2\n\\.\n\n\
        INSERT INTO public.c VALUES ('x\\'y');\n\
        INSERT INTO public.c VALUES ('z');\n";
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("off.sql");
    std::fs::write(&dump, text).unwrap();
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    let rows: Vec<(String, u64)> = eager
        .blocks()
        .map(|block| (block.header.qualified_name(), block.record.row_count))
        .collect();
    let expected = [("public.a", 1), ("public.b", 1), ("public.c", 2)].map(|(t, n)| (t.into(), n));
    assert_eq!(rows, expected, "the eager pass reads the file from its start");
    assert_eq!(eager.standard_strings, StandardStrings::Off);
    let map = |source: OwnedSource, read: ReadOptions| {
        let mode = CacheMode::enabled(cache::colocated_path(&dump));
        async move {
            map_file(
                mode.open_source(source).await.unwrap(),
                read,
                &arranged(1),
                PostgresInvalidValues::Default,
                &StatisticsRequest::DATA,
                &CancellationToken::new(),
            )
            .await
        }
    };

    let cold = map(source.clone(), ReadOptions::default()).await.unwrap();
    assert_matches_eager(&cold.index, &eager, "a cold pass, resumed at the preamble's end");

    std::fs::remove_file(cache::colocated_path(&dump)).unwrap();
    let first_end = eager.blocks().next().unwrap().address.end_offset;
    let dying = source.wrap(|inner| Arc::new(FailsPast { inner, fail_at: first_end }));
    let died = map(dying, ReadOptions::default().with_chunk_size(1)).await;
    assert!(matches!(died, Err(pgdt_core::Error::Io(_))), "{:?}", died.map(|_| ()));
    let mode = CacheMode::enabled(cache::colocated_path(&dump));
    let banked = saved(&mode, &source).await.expect("the dying pass banked a cache");
    assert_eq!(
        (banked.scanned_through, banked.standard_strings),
        (first_end, StandardStrings::Off),
        "banked at the first block's end, with the setting stated there"
    );
    let resumed = map(source.clone(), ReadOptions::default()).await.unwrap();
    assert_eq!(resumed.resumed_from, first_end);
    assert_matches_eager(&resumed.index, &eager, "resumed from an interrupted pass");
}

/// A full scan recovers **every** database's DDL, not just the first's. A
/// query's captures the first (`scan_preamble`'s bounded prepass) and each later
/// one whose first block it passes, and no more while the map is short of EOF;
/// `map_file` reaches the other boundary `dump_metadata_from_spans` may be called at, so
/// `pgdt parse` leaves every database `preamble_complete`.
#[tokio::test]
async fn a_full_scan_recovers_every_databases_ddl() {
    for version in pgdt_fixtures::SAMPLED_VERSIONS {
        let fixture = common::edge_cases_fixture(version, "create");
        let content = std::fs::read_to_string(&fixture).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dump = dir.path().join("multidb.sql");
        std::fs::write(&dump, format!("{content}{}", content.replace("pgdt_fixture", "pgdt_2")))
            .unwrap();
        let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
        let mode = CacheMode::enabled(cache::colocated_path(&dump));

        let index = map_file(
            mode.open_source(source.clone()).await.unwrap(),
            ReadOptions::default(),
            &arranged(1),
            PostgresInvalidValues::Default,
            &StatisticsRequest::DATA,
            &CancellationToken::new(),
        )
        .await
        .unwrap()
        .index;
        let metadata = index.metadata.as_deref().expect("a full scan always has metadata");
        assert_eq!(metadata.databases.len(), 2, "pg_dump {version}");
        for db in &metadata.databases {
            assert!(db.preamble_complete, "pg_dump {version}: {:?}", db.name);
            assert!(!db.tables.is_empty(), "pg_dump {version}: {:?} has DDL", db.name);
        }
    }
}

/// A [`ByteRangeSource`] that trips a cancellation flag once a read starts at
/// or past `trip` — the `SIGINT` these tests cannot deliver,
/// arriving at a file offset instead of at a wall-clock moment. The read
/// itself succeeds, so the scan is stopped by the flag alone and never by an
/// I/O failure.
struct CancelsPast {
    inner: Arc<dyn ByteRangeSource>,
    trip: u64,
    cancel: CancellationToken,
}

impl ByteRangeSource for CancelsPast {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>,
    > {
        if offset >= self.trip {
            self.cancel.cancel();
        }
        self.inner.read_range(offset, len)
    }

    /// The same, of a source whose end a read meets.
    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>,
    > {
        if offset >= self.trip {
            self.cancel.cancel();
        }
        self.inner.read_at_most(offset, len)
    }

    fn extent(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<pgdt_io::Extent>> + Send + '_>,
    > {
        self.inner.extent()
    }

    /// Forwarded so that a scan stating a `Parallelism` through this wrapper
    /// is cut exactly as it would be through the file itself — the default
    /// declines to advise, and a source that declines is never split.
    fn partitions(
        &self,
        range: std::ops::Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> pgdt_io::Partitioning {
        self.inner.partitions(range, chunk, budget)
    }
}

/// A [`ByteRangeSource`] that answers a read `when` picks, by its offset and
/// length, the way a source whose wait is a request answers one: it trips the
/// cancellation and **drops the read**, handing back `Error::ScanCancelled` instead of bytes
/// (`docs/design/decisions.md`, "D26"). [`CancelsPast`] is the other provider
/// at the same offset — flag set, bytes delivered — so a pair of tests over
/// the two says whether the run's shape follows the run or the provider.
struct Drops {
    inner: Arc<dyn ByteRangeSource>,
    when: Box<dyn Fn(u64, usize) -> bool + Send + Sync>,
    /// Whether the read completing the run's reads is dropped too, as a
    /// fetched source's may be ([`ByteRangeSource::complete_reads`]).
    completing: bool,
    /// The end its extent states once it has dropped a read, met by then past
    /// what any read has answered, as a first pass decoding ahead meets it.
    ahead: Option<u64>,
    cancel: CancellationToken,
}

impl Drops {
    /// Every read at or past `trip`.
    fn past(trip: u64, inner: &OwnedSource, cancel: &CancellationToken) -> Self {
        let when = Box::new(move |offset, _| offset >= trip);
        let inner = Arc::clone(inner.source());
        Self { inner, when, completing: false, ahead: None, cancel: cancel.clone() }
    }
}

impl ByteRangeSource for Drops {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>,
    > {
        if (self.when)(offset, len) {
            self.cancel.cancel();
            return Box::pin(std::future::ready(Err(pgdt_core::Error::ScanCancelled {
                scanned_through: offset,
            })));
        }
        self.inner.read_range(offset, len)
    }

    /// The same, of a source whose end a read meets.
    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>,
    > {
        if (self.when)(offset, len) {
            self.cancel.cancel();
            return Box::pin(std::future::ready(Err(pgdt_core::Error::ScanCancelled {
                scanned_through: offset,
            })));
        }
        self.inner.read_at_most(offset, len)
    }

    fn extent(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<pgdt_io::Extent>> + Send + '_>,
    > {
        match self.ahead.filter(|_| self.cancel.is_cancelled()) {
            Some(end) => Box::pin(std::future::ready(Ok(pgdt_io::Extent::Exact(end)))),
            None => self.inner.extent(),
        }
    }

    fn complete_reads(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = pgdt_core::Result<()>> + Send + '_>>
    {
        if self.completing {
            self.cancel.cancel();
            let dropped = pgdt_core::Error::ScanCancelled { scanned_through: 0 };
            return Box::pin(std::future::ready(Err(dropped)));
        }
        self.inner.complete_reads()
    }

    /// Forwarded for the reason [`CancelsPast`] forwards it.
    fn partitions(
        &self,
        range: std::ops::Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> pgdt_io::Partitioning {
        self.inner.partitions(range, chunk, budget)
    }
}

/// **The interrupt guard, reached inside a region the workers were splitting.**
/// A `COPY` block of many pieces is cancelled as its first is read, a
/// region's leader reading the flag before it cuts each, and abandoned
/// partly scanned: nothing about it is banked, the map ends at the
/// last block to have closed, and the scan is a resume point like any other.
///
/// The flag trips on the first read at or past the block's `data_offset`, which
/// is the leader's own first read — so the one piece out, a region being entered
/// one wide (`docs/design/decisions.md`, "D341"), is folded, no
/// other is cut, and the interior is left unfinished by construction rather than by
/// timing.
#[tokio::test]
async fn a_cancelled_parallel_region_banks_nothing_and_stays_resumable() {
    let mut file = b"COPY public.t (a) FROM stdin;\n".to_vec();
    let data_offset = file.len() as u64;
    for i in 0..2000 {
        file.extend_from_slice(format!("{i}\n").as_bytes());
    }
    file.extend_from_slice(b"\\.\n\nSELECT 1;\n");
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql");
    std::fs::write(&dump, &file).unwrap();
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let mode = CacheMode::enabled(cache::colocated_path(&dump));

    let cancel = CancellationToken::new();
    let tripping = CancelsPast {
        inner: Arc::clone(source.source()),
        trip: data_offset,
        cancel: cancel.clone(),
    };
    let options = ReadOptions::default().with_chunk_size(64);

    let run = map_file(
        mode.open_source(source.wrap(|_| Arc::new(tripping))).await.unwrap(),
        options,
        &arranged(4),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &cancel,
    )
    .await
    .unwrap();
    assert_eq!(run.interrupted, Some(StoppedIn::Mapping), "a cancelled region interrupts the scan");
    assert_eq!(run.index.scanned_through, 0, "the abandoned block banks nothing");
    assert_eq!(run.index.blocks().count(), 0);

    // And it resumes into the index one eager pass builds.
    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    let resumed = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(resumed.interrupted.is_none());
    assert_matches_eager(&resumed.index, &eager, "resumed from a cancelled parallel region");
}

/// **An interrupt landing as the leader closes a block ending the file stops
/// nothing**, as at the serial scanner's close
/// (`an_interrupt_at_a_close_ending_the_file_leaves_the_map_whole`): the flag
/// trips on the region's last reads, past its leader's last look at it.
#[tokio::test]
async fn an_interrupt_as_a_region_ends_the_file_leaves_the_map_whole() {
    let mut file = b"COPY public.t (a) FROM stdin;\n".to_vec();
    for i in 0..2000 {
        file.extend_from_slice(format!("{i}\n").as_bytes());
    }
    file.extend_from_slice(b"\\.\n");
    let size = file.len() as u64;
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql");
    std::fs::write(&dump, &file).unwrap();
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let mode = CacheMode::enabled(cache::colocated_path(&dump));
    let cancel = CancellationToken::new();
    let mut opened = mode.open_source(source.clone()).await.unwrap();
    opened.source = opened
        .source
        .wrap(|inner| Arc::new(CancelsPast { inner, trip: size - 64, cancel: cancel.clone() }));
    let run = map_file(
        opened,
        ReadOptions::default().with_chunk_size(64),
        &arranged(4),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &cancel,
    )
    .await
    .unwrap();
    assert!(cancel.is_cancelled(), "sanity");
    assert_eq!(run.interrupted, None);
    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    assert_matches_eager(&run.index, &eager, "the run's map");
    let saved = saved(&mode, &source).await.expect("the run saved its map");
    assert_eq!(saved.scanned_through, size);
}

/// A [`ByteRangeSource`] whose reads fail **out of file order**: each that
/// begins at `fail_at` or past it fails, the one at `fail_at` only once another
/// has. Each failure names its own offset.
struct FailsOutOfOrder {
    inner: Arc<dyn ByteRangeSource>,
    fail_at: u64,
    /// Where each read that failed began, in the order they did.
    failed: tokio::sync::watch::Sender<Vec<u64>>,
}

impl ByteRangeSource for FailsOutOfOrder {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>,
    > {
        Box::pin(async move {
            if offset >= self.fail_at {
                if offset == self.fail_at {
                    let another = |failed: &Vec<u64>| !failed.is_empty();
                    self.failed.subscribe().wait_for(another).await.expect("the source is open");
                }
                self.failed.send_modify(|failed| failed.push(offset));
                return Err(pgdt_core::Error::Io(std::io::Error::other(format!(
                    "read failed at {offset}"
                ))));
            }
            self.inner.read_range(offset, len).await
        })
    }

    fn extent(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<pgdt_io::Extent>> + Send + '_>,
    > {
        self.inner.extent()
    }

    /// Forwarded for the reason [`CancelsPast`] forwards it.
    fn partitions(
        &self,
        range: std::ops::Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> pgdt_io::Partitioning {
        self.inner.partitions(range, chunk, budget)
    }
}

/// **The lowest-offset error is the one a split region raises**
/// (`docs/design/decisions.md`, "D52"): of two pieces of one `COPY` block out at
/// once, the later fails first and the scan names the earlier's failure.
///
/// The first piece is read whole, one alone being out until it is folded
/// ("D341"). The second fails at its second read, the first's last beginning
/// where its first does, and not before the third has failed.
#[tokio::test]
async fn the_lowest_offset_error_is_the_one_a_split_region_raises() {
    const CHUNK: usize = 64;
    let mut file = b"COPY public.t (a) FROM stdin;\n".to_vec();
    let data_offset = file.len() as u64;
    for i in 0..2000 {
        file.extend_from_slice(format!("{i}\n").as_bytes());
    }
    file.extend_from_slice(b"\\.\n\nSELECT 1;\n");
    let size = file.len() as u64;
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql");
    std::fs::write(&dump, &file).unwrap();
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());

    let advice = source.partitions(data_offset..size, CHUNK, u64::MAX);
    let second = advice.piece_end(data_offset, size);
    let third = advice.piece_end(second, size);
    let fail_at = second + CHUNK as u64;
    assert!(fail_at < third && third < size, "sanity: the second piece makes several reads");
    let (failing, source) = source.wrapped(|inner| {
        let failed = tokio::sync::watch::Sender::default();
        FailsOutOfOrder { inner, fail_at, failed }
    });

    let (mode, arrangement) = (CacheMode::DISABLED, arranged(4));
    let (request, cancel) = (StatisticsRequest::DATA, CancellationToken::new());
    let run = map_file(
        mode.open_source(source).await.unwrap(),
        ReadOptions::default().with_chunk_size(CHUNK),
        &arrangement,
        PostgresInvalidValues::Default,
        &request,
        &cancel,
    );
    let run = tokio::time::timeout(std::time::Duration::from_secs(60), run).await;
    let err = run.expect("the third piece is out beside the second").expect_err("both fail");
    let failed = failing.failed.borrow().clone();
    assert!(failed[0] >= third, "a later piece failed first: {failed:?}, the third at {third}");
    assert_eq!(
        err.to_string(),
        format!("io error: read failed at {fail_at}"),
        "the earlier piece's failure is the one raised, however late it arrived"
    );
}

/// **The interrupt guard.** A cancelled scan is not an error and not a lie: it
/// reports `interrupted`, the index it returns stops at the last block or run
/// to have closed, and the cache on disk holds exactly that — every exit holding a
/// watermark saves, so what is on disk is never behind what is in hand. (The
/// one exit that holds none writes nothing at all:
/// `a_dropped_read_inside_the_prepass_banks_and_writes_nothing`.)
///
/// The flag trips one byte past the first block's end, with one-byte reads so
/// that offset is a read boundary: the block's `CopyEnd` has been processed,
/// nothing after it has.
#[tokio::test]
async fn a_cancelled_map_file_reports_it_and_banks_what_it_scanned() {
    let (_dir, dump) = sandboxed();
    let cache_path = cache::colocated_path(&dump);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let size = source.extent().await.unwrap().exact().unwrap();
    let mode = CacheMode::enabled(cache_path.clone());

    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    let first_block_end = eager.blocks().next().expect("the fixture has blocks").address.end_offset;
    assert!(first_block_end < size, "sanity: there is a file left after the first block");

    let cancel = CancellationToken::new();
    let tripping = CancelsPast {
        inner: Arc::clone(source.source()),
        trip: first_block_end,
        cancel: cancel.clone(),
    };
    let options = ReadOptions::default().with_chunk_size(1);

    let run = map_file(
        mode.open_source(source.wrap(|_| Arc::new(tripping))).await.unwrap(),
        options,
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &cancel,
    )
    .await
    .unwrap();
    assert_eq!(run.interrupted, Some(StoppedIn::Mapping), "a cancelled scan says so");
    assert_eq!(run.index.scanned_through, first_block_end, "banked the first block");
    assert!(!run.index.is_complete(size), "and does not claim the whole file");

    let status = pgdt_dump::internal::load(&cache_path, source.dump()).await.unwrap();
    let CacheStatus::Loaded(LoadedCache {
        index, extent: pgdt_io::Extent::Exact(total_size), ..
    }) = status
    else {
        panic!("a cancelled scan must leave an incomplete cache, got {status:?}");
    };
    assert!(!index.is_complete(total_size));
    assert_eq!(index.scanned_through, first_block_end);
    assert_eq!(index.blocks().count(), 1);

    // And it is a resume point like any other.
    let resumed = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(resumed.interrupted.is_none());
    assert_eq!(resumed.resumed_from, first_block_end);
    assert_matches_eager(&resumed.index, &eager, "resumed from a cancelled scan");
}

/// **An interrupt once the source has met its end past what was scanned leaves
/// a cache that is short and not broken**: the source knows its end, the map ends
/// at the last block to have closed, and the save states what is mapped and no
/// length the map does not tile to.
#[tokio::test]
async fn an_interrupt_past_the_end_met_saves_a_map_that_tiles() {
    let (_dir, dump) = sandboxed();
    let mode = CacheMode::enabled(cache::colocated_path(&dump));
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let size = source.extent().await.unwrap().exact().unwrap();
    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();

    let first_block_end = eager.blocks().next().expect("the fixture has blocks").address.end_offset;
    let cancel = CancellationToken::new();
    let open = OpenUntilEnd::over(&dump);
    // Past the read showing that the file goes on, without which no close is banked.
    let trip = first_block_end + 1;
    let dropping = Drops { ahead: Some(size), ..Drops::past(trip, &open, &cancel) };
    let run = map_file(
        mode.open_source(open.wrap(|_| Arc::new(dropping))).await.unwrap(),
        ReadOptions::default().with_chunk_size(1),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &cancel,
    )
    .await
    .unwrap();
    assert_eq!(run.interrupted, Some(StoppedIn::Mapping));

    let status = pgdt_dump::internal::load(mode.path().unwrap(), source.dump()).await.unwrap();
    let CacheStatus::Loaded(LoadedCache { index, extent, .. }) = status else {
        panic!("a cancelled scan must leave an incomplete cache, got {status:?}");
    };
    let mapped = index.scanned_through;
    assert_eq!(mapped, first_block_end);
    assert_eq!(extent, pgdt_io::Extent::Open { at_least: mapped });
    assert_eq!(check_tiling(&index.spans, mapped), []);

    let resumed = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(resumed.resumed_from, mapped);
    assert_matches_eager(&resumed.index, &eager, "resumed past an end met");
}

/// **The same guard, reached through a dropped read.** A source that answers
/// a cancellation by abandoning the request in flight raises it where the
/// polled provider would have delivered the chunk, so the scan hears the
/// interrupt one read earlier and by another route. The run is the same run:
/// it reports `interrupted`, banks the same watermark, leaves the same
/// incomplete cache, and resumes into the eager index — which is what says the
/// shape follows the run and not the provider
/// (`docs/design/decisions.md`, "D26").
#[tokio::test]
async fn a_dropped_read_is_the_same_interrupt_as_the_flag() {
    let (_dir, dump) = sandboxed();
    let cache_path = cache::colocated_path(&dump);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let size = source.extent().await.unwrap().exact().unwrap();
    let mode = CacheMode::enabled(cache_path.clone());

    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    let first_block_end = eager.blocks().next().expect("the fixture has blocks").address.end_offset;

    let cancel = CancellationToken::new();
    let dropping = Drops::past(first_block_end, &source, &cancel);
    let options = ReadOptions::default().with_chunk_size(1);

    let run = map_file(
        mode.open_source(source.wrap(|_| Arc::new(dropping))).await.unwrap(),
        options,
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &cancel,
    )
    .await
    .expect("a dropped read is an interrupted run, not an error");
    assert_eq!(run.interrupted, Some(StoppedIn::Mapping), "a dropped read says so");
    assert_eq!(run.index.scanned_through, first_block_end, "banked the first block");
    assert!(!run.index.is_complete(size), "and does not claim the whole file");

    let status = pgdt_dump::internal::load(&cache_path, source.dump()).await.unwrap();
    let CacheStatus::Loaded(LoadedCache {
        index, extent: pgdt_io::Extent::Exact(total_size), ..
    }) = status
    else {
        panic!("a dropped read must leave an incomplete cache, got {status:?}");
    };
    assert!(!index.is_complete(total_size));
    assert_eq!(index.scanned_through, first_block_end);

    let resumed = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(resumed.interrupted.is_none());
    assert_eq!(resumed.resumed_from, first_block_end);
    assert_matches_eager(&resumed.index, &eager, "resumed from a dropped read");
}

/// **A read dropped inside the preamble prepass banks nothing and writes
/// nothing.** The prepass holds every span aside until it is whole
/// (`docs/design/decisions.md`, "D26"), so the arm that catches its dropped
/// read has an index describing zero bytes in hand; saving that would leave a
/// cache claiming a size the file had at that instant, which a resume against
/// a file still being written then refuses outright. The counterpart is
/// `a_scan_cancelled_before_it_starts_maps_only_the_preamble`, where the
/// prepass *completed* and the cache it wrote is a real resume point — the
/// difference being whether there was anything to bank, not which provider
/// raised the interrupt.
#[tokio::test]
async fn a_dropped_read_inside_the_prepass_banks_and_writes_nothing() {
    let (_dir, dump) = sandboxed();
    let cache_path = cache::colocated_path(&dump);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let mode = CacheMode::enabled(cache_path.clone());
    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();

    // Every read of the run drops, so the first one the prepass makes is the
    // interrupt: the token is the run's, announced past the open.
    let cancel = CancellationToken::new();
    let mut opened = mode.open_source(source.clone()).await.unwrap();
    opened.source = opened.source.wrap(|_| Arc::new(Drops::past(0, &source, &cancel)));

    let run = map_file(
        opened,
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &cancel,
    )
    .await
    .expect("a dropped read is an interrupted run, not an error");
    assert_eq!(run.interrupted, Some(StoppedIn::Mapping), "a dropped prepass read says so");
    assert_eq!(run.index.scanned_through, 0, "nothing was banked");
    assert!(run.index.metadata.is_none(), "and no half-read preamble came back");
    assert!(!cache_path.exists(), "with nothing to bank, no cache is written at all");

    // And the next run is a cold scan, not a resume onto an empty prefix.
    let resumed = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(resumed.interrupted.is_none());
    assert_eq!(resumed.resumed_from, 0);
    assert_matches_eager(&resumed.index, &eager, "scanned cold after a dropped prepass read");
}

/// **A read dropped inside the back-fill is the back-fill's own interrupt.**
/// The counts a polled stop reports are reported here too, which is what keeps
/// `pgdt parse`'s interrupt sentences apart: the map is whole and the
/// re-read is partial, not the other way round.
#[tokio::test]
async fn a_dropped_read_inside_the_backfill_reports_the_backfills_counts() {
    let (_dir, dump) = sandboxed();
    let cache_path = cache::colocated_path(&dump);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let mode = CacheMode::enabled(cache_path.clone());
    let bare = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let blocks = bare.index.blocks().count();
    let second = bare.index.blocks().nth(1).unwrap().address.data_offset;

    let cancel = CancellationToken::new();
    let dropping = Drops::past(second, &source, &cancel);
    let options = ReadOptions::default().with_chunk_size(1);
    let run = map_file(
        mode.open_source(source.wrap(|_| Arc::new(dropping))).await.unwrap(),
        options,
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &cancel,
    )
    .await
    .expect("a dropped read is an interrupted run, not an error");
    assert_eq!(run.interrupted, Some(StoppedIn::Backfill), "a cancelled back-fill says so");
    assert_eq!((run.lacking_statistics, run.backfilled), (blocks, 1));
}

/// A dump of two tables, each one's DDL ahead of its rows, the second's
/// ending the file: a `COPY` block's `\.` or an `INSERT` run's last statement,
/// as `rows` writes them, which no `pg_dump` trailer follows.
fn ending_in_data(rows: fn(&str) -> String) -> Vec<u8> {
    let table = |name| format!("CREATE TABLE public.{name} (a integer);\n\n{}", rows(name));
    format!("{}\n{}", table("t"), table("u")).into_bytes()
}

/// `name`'s rows as a `COPY` block.
fn copied(name: &str) -> String {
    format!("COPY public.{name} (a) FROM stdin;\n1\n2\n\\.\n")
}

/// `name`'s rows as an `INSERT` run.
fn inserted(name: &str) -> String {
    (1..=2).map(|row| format!("INSERT INTO public.{name} VALUES ({row});\n")).collect()
}

/// One way of reading a dump [`ending_in_data`].
struct EndsInData {
    label: String,
    dump: PathBuf,
    open: fn(&Path) -> OwnedSource,
    read: ReadOptions,
}

/// Each dump [`ending_in_data`], by what ends it, as a file whose length its
/// source states and as one whose end a read meets, in chunks ending at the
/// file's end, one past every byte and one of an eighth of it, and elsewhere.
fn dumps_ending_in_data(dir: &Path) -> Vec<EndsInData> {
    let told = |path: &Path| OwnedSource::from(LocalFileSource::open(path).unwrap());
    let met = |path: &Path| OpenUntilEnd::over(path);
    let mut out = Vec::new();
    for (ending, rows) in [("block", copied as fn(&str) -> String), ("run", inserted)] {
        let mut file = ending_in_data(rows);
        // Spaces inside its first statement, so an eighth of it is whole.
        let short = file.len().next_multiple_of(8) - file.len();
        file.splice(6..6, std::iter::repeat_n(b' ', short));
        let dump = dir.join(format!("{ending}.sql"));
        std::fs::write(&dump, &file).unwrap();
        for (end, open) in [("told", told as fn(&Path) -> OwnedSource), ("met", met)] {
            for chunk in [1, 7, file.len() / 8] {
                let label = format!("a {ending}, the end {end}, chunk {chunk}");
                let read = ReadOptions::default().with_chunk_size(chunk);
                out.push(EndsInData { label, dump: dump.clone(), open, read });
            }
        }
    }
    out
}

/// **An interrupt as a block or run ending the file closes stops nothing**:
/// what is left is the end-of-file path, which attaches the text of the spans
/// past the preamble and finishes the watch, so the run ends with the map
/// whole, in hand and in the cache, whatever the mode. The flag trips on the
/// read delivering the file's last byte, of a file whose length is known: of
/// one whose is not, nothing says the close ends it, and the run stops at the
/// close before.
#[tokio::test]
async fn an_interrupt_at_a_close_ending_the_file_leaves_the_map_whole() {
    let dir = tempfile::tempdir().unwrap();
    for EndsInData { label, dump, open, read } in dumps_ending_in_data(dir.path()) {
        let plain = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
        if open(&dump).extent().await.unwrap().exact().is_none() {
            continue;
        }
        let eager = build_index(&plain, &ScanOptions::default()).await.unwrap();
        let size = eager.scanned_through;
        for invalid in [PostgresInvalidValues::Default, PostgresInvalidValues::Strict] {
            let label = format!("{label}, {invalid}");
            let mode = CacheMode::enabled(cache::colocated_path(&dump));
            remove_cache(mode.path().unwrap());
            let cancel = CancellationToken::new();
            let mut opened = mode.open_source(open(&dump)).await.unwrap();
            let trip = size - read.chunk() as u64;
            opened.source = opened
                .source
                .wrap(|inner| Arc::new(CancelsPast { inner, trip, cancel: cancel.clone() }));
            let run =
                map_file(opened, read, &arranged(1), invalid, &StatisticsRequest::DATA, &cancel)
                    .await
                    .unwrap();
            assert!(cancel.is_cancelled(), "{label}: sanity");
            assert_eq!(run.interrupted, None, "{label}");
            let saved = saved(&mode, &plain).await.expect("the run saved its map");
            for index in [&run.index, &saved] {
                assert_eq!(index.spans.len(), eager.spans.len(), "{label}");
                assert_eq!(index.scanned_through, size, "{label}");
                for (span, eager) in index.spans.iter().zip(&eager.spans) {
                    assert_eq!(span.text, eager.text, "{label}");
                }
                assert!(index.blocks().all(|block| {
                    invalid != PostgresInvalidValues::Strict || block.record.checked_in_full
                }));
            }
        }
    }
}

/// **A query settled by the block or run ending the file saves the map that
/// a pass reaching the end saves**, the text of every span in it.
#[tokio::test]
async fn a_query_settled_at_the_file_s_end_saves_every_span_s_text() {
    let dir = tempfile::tempdir().unwrap();
    for EndsInData { label, dump, open, read } in dumps_ending_in_data(dir.path()) {
        let plain = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
        let eager = build_index(&plain, &ScanOptions::default()).await.unwrap();
        let mode = CacheMode::enabled(cache::colocated_path(&dump));
        remove_cache(mode.path().unwrap());
        let scan = ScanOptions { read, ..ScanOptions::default() };
        let cold = Cold { cache: mode.clone(), scan, ..Cold::default() };
        let stream = cold.stream(open(&dump), "public.u", QueryOptions::default()).await;
        let mut stream = stream.unwrap().unwrap();
        let mut rows = 0;
        while let Some(batch) = stream.next().await {
            rows += batch.unwrap().num_rows();
        }
        assert_eq!(rows, 2, "{label}");
        let saved = saved(&mode, &plain).await.expect("the query saved its map");
        assert_eq!(saved.scanned_through, eager.scanned_through, "{label}");
        assert_eq!(saved.spans, eager.spans, "{label}");
    }
}

/// **A query settled where a chunk ends short of the file's end stops
/// there**, a source not saying where it ends included, whose next read is
/// what shows that the file goes on.
#[tokio::test]
async fn a_query_settled_at_a_chunk_s_end_stops_there() {
    let dir = tempfile::tempdir().unwrap();
    for EndsInData { label, dump, open, read } in dumps_ending_in_data(dir.path()) {
        let plain = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
        let eager = build_index(&plain, &ScanOptions::default()).await.unwrap();
        let end = eager.blocks().next().unwrap().address.end_offset;
        let mode = CacheMode::enabled(cache::colocated_path(&dump));
        // The chunk of its own that ends where the first block does.
        for read in [read, read.with_chunk_size(end as usize)] {
            remove_cache(mode.path().unwrap());
            let scan = ScanOptions { read, ..ScanOptions::default() };
            let cold = Cold { cache: mode.clone(), scan, ..Cold::default() };
            let stream = cold.stream(open(&dump), "public.t", QueryOptions::default()).await;
            assert!(stream.unwrap().is_some(), "{label}");
            let saved = saved(&mode, &plain).await.expect("the query saved its map");
            assert_eq!(saved.scanned_through, end, "{label}, {read:?}");
        }
    }
}

/// **A read dropped past a close ending the file leaves the map at the close
/// before it**, whether attaching the spans' text or completing the run's
/// reads: a map reaching the end is complete to every later run, which would
/// attach no text and compare no check. The resumed run finishes it.
#[tokio::test]
async fn a_read_dropped_past_a_close_ending_the_file_leaves_the_map_short_of_it() {
    let dir = tempfile::tempdir().unwrap();
    for EndsInData { label, dump, open, read } in dumps_ending_in_data(dir.path()) {
        let plain = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
        let eager = build_index(&plain, &ScanOptions::default()).await.unwrap();
        let size = eager.scanned_through;
        let first = eager.blocks().next().unwrap().address.end_offset;
        for completing in [false, true] {
            let label = format!("{label}, completing {completing}");
            let mode = CacheMode::enabled(cache::colocated_path(&dump));
            remove_cache(mode.path().unwrap());
            let cancel = CancellationToken::new();
            let at_end = std::sync::atomic::AtomicBool::new(false);
            // The text's reads go back to the file's start, as in
            // `a_read_dropped_attaching_the_text_leaves_the_map_at_its_last_block`.
            let when = Box::new(move |offset, len| {
                use std::sync::atomic::Ordering::Relaxed;
                at_end.fetch_or(offset + len as u64 >= size, Relaxed) && offset == 0 && !completing
            });
            let mut opened = mode.open_source(open(&dump)).await.unwrap();
            opened.source = opened.source.wrap(|inner| {
                Arc::new(Drops { inner, when, completing, ahead: None, cancel: cancel.clone() })
            });
            let run = map_file(
                opened,
                read,
                &arranged(1),
                PostgresInvalidValues::Default,
                &StatisticsRequest::DATA,
                &cancel,
            )
            .await
            .expect("a dropped read is an interrupted run, not an error");
            assert_eq!(run.interrupted, Some(StoppedIn::Mapping), "{label}");
            let saved = saved(&mode, &plain).await.expect("the interrupt banked the map");
            for index in [&run.index, &saved] {
                assert_eq!(index.scanned_through, first, "{label}");
                assert_eq!(index.blocks().count(), 1, "{label}");
                assert_eq!(check_tiling(&index.spans, size), vec![], "{label}");
            }

            let resumed = map_file(
                mode.open_source(open(&dump)).await.unwrap(),
                read,
                &arranged(1),
                PostgresInvalidValues::Default,
                &StatisticsRequest::DATA,
                &CancellationToken::new(),
            )
            .await
            .unwrap();
            assert_eq!(resumed.resumed_from, first, "{label}");
            assert_matches_eager(&resumed.index, &eager, &label);
        }
    }
}

/// **An interrupted back-fill banks the blocks it re-read and resumes into
/// the rest.** A map holding no statistics is asked for them, and the flag
/// trips on the first read of the second block's data — one-byte reads again,
/// so the first block has closed and been banked, the throttle starting due.
/// The cache is complete and holds the first block's statistics alone; a
/// second run re-reads only the blocks still lacking them, into the map one
/// gathering pass builds.
#[tokio::test]
async fn an_interrupted_backfill_banks_the_blocks_it_reread() {
    let (_dir, dump) = sandboxed();
    let cache_path = cache::colocated_path(&dump);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let mode = CacheMode::enabled(cache_path.clone());
    let bare = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let blocks = bare.index.blocks().count();
    assert!(blocks > 2, "sanity: blocks are left after the second");
    let second = bare.index.blocks().nth(1).unwrap().address.data_offset;

    let cancel = CancellationToken::new();
    let tripping =
        CancelsPast { inner: Arc::clone(source.source()), trip: second, cancel: cancel.clone() };
    let options = ReadOptions::default().with_chunk_size(1);
    let run = map_file(
        mode.open_source(source.wrap(|_| Arc::new(tripping))).await.unwrap(),
        options,
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &cancel,
    )
    .await
    .unwrap();
    assert_eq!(run.interrupted, Some(StoppedIn::Backfill), "a cancelled back-fill says so");
    assert_eq!((run.lacking_statistics, run.backfilled), (blocks, 1));

    let status = pgdt_dump::internal::load(&cache_path, source.dump()).await.unwrap();
    let CacheStatus::Loaded(LoadedCache {
        index, extent: pgdt_io::Extent::Exact(total_size), ..
    }) = status
    else {
        panic!("a back-fill leaves the map complete, got {status:?}");
    };
    assert!(index.is_complete(total_size));
    let gathered: Vec<bool> = index.blocks().map(|b| b.record.statistics.is_some()).collect();
    assert_eq!(gathered.iter().filter(|g| **g).count(), 1, "{gathered:?}");
    assert!(gathered[0], "the first block is the one banked: {gathered:?}");

    let resumed = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(resumed.interrupted.is_none());
    assert_eq!((resumed.lacking_statistics, resumed.backfilled), (blocks - 1, blocks - 1));
    let straight = map_file(
        CacheMode::DISABLED.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(resumed.index.spans, straight.index.spans);
}

/// A flag set before the scan starts stops it at the first thing it can stop
/// at, and still writes the cache — the degenerate case of the rule above, and
/// the one that would otherwise return an index claiming to describe a file it
/// never opened.
///
/// What it *does* claim is the preamble. `scan_preamble` ignores the token
/// deliberately (`docs/design/decisions.md`, "D26"): a stop inside it could
/// not be told from reaching the first `COPY` header, so a truncated preamble
/// would be cached as a complete one. It polls no flag and runs before `map_forward`'s
/// first check, and it banks its result — so even the most immediate *polled*
/// interrupt leaves a cache whose columns resolve rather than one that reports
/// `not declared` for all of them. It is not uncancellable: the cancellation
/// is announced to the source, so a read in flight can be dropped inside it
/// (`a_dropped_read_inside_the_prepass_banks_and_writes_nothing`).
#[tokio::test]
async fn a_scan_cancelled_before_it_starts_maps_only_the_preamble() {
    let (_dir, dump) = sandboxed();
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let mode = CacheMode::enabled(cache::colocated_path(&dump));

    let run = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &already_cancelled(),
    )
    .await
    .unwrap();

    assert_eq!(run.interrupted, Some(StoppedIn::Mapping));
    assert_eq!(run.resumed_from, 0, "the prepass is this run's work, not a resume point");
    assert!(run.index.blocks().next().is_none(), "no block was mapped");
    assert!(run.index.scanned_through > 0, "the preamble was read");
    let metadata = run.index.metadata.as_deref().expect("the preamble prepass banked its DDL");
    assert!(metadata.databases.first().unwrap().preamble_complete);

    // On disk, and resumable from where the prepass stopped.
    let Some(reloaded) = saved(&mode, &source).await else { panic!("the prepass wrote a cache") };
    assert_eq!(reloaded.scanned_through, run.index.scanned_through);
    assert_eq!(reloaded.metadata, run.index.metadata);
}

/// Two copies of `edge_cases/create.sql` concatenated, the second's database
/// renamed. A `pg_dumpall` and a bare `cat a.sql b.sql` are different shapes
/// (I9) and no fixture on disk is the second one, so it stays beside
/// the real dump rather than being replaced by it. The name is deliberately
/// not `pgdt_fixture_2`, which the synthetic multi-database helpers elsewhere
/// in the suite use: with both constructions in one file, a failure naming
/// `pgdt_fixture_2` would not say which it came from.
fn multidb(version: u32) -> (tempfile::TempDir, PathBuf) {
    let fixture = common::edge_cases_fixture(version, "create");
    let content = std::fs::read_to_string(&fixture).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("multidb.sql");
    std::fs::write(&dump, format!("{content}{}", content.replace("pgdt_fixture", "pgdt_2")))
        .unwrap();
    (dir, dump)
}

/// Every banked block's columns, resolved the way `pgdt info` resolves them:
/// against the index's own metadata, with no census (a partial index may not
/// believe one — `DumpIndex::is_complete`).
fn outcomes(index: &DumpIndex) -> Vec<(String, Vec<ColumnResolution>)> {
    let metadata = index.metadata.as_deref();
    index
        .blocks_with_database()
        .map(|(database, b)| {
            let schema = resolve_columns(
                &b.header.qualified_name(),
                &b.header.columns,
                metadata,
                database,
                SchemaMode::Typed,
                &[],
            );
            (
                b.header.qualified_name(),
                schema.columns().iter().map(|c| c.resolution().clone()).collect(),
            )
        })
        .collect()
}

/// **What the preamble prepass buys an interrupted `parse`.** Without it, a
/// cache with no `DumpMetadata` would leave `resolve_columns` answering
/// `NotDeclared` — "the dump never explained this column", final — for every
/// column of every block it had just banked, with the `CREATE TABLE` sitting
/// in the same cache's spans. The preamble prepass is what makes those blocks
/// genuinely *typed* rather than merely labelled with better advice.
#[tokio::test]
async fn an_interrupted_scans_banked_blocks_resolve_against_real_ddl() {
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql");
    std::fs::copy(common::edge_cases_fixture(16, "default"), &dump).unwrap();
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let mode = CacheMode::enabled(cache::colocated_path(&dump));

    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    let trip = eager.blocks().nth(1).expect("the fixture has two blocks").address.end_offset;

    let cancel = CancellationToken::new();
    let tripping = CancelsPast { inner: Arc::clone(source.source()), trip, cancel: cancel.clone() };
    let options = ReadOptions::default().with_chunk_size(1);
    let run = map_file(
        mode.open_source(source.wrap(|_| Arc::new(tripping))).await.unwrap(),
        options,
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &cancel,
    )
    .await
    .unwrap();

    assert_eq!(run.interrupted, Some(StoppedIn::Mapping));
    assert!(!run.index.is_complete(source.extent().await.unwrap().exact().unwrap()));
    let checked = outcomes(&run.index);
    assert!(!checked.is_empty(), "the scan banked blocks with column lists to check");
    for (table, columns) in &checked {
        assert!(
            !columns.contains(&ColumnResolution::NotDeclared)
                && !columns.contains(&ColumnResolution::MetadataNotScanned),
            "{table}: {columns:?}"
        );
    }
}

/// **The recurring boundary, which a prepass alone does not reach.** I1 lets
/// `dump_metadata_from_spans` be called at each database's first `COPY` block
/// as well as at EOF, and the second kind of point recurs once per `\connect`.
/// Without it a `parse` interrupted inside database 2 holds DDL for database 1
/// alone — having read database 2's entire preamble on the way past — and
/// every one of database 2's banked blocks reports `MetadataNotScanned`.
///
/// `dump` must hold at least two `COPY`-carrying databases, `second` naming
/// the later one; the scan is cut at the end of that database's first block,
/// so the boundary has been crossed exactly twice when the cache is banked.
///
/// **The flag trips on the read delivering that block's terminating LF**, one
/// byte before its end: the block's own close is then the check point that
/// hears it (`docs/design/decisions.md`, "D63").
async fn assert_an_interrupt_inside(dump: &Path, second: &str, label: &str) {
    let source = OwnedSource::from(LocalFileSource::open(dump).unwrap());
    let mode = CacheMode::enabled(cache::colocated_path(dump));

    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    let end = eager
        .blocks_with_database()
        .find(|(database, _)| *database == Some(second))
        .unwrap_or_else(|| panic!("{label}: {second} has blocks"))
        .1
        .address
        .end_offset;

    let cancel = CancellationToken::new();
    let tripping =
        CancelsPast { inner: Arc::clone(source.source()), trip: end - 1, cancel: cancel.clone() };
    let options = ReadOptions::default().with_chunk_size(1);
    let run = map_file(
        mode.open_source(source.wrap(|_| Arc::new(tripping))).await.unwrap(),
        options,
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &cancel,
    )
    .await
    .unwrap();
    assert_eq!(run.interrupted, Some(StoppedIn::Mapping), "{label}");
    assert_eq!(run.index.scanned_through, end, "{label}: the interrupt banked its own block");

    // Every database that banked a block has that database's own DDL — not
    // merely *some* DDL, which is what an index carrying only database 1's
    // would also satisfy. A segment with no blocks (`template1`, and
    // `postgres` past the stopping point) is not this test's subject: it has
    // no rows to type.
    let banked: std::collections::BTreeSet<String> = run
        .index
        .blocks_with_database()
        .filter_map(|(database, _)| database.map(str::to_owned))
        .collect();
    assert!(banked.contains(second), "{label}: the scan banked a {second} block");
    let metadata = run.index.metadata.as_deref().unwrap_or_else(|| panic!("{label}: metadata"));
    for name in &banked {
        let db = metadata
            .databases
            .iter()
            .find(|d| d.name.as_deref() == Some(name.as_str()))
            .unwrap_or_else(|| panic!("{label}: {name} has an entry in {metadata:?}"));
        assert!(db.preamble_complete, "{label}: {name}");
        assert!(!db.tables.is_empty(), "{label}: {name} has DDL");
    }

    for (table, columns) in outcomes(&run.index) {
        assert!(
            !columns.contains(&ColumnResolution::MetadataNotScanned),
            "{label}: {table}: {columns:?}"
        );
    }

    // And finishing it is still span for span what one eager pass gives.
    let resumed = map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_matches_eager(&resumed.index, &eager, &format!("{label}: resumed"));
}

/// The boundary against a file `pg_dump` actually wrote. `edge_cases/dumpall`
/// carries `COPY` blocks in two consecutive segments — `pgdt_fixture` and
/// `pgdt_tenant`, in that order by I30 — and `pgdt_tenant.public.widgets`
/// repeats the earlier database's table name with a different type on every
/// column, so an index that resolved these blocks against `pgdt_fixture`'s DDL
/// would answer wrongly rather than merely fall silent.
#[tokio::test]
async fn an_interrupt_inside_a_later_database_types_the_segments_it_finished() {
    for version in pgdt_fixtures::SAMPLED_VERSIONS {
        // Copied out of `fixtures/`, since the run writes a colocated cache.
        let fixture = common::edge_cases_fixture(version, "dumpall");
        let dir = tempfile::tempdir().unwrap();
        let dump = dir.path().join("dumpall.sql");
        std::fs::copy(&fixture, &dump).unwrap();
        assert_an_interrupt_inside(&dump, "pgdt_tenant", &format!("pg_dump {version} dumpall"))
            .await;
    }
}

/// **Resolution keys by database, and the fixture can now show it.**
/// `edge_cases/dumpall` holds `public.widgets` in *both* data-carrying
/// databases with a different type on every column, so the same qualified name
/// must answer differently depending on which segment the block came from. A
/// resolver that reached for the first database's DDL — or for whichever entry
/// happened to be last — fails here rather than passing quietly; on a file
/// whose segments share a schema it could not be caught at all.
#[tokio::test]
async fn one_table_name_in_two_databases_resolves_to_each_databases_own_types() {
    for version in pgdt_fixtures::SAMPLED_VERSIONS {
        let dump = common::edge_cases_fixture(version, "dumpall");
        let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
        let index = map_file(
            CacheMode::DISABLED.open_source(source.clone()).await.unwrap(),
            ReadOptions::default(),
            &arranged(1),
            PostgresInvalidValues::Default,
            &StatisticsRequest::DATA,
            &CancellationToken::new(),
        )
        .await
        .unwrap()
        .index;

        let types_of = |database: &str| {
            let (_, block) = index
                .blocks_with_database()
                .find(|(held, b)| {
                    *held == Some(database) && b.header.qualified_name() == "public.widgets"
                })
                .unwrap_or_else(|| panic!("pg_dump {version}: {database} has a widgets block"));
            let schema = resolve_columns(
                &block.header.qualified_name(),
                &block.header.columns,
                index.metadata.as_deref(),
                Some(database),
                SchemaMode::Typed,
                &[],
            );
            assert!(
                schema.columns().iter().all(|c| *c.resolution() == ColumnResolution::Mapped),
                "pg_dump {version}: {database}: {:?}",
                schema.columns()
            );
            schema.schema().fields().iter().map(|f| f.data_type().clone()).collect::<Vec<_>>()
        };

        assert_eq!(
            types_of("pgdt_fixture"),
            vec![
                DataType::Int32,
                DataType::Utf8View,
                DataType::Utf8View,
                DataType::Boolean,
                DataType::Timestamp(TimeUnit::Microsecond, Some("UTC".into())),
            ],
            "pg_dump {version}"
        );
        assert_eq!(
            types_of("pgdt_tenant"),
            vec![
                DataType::Int64,
                DataType::FixedSizeBinary(16),
                DataType::Binary,
                DataType::Int16,
                DataType::Date32,
            ],
            "pg_dump {version}"
        );
    }
}

/// The same boundary in a *concatenated* file, which I9 makes a different
/// shape from a `pg_dumpall` — two whole dumps, each with its own header and
/// trailer, rather than one cluster's segments. Nothing else covers it.
#[tokio::test]
async fn an_interrupt_inside_a_later_database_of_a_concatenated_file_types_what_it_finished() {
    for version in pgdt_fixtures::SAMPLED_VERSIONS {
        let (_dir, dump) = multidb(version);
        assert_an_interrupt_inside(&dump, "pgdt_2", &format!("pg_dump {version} concatenated"))
            .await;
    }
}
