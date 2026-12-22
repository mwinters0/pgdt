//! **A block the map lists and no pass has read is read by the pass over that
//! map** (`docs/design/decisions.md`, "D302"): every fixture's, `COPY` block
//! and `INSERT` run alike, into the map a pass over the file itself builds; a
//! block another run read left as it was; an interrupt keeping those read so
//! far; and a field PostgreSQL refuses, or bytes that are not the listed
//! block, failing the run.

use std::path::Path;
use std::sync::Arc;

use pgdt_core::Error;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{self, CacheMode};
use pgdt_fixtures::{
    all_fixtures, arranged, parsed_copy, per_fixture, sweep_request, timescaledb_fixture, unread,
};
use pgdt_io::{ByteRangeSource, LocalFileSource};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{MapRun, StoppedIn, map_file};
use pgdt_model::timescaledb::{Resolution, TimescaleDb};
use pgdt_model::{Block, DumpIndex, PostgresInvalidValues, UnreadBlock};
use tokio_util::sync::CancellationToken;

/// A parse of `dump` over the cache beside it, under `request` and
/// `invalid`, `jobs` readers reading `chunk` bytes at a time.
async fn parsed(
    dump: &Path,
    request: &StatisticsRequest,
    invalid: PostgresInvalidValues,
    (jobs, chunk): (usize, usize),
    cancel: &CancellationToken,
) -> pgdt_core::Result<MapRun> {
    let local_file = LocalFileSource::open(dump).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let opened =
        CacheMode::enabled(cache::colocated_path(dump)).open_source(source, &holdings).await?;
    let read = ReadOptions::default().with_chunk_size(chunk);
    map_file(opened, read, &arranged(jobs), invalid, request, cancel).await
}

/// [`parsed`] under a default parse's values, at one reader, to its end.
async fn reparsed(dump: &Path, request: &StatisticsRequest) -> DumpIndex {
    let (invalid, token) = (PostgresInvalidValues::Default, CancellationToken::new());
    let run = parsed(dump, request, invalid, (1, 1 << 20), &token).await.unwrap();
    assert_eq!(run.interrupted, None);
    run.index
}

/// `block` as a listing knowing nothing its statements say gives it: a run
/// holding rows lists no columns, which its first tuple founds.
fn listing(block: &Block) -> UnreadBlock {
    let mut listed = block.unread();
    if block.syntax.is_insert() && block.record.row_count > 0 {
        listed.header.columns.clear();
    }
    listed
}

/// `text` written into `dir` and parsed at the metadata level, its cache
/// beside it.
async fn written(dir: &Path, text: &str) -> std::path::PathBuf {
    let path = dir.join("dump.sql");
    std::fs::write(&path, text).unwrap();
    parsed_copy(&path, dir, &StatisticsRequest::METADATA).await
}

/// **A map listing every block unread is read into the map a pass over the
/// file builds**, over every fixture: at each level, serially and cut among
/// readers, every record, address and finding the same — a run's columns
/// founded, a run of no rows read as one, the catalog's rows recorded.
#[tokio::test]
async fn every_fixture_s_blocks_read_from_a_listing_are_the_pass_s() {
    let mut fixtures = all_fixtures();
    fixtures.sort();
    let compared = per_fixture(fixtures, |fixture| async move {
        let dir = tempfile::tempdir().unwrap();
        let mut compared = (0usize, 0usize, 0usize);
        let gathered = sweep_request(&fixture);
        for (request, reading) in [
            (&gathered, (1, 1 << 20)),
            (&gathered, (4, 64)),
            (&StatisticsRequest::METADATA, (1, 64)),
        ] {
            let dump = parsed_copy(&fixture, dir.path(), request).await;
            let expected = reparsed(&dump, request).await;
            unread(&dump, |block| Some(listing(block))).await;
            let (invalid, token) = (PostgresInvalidValues::Default, CancellationToken::new());
            let run = parsed(&dump, request, invalid, reading, &token).await.unwrap();
            let shown = format!("{}, {reading:?}", fixture.display());
            assert_eq!(run.interrupted, None, "{shown}");
            assert_eq!(run.index.spans.len(), expected.spans.len(), "{shown}");
            for (read, expected) in run.index.spans.iter().zip(&expected.spans) {
                assert_eq!(read, expected, "{shown}");
            }
            assert_eq!(run.index, expected, "{shown}");
            // What the run saved is what it answers.
            assert_eq!(reparsed(&dump, request).await, expected, "{shown}: saved");
            compared.0 += expected.blocks().count();
            for run in expected.blocks().filter(|block| block.syntax.is_insert()) {
                compared.1 += 1;
                compared.2 += usize::from(run.record.row_count == 0);
            }
        }
        compared
    });
    let (blocks, runs, empty) = compared
        .into_iter()
        .fold((0, 0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1, sum.2 + one.2));
    assert!(blocks > 1000 && runs > 300 && empty > 10, "{blocks} blocks, {runs} runs, {empty}");
}

