//! **The back-fill takes an `INSERT` run as it takes a block**: re-read from
//! its first statement, a run gathers what a request asks of it, is checked
//! by a strict parse and fails at a field PostgreSQL refuses, as a gathering
//! parse mapping it does (`docs/design/decisions.md`, "D182", "D183"), and,
//! re-read at a finer size than it was placed at, places its checkpoints
//! anew ("D181"); a default parse fails at a run's field an ignoring parse
//! recorded; and a run no longer reading as its record says is refused.

use std::path::Path;
use std::sync::Arc;

use pgdt_core::Error;
use pgdt_dump::cache::CacheMode;
use pgdt_dump::internal::with_checkpoint_spacing;
use pgdt_dump::{ReadOptions, ScanOptions};
use pgdt_fixtures::{INSERT_FLAG_SETS, VERSIONS, arranged, backfill_block, build_index, fixture};
use pgdt_io::{ByteRangeSource, LocalFileSource};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::{
    RowGroupSize, StatisticsRequest, StatisticsSelection, StatisticsSizing,
};
use pgdt_model::{Block, DumpIndex, PostgresInvalidValues};
use tokio_util::sync::CancellationToken;

/// Map `path` under `request` and `invalid`, read with `read`, serially,
/// into the cache at `cache` where one is named, resuming from what it
/// holds.
async fn mapped(
    path: &Path,
    cache: Option<&Path>,
    read: ReadOptions,
    request: &StatisticsRequest,
    invalid: PostgresInvalidValues,
) -> pgdt_core::Result<DumpIndex> {
    let local_file = LocalFileSource::open(path).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let mode = cache.map_or(CacheMode::DISABLED, |cache| CacheMode::enabled(cache.to_path_buf()));
    let opened = mode.open_source(source, &holdings).await?;
    let (arrangement, token) = (arranged(1), CancellationToken::new());
    let run = map_file(opened, read, &arrangement, invalid, request, &token).await?;
    Ok(run.index)
}

/// Every table at the data level, gathered at `size`.
fn stated(size: u64) -> StatisticsRequest {
    StatisticsRequest {
        selection: StatisticsSelection::DATA,
        sizing: StatisticsSizing::Stated(RowGroupSize::new(size).unwrap()),
    }
}

/// The runs `index` holds, in file order.
fn runs(index: &DumpIndex) -> Vec<&Block> {
    index.blocks().filter(|block| block.syntax.is_insert()).collect()
}

/// `text`, written into `dir` as `name`.
fn written(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

/// **Each `edge_cases` run back-filled records what a gathering parse mapping it
/// does**: mapped at the metadata level, or gathered at the default size,
/// under a spacing narrower than most fixture runs, and back-filled at a
/// size finer than either placed its checkpoints at, every run's record is
/// the gathering parse's, its checkpoints included.
#[tokio::test]
async fn every_fixture_run_back_filled_records_what_a_gathering_parse_does() {
    let dir = tempfile::tempdir().unwrap();
    let read = with_checkpoint_spacing(ReadOptions::default(), 256);
    let ignore = PostgresInvalidValues::Ignore;
    let (fine, firsts) = (stated(32), [StatisticsRequest::METADATA, StatisticsRequest::DATA]);
    let (mut compared, mut placed_anew) = (0, 0);
    for version in VERSIONS {
        for set in INSERT_FLAG_SETS {
            let dump = fixture(version, "edge_cases", set);
            let gathered = mapped(&dump, None, read, &fine, ignore).await.unwrap();
            for (n, first) in firsts.iter().enumerate() {
                let cache = dir.path().join(format!("{version}-{set}-{n}.pgdt"));
                let before = mapped(&dump, Some(&cache), read, first, ignore).await.unwrap();
                let after = mapped(&dump, Some(&cache), read, &fine, ignore).await.unwrap();
                let shown = format!("{}, first {n}", dump.display());
                let (before, after, gathered) = (runs(&before), runs(&after), runs(&gathered));
                assert_eq!(after.len(), gathered.len(), "{shown}");
                for ((before, after), gathered) in before.iter().zip(&after).zip(&gathered) {
                    let table = &gathered.header.table;
                    assert_eq!(after.record, gathered.record, "{shown}: {table}");
                    let (was, is) =
                        (before.record.checkpoints.len(), after.record.checkpoints.len());
                    placed_anew += usize::from(was < is);
                    compared += 1;
                }
            }
        }
    }
    assert!(compared > 100, "{compared} runs compared");
    assert!(placed_anew > 10, "{placed_anew} runs placed anew");
}

/// A dump declaring `public.t (a integer)` and one run of it, `value` its
/// second row's.
fn refusing(value: &str) -> String {
    format!(
        "CREATE TABLE public.t (\n    a integer\n);\n\n\
         INSERT INTO public.t VALUES (1);\nINSERT INTO public.t VALUES ({value});\n"
    )
}

/// **A back-fill re-reading a run fails at a field its type refuses as the
/// pass mapping it does**, named by its statement's `;` line, under a
/// default parse keying the column and a strict one; and a default parse
/// over a cache an ignoring parse recorded the field in fails reading
/// nothing, naming it as the read did.
#[tokio::test]
async fn a_back_filled_run_fails_at_a_field_its_type_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let text = refusing("'x'");
    let path = written(dir.path(), "refused.sql", &text);
    let read = ReadOptions::default();
    let (default, data) = (PostgresInvalidValues::Default, &StatisticsRequest::DATA);
    let direct = mapped(&path, None, read, data, default).await.unwrap_err();
    assert!(matches!(direct, Error::InsertFieldRefused { line: 6, tuple: 1, .. }), "{direct}");
    for (n, invalid) in [default, PostgresInvalidValues::Strict].into_iter().enumerate() {
        let cache = dir.path().join(format!("metadata-{n}.pgdt"));
        let metadata = &StatisticsRequest::METADATA;
        mapped(&path, Some(&cache), read, metadata, default).await.unwrap();
        let error = mapped(&path, Some(&cache), read, data, invalid).await.unwrap_err();
        assert_eq!(error.to_string(), direct.to_string(), "{invalid:?}");
    }

    let cache = dir.path().join("ignored.pgdt");
    let ignore = PostgresInvalidValues::Ignore;
    mapped(&path, Some(&cache), read, data, ignore).await.unwrap();
    let error = mapped(&path, Some(&cache), read, data, default).await.unwrap_err();
    let Error::FieldRefusedRecorded { refused, .. } = &error else { panic!("{error}") };
    assert_eq!(refused.to_string(), direct.to_string());
}