/// **Only the listed blocks are read**: a block an earlier run read at the
/// metadata level keeps that level under a parse asking no more, and one
/// listed beside it is read at what the parse asks.
#[tokio::test]
async fn a_map_of_both_reads_the_unread_alone() {
    let dir = tempfile::tempdir().unwrap();
    let text = "CREATE TABLE public.a (\n    id integer\n);\n\nCREATE TABLE public.b (\n    id \
                integer\n);\n\nCOPY public.a (id) FROM stdin;\n1\n\\.\n\n\
                COPY public.b (id) FROM stdin;\n2\n3\n\\.\n\n";
    let dump = written(dir.path(), text).await;
    let expected = reparsed(&dump, &StatisticsRequest::METADATA).await;
    unread(&dump, |block| (block.header.table == "b").then(|| block.unread())).await;
    // `a`'s row rewritten in place: read again, it would be refused as moved
    // or record another row, and the source's size is what its cache checks.
    std::fs::write(&dump, text.replace("stdin;\n1\n", "stdin;\n\n\n")).unwrap();
    let index = reparsed(&dump, &StatisticsRequest::METADATA).await;
    assert_eq!(index.spans, expected.spans);
    assert_eq!(index.unread().count(), 0);
}

/// **An interrupt keeps every block read before it**, the rest still listed,
/// and the next run reads those alone into the whole map.
#[tokio::test]
async fn an_interrupted_read_keeps_what_it_read() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = pgdt_fixtures::fixture(16, "edge_cases", "default");
    let dump = parsed_copy(&fixture, dir.path(), &StatisticsRequest::DATA).await;
    let expected = reparsed(&dump, &StatisticsRequest::DATA).await;
    let blocks = expected.blocks().count();
    unread(&dump, |block| Some(block.unread())).await;

    let token = CancellationToken::new();
    let inner = LocalFileSource::open(&dump).unwrap();
    let holdings = inner.holdings().clone();
    let source = StopsAt {
        inner,
        // Read by the second block's read, and by nothing before it.
        at: expected.blocks().nth(1).unwrap().address.data_offset,
        cancel: token.clone(),
    };
    let mode = CacheMode::enabled(cache::colocated_path(&dump));
    let run = map_file(
        mode.open_source(Arc::new(source), &holdings).await.unwrap(),
        ReadOptions::default().with_chunk_size(16),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &token,
    )
    .await
    .unwrap();
    assert_eq!(run.interrupted, Some(StoppedIn::Mapping));
    let read = run.index.blocks().count();
    assert!(read >= 1 && read < blocks, "{read} of {blocks} read");
    assert_eq!(read + run.index.unread().count(), blocks);

    assert_eq!(reparsed(&dump, &StatisticsRequest::DATA).await, expected);
}

/// A dump whose reads fire a token at the first beginning exactly where told.
struct StopsAt {
    inner: LocalFileSource,
    at: u64,
    cancel: CancellationToken,
}

type Reading<'a, T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = pgdt_core::Result<T>> + Send + 'a>>;

impl ByteRangeSource for StopsAt {
    fn read_range(&self, offset: u64, len: usize) -> Reading<'_, bytes::Bytes> {
        if offset == self.at {
            self.cancel.cancel();
        }
        self.inner.read_range(offset, len)
    }

    fn extent(&self) -> Reading<'_, pgdt_io::Extent> {
        self.inner.extent()
    }

    fn modified(&self) -> Reading<'_, Option<std::time::SystemTime>> {
        self.inner.modified()
    }
}

/// **A field PostgreSQL refuses fails the read of a listed block as it fails
/// the pass mapping it**, in a `COPY` block and in an `INSERT` run, under a
/// default parse tracking its column and a strict one.
#[tokio::test]
async fn a_refused_field_fails_a_listed_block_s_read_as_it_fails_a_pass() {
    let ddl = "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n";
    for rows in [
        "COPY public.t (a, b) FROM stdin;\n1\tx\nq\ty\n\\.\n\n",
        "INSERT INTO public.t (b, a) VALUES ('x', 1);\nINSERT INTO public.t (b, a) VALUES ('y', 'q');\n",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let dump = written(dir.path(), &format!("{ddl}{rows}")).await;
        unread(&dump, |block| Some(block.unread())).await;
        for invalid in [PostgresInvalidValues::Default, PostgresInvalidValues::Strict] {
            let token = CancellationToken::new();
            let request = &StatisticsRequest::DATA;
            let read = parsed(&dump, request, invalid, (1, 1 << 20), &token).await.unwrap_err();
            let cold = dir.path().join("cold.sql");
            std::fs::copy(&dump, &cold).unwrap();
            let mapped = parsed(&cold, request, invalid, (1, 1 << 20), &token).await.unwrap_err();
            assert_eq!(read.to_string(), mapped.to_string(), "{invalid:?}");
        }
    }
}

/// **A strict parse checks a block another run read in its place among those
/// it reads first**, so the field it refuses is the first in file order: a
/// query reads a table's blocks past others still unread
/// (`docs/design/decisions.md`, "D304").
#[tokio::test]
async fn a_strict_parse_refuses_the_first_field_whichever_run_read_its_block() {
    let table = |name: &str, field: &str| {
        (
            format!("CREATE TABLE public.{name} (\n    id integer\n);\n\n"),
            format!("COPY public.{name} (id) FROM stdin;\n1\n{field}\n\\.\n\n"),
        )
    };
    for (fields, refused) in [
        (["2", "q", "r"], Some("COPY public.b, line 2")),
        (["p", "q", "r"], Some("COPY public.a, line 2")),
        (["2", "3", "r"], Some("COPY public.c, line 2")),
        (["2", "3", "4"], None),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let [a, b, c] = fields;
        let tables = [table("a", a), table("b", b), table("c", c)];
        let (ddl, rows): (String, String) = tables.into_iter().unzip();
        let dump = written(dir.path(), &format!("{ddl}{rows}")).await;
        unread(&dump, |block| (block.header.table != "b").then(|| block.unread())).await;
        let (invalid, token) = (PostgresInvalidValues::Strict, CancellationToken::new());
        let run = parsed(&dump, &StatisticsRequest::METADATA, invalid, (1, 64), &token).await;
        match (run, refused) {
            (Err(error), Some(named)) => {
                assert!(error.to_string().starts_with(named), "{fields:?}: {error}");
            }
            (Ok(run), None) => {
                assert_eq!((run.interrupted, run.checked), (None, 1));
                assert!(run.index.blocks().all(|block| block.record.checked_in_full));
            }
            (run, _) => panic!("{fields:?}: {:?}", run.map(|run| run.checked)),
        }
    }
}