/// **A run a read could contradict, back-filled, keeps what a gathering
/// parse keeps of it**: the fields an ignoring parse went past, but its
/// shortfall's statement's, and nothing else.
#[tokio::test]
async fn a_back_filled_run_keeping_nothing_records_the_fields_it_went_past() {
    let dir = tempfile::tempdir().unwrap();
    let text = "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
                INSERT INTO public.t VALUES ('y', 'a') RETURNING a;\n\
                INSERT INTO public.t VALUES ('w', 'b');\n\
                INSERT INTO public.t VALUES ('x', 'c');\n";
    let path = written(dir.path(), "short.sql", text);
    let (read, ignore) = (ReadOptions::default(), PostgresInvalidValues::Ignore);
    let data = &StatisticsRequest::DATA;
    let gathered = mapped(&path, None, read, data, ignore).await.unwrap();
    let cache = dir.path().join("short.pgdt");
    let metadata = &StatisticsRequest::METADATA;
    mapped(&path, Some(&cache), read, metadata, ignore).await.unwrap();
    let after = mapped(&path, Some(&cache), read, data, ignore).await.unwrap();
    let (after, gathered) = (&runs(&after)[0].record, &runs(&gathered)[0].record);
    assert!(after.unread_statement.is_some() && after.statistics.is_none());
    let recorded = after.ignored_refusals.as_deref().expect("the fields gone past");
    assert_eq!(recorded.columns[0].count, 2, "'w' and 'x', never 'y'");
    assert_eq!(after, gathered);
}

/// **A run no longer reading as its record says is refused**, naming no
/// cache, rather than given statistics describing other bytes: one more
/// tuple in its last statement, its end moved, and its first statement
/// elsewhere.
#[tokio::test]
async fn a_run_that_moved_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = written(dir.path(), "run.sql", &refusing("2"));
    let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(&path).unwrap());
    let index = build_index(source.as_ref(), &ScanOptions::default()).await.unwrap();
    let run = runs(&index)[0].clone();
    let metadata = index.metadata.as_ref();
    let (read, data) = (ReadOptions::default(), &StatisticsRequest::DATA);
    let default = PostgresInvalidValues::Default;
    let arrangement = arranged(1);
    let mut reread = run.clone();
    let read_back =
        backfill_block(&source, read, &arrangement, default, data, metadata, None, &mut reread);
    assert!(read_back.await.unwrap(), "the run as it was reads");

    let moved = [refusing("2), (3"), format!("\n{}", refusing("2"))];
    for (n, text) in moved.iter().enumerate() {
        let path = written(dir.path(), &format!("moved-{n}.sql"), text);
        let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(&path).unwrap());
        let mut block = run.clone();
        let read_back =
            backfill_block(&source, read, &arrangement, default, data, metadata, None, &mut block);
        let error = read_back.await.unwrap_err();
        let at = run.address.header();
        assert!(
            matches!(&error, Error::CachedBlockChanged { path: None, header_offset } if *header_offset == at),
            "{n}: {error}"
        );
    }
}