/// **Bytes that are not the block the map lists fail the read**, naming the
/// cache: a run listed where another table's opens, or where something else
/// stands, which a run of no rows is not taken for — where blank lines to a
/// comment are.
#[tokio::test]
async fn a_listed_run_whose_bytes_are_another_s_is_refused() {
    let ddl = "CREATE TABLE public.t (\n    a integer\n);\n\nCREATE TABLE public.u (\n    a \
               integer\n);\n\n";
    let run = "INSERT INTO public.t VALUES (1);\n";
    for (bytes, refused) in [
        ("INSERT INTO public.u VALUES (1);\n", true),
        ("SELECT pg_catalog.now(); SELECT  ;\n", true),
        ("\nINSERT INTO public.t VALUES (1);", true),
        ("\n\n\n\n-- a comment of the length ..\n", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let dump = written(dir.path(), &format!("{ddl}{run}")).await;
        unread(&dump, |block| Some(block.unread())).await;
        let mut bytes = bytes.to_owned();
        while bytes.len() < run.len() {
            bytes.push(' ');
        }
        std::fs::write(&dump, format!("{ddl}{}", &bytes[..run.len()])).unwrap();
        let (invalid, token) = (PostgresInvalidValues::Default, CancellationToken::new());
        let read = parsed(&dump, &StatisticsRequest::DATA, invalid, (1, 1 << 20), &token).await;
        match (read, refused) {
            (Err(Error::CachedBlockChanged { path: Some(_), header_offset }), true) => {
                assert_eq!(header_offset.offset(), ddl.len() as u64, "{bytes:?}");
            }
            (Ok(run), false) => {
                let [block] = run.index.blocks().collect::<Vec<_>>()[..] else {
                    panic!("{bytes:?}")
                };
                assert_eq!(block.record.row_count, 0);
                assert_eq!(block.address.end_offset, block.address.data_offset);
                assert_eq!(block.header.columns, ["a"]);
            }
            (read, _) => panic!("{bytes:?}: {:?}", read.map(|run| run.index.spans)),
        }
    }
}

/// **A TimescaleDB catalog no pass has read concludes nothing**, where a map
/// short of it concludes from what it holds: it says how many of its blocks
/// are unread, the map's findings name nothing of it, and once a parse has
/// read them both are the pass's.
#[tokio::test]
async fn an_unread_timescaledb_catalog_concludes_nothing() {
    for version in [13, 15, 18] {
        let dir = tempfile::tempdir().unwrap();
        let fixture = timescaledb_fixture(version, "default");
        let dump = parsed_copy(&fixture, dir.path(), &StatisticsRequest::METADATA).await;
        let expected = reparsed(&dump, &StatisticsRequest::METADATA).await;
        let concluded = TimescaleDb::of(&expected, None).expect("a TimescaleDB database");
        unread(&dump, |block| Some(block.unread())).await;
        let mode = CacheMode::enabled(cache::colocated_path(&dump));
        let local_file = LocalFileSource::open(&dump).unwrap();
        let holdings = local_file.holdings().clone();
        let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
        let cache::Held::Loaded(listed) = mode.open_source(source, &holdings).await.unwrap().cache
        else {
            panic!("a cache")
        };
        let found = TimescaleDb::of(&listed.index, None).expect("listed by its blocks' names");
        assert!(matches!(found.resolution, Resolution::NotRead { blocks } if blocks > 3));
        assert!(listed.index.diagnostics.len() < expected.diagnostics.len(), "{version}");
        assert_eq!(listed.index.tables(), expected.tables(), "{version}");
        assert_eq!(listed.index.databases(), expected.databases(), "{version}");
        let read = reparsed(&dump, &StatisticsRequest::METADATA).await;
        assert_eq!(TimescaleDb::of(&read, None), Some(concluded), "{version}");
        assert_eq!(read.diagnostics, expected.diagnostics, "{version}");
    }
}
