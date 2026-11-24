//! **An `INSERT` run's rows are recorded as a `COPY` block's are**
//! (`docs/design/decisions.md`, "D182"): its census, its statistics and a
//! strict parse's check, by the forward and the eager pass, each fixture run
//! recording what its `COPY` reference's block does; each of its row groups
//! starting at a checkpoint at every size ("D181"); nothing kept where a read
//! could contradict it but what its check went past, every row it wrote
//! still checked; and a field its type refuses, or a value its column is
//! refused, failing the parse as its statement closes ("D183").

use std::path::Path;
use std::sync::Arc;

use pgdt_core::Error;
use pgdt_dump::cache::CacheMode;
use pgdt_dump::internal::with_checkpoint_spacing;
use pgdt_dump::{ReadOptions, ScanOptions};
use pgdt_fixtures::{INSERT_FLAG_SETS, VERSIONS, arranged, build_index, fixture, fixtures_root};
use pgdt_io::{ByteRangeSource, LocalFileSource};
use pgdt_mapping::internal::groups_start_on;
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::{
    RowGroupSize, StatisticsRequest, StatisticsSelection, StatisticsSizing,
};
use pgdt_model::internal::IgnoredRefusalsExt;
use pgdt_model::{
    Block, BlockRecord, DumpIndex, PostgresInvalidValues, StatementPlace, StatisticsView,
};
use tokio_util::sync::CancellationToken;

/// Map `path` under `request` and `invalid`, read with `read`, serially.
async fn mapped(
    path: &Path,
    read: ReadOptions,
    request: &StatisticsRequest,
    invalid: PostgresInvalidValues,
) -> pgdt_core::Result<DumpIndex> {
    let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(path).unwrap());
    let opened = CacheMode::DISABLED.open_source(source).await?;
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

/// The generated `INSERT` sets, each with its `COPY` reference and whether
/// it is TimescaleDB's, whose chunk or root the server answers otherwise at
/// two pins (TS5, TS8).
fn insert_sets() -> Vec<(u32, String, std::path::PathBuf)> {
    let mut sets = Vec::new();
    for version in VERSIONS {
        let mut schemas: Vec<_> = std::fs::read_dir(fixtures_root().join(version.to_string()))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        schemas.sort();
        for schema in schemas {
            for set in INSERT_FLAG_SETS {
                let dump = fixture(version, &schema, set);
                if dump.exists() {
                    sets.push((version, schema.clone(), dump));
                }
            }
        }
    }
    sets
}

/// The runs, or the `COPY` blocks, `index` holds, in file order.
fn blocks(index: &DumpIndex, runs: bool) -> Vec<&Block> {
    let held = index.blocks_and_runs_held().map(|(_, block, _)| block);
    held.filter(|block| block.syntax.is_insert() == runs).collect()
}

/// **Each fixture run records what its `COPY` reference's block does**:
/// its rows, its census and, gathered as one group, each column's NULLs —
/// but where a run's field its type refuses was gone past, which no block
/// holds, and a TimescaleDB chunk or root the server answers otherwise.
#[tokio::test]
async fn every_fixture_run_records_its_rows_as_its_copy_block_does() {
    let read = ReadOptions::default();
    let request = stated(1 << 40);
    let ignore = PostgresInvalidValues::Ignore;
    let (mut compared, mut gone_past) = (0, 0);
    for (version, schema, dump) in insert_sets() {
        let reference = fixture(version, &schema, "default");
        let copy = mapped(&reference, read, &request, ignore).await.unwrap();
        let inserts = mapped(&dump, read, &request, ignore).await.unwrap();
        let mut runs = blocks(&inserts, true).into_iter().peekable();
        let shown = dump.display();
        for block in blocks(&copy, false) {
            let table = block.header.qualified_name();
            // An empty table its DDL declares nowhere, an extension's, is
            // listed by its `COPY` dump alone (D174).
            let Some(run) = runs.next_if(|run| run.header.qualified_name() == table) else {
                assert_eq!(block.record.row_count, 0, "{shown}: {table} has no run");
                continue;
            };
            // timescaledb: TS5 — a `hypercore` chunk's run holds rows its block lacks.
            // timescaledb: TS8 — a root's run from 2.28 holds none of its block's rows.
            let otherwise = schema == "timescaledb"
                && matches!(
                    (version, block.header.table.as_str()),
                    (15, "_hyper_6_20_chunk") | (18, "metrics")
                );
            if otherwise {
                continue;
            }
            let (run, block) = (&run.record, &block.record);
            assert_eq!(run.row_count, block.row_count, "{shown}: {table}'s rows");
            assert!(run.census.is_some(), "{shown}: {table} is censused");
            assert_eq!(run.census, block.census, "{shown}: {table}'s census");
            if run.ignored_refusals.is_some() {
                gone_past += 1;
                continue;
            }
            let (Some(ran), Some(copied)) = (&run.statistics, &block.statistics) else {
                panic!("{shown}: {table} is gathered");
            };
            let groups = |s: &pgdt_model::BlockStatistics| -> Vec<u64> {
                s.groups.iter().map(|group| group.rows).collect()
            };
            assert_eq!(groups(ran), groups(copied), "{shown}: {table}'s groups");
            for (n, (ran, copied)) in ran.columns.iter().zip(&copied.columns).enumerate() {
                let nulls = |c: &Option<pgdt_model::ColumnStatistics>| {
                    c.as_ref().and_then(|c| c.null_count(0, StatisticsView::Every))
                };
                assert_eq!(nulls(ran), nulls(copied), "{shown}: {table}'s column {n}'s NULLs");
            }
            compared += 1;
        }
        assert!(runs.next().is_none(), "{shown}: a run with no block");
    }
    assert!(compared > 2000, "{compared} runs compared");
    // `partitions`' `shuffle`, whose plain sets write a value its root's
    // column refuses (`roadmap-P8-inserts.md`, "What verifies it").
    assert!(gone_past > 0, "{gone_past} runs going past a refused field");
}

/// **Each run's row groups start at a checkpoint, at every size**: a stated
/// size finer than the spacing, one coarser, and the default, under a
/// spacing narrower than every fixture's longest run, so most are cut and
/// some merged.
#[tokio::test]
async fn every_fixture_run_s_groups_start_at_a_checkpoint() {
    let read = with_checkpoint_spacing(ReadOptions::default(), 256);
    let requests = [stated(32), stated(1024), StatisticsRequest::DATA];
    let mut cut = 0;
    for (_, _, dump) in insert_sets() {
        for request in &requests {
            let index = mapped(&dump, read, request, PostgresInvalidValues::Ignore).await.unwrap();
            for run in blocks(&index, true) {
                let Some(statistics) = &run.record.statistics else { continue };
                let checkpoints = &run.record.checkpoints;
                let checkpoint = |row| checkpoints.iter().any(|c| c.row == row);
                assert!(
                    groups_start_on(statistics, checkpoint),
                    "{}: {}'s groups {:?}, checkpoints {checkpoints:?}",
                    dump.display(),
                    run.header.table,
                    statistics.groups,
                );
                cut += usize::from(statistics.groups.iter().filter(|g| g.rows > 0).count() > 1);
            }
        }
    }
    assert!(cut > 500, "{cut} runs gathered in more than one group");
}

/// A dump declaring `public.ok`, `public.vt` and `public.cast`, each
/// `(a integer, b text)`, and one run of each: two rows, one holding a `\v`
/// in its second statement, and one whose second statement holds a cast.
const KEPT_AND_NOT: &str = "SET standard_conforming_strings = on;\n\n\
    CREATE TABLE public.ok (\n    a integer,\n    b text\n);\n\n\
    CREATE TABLE public.vt (\n    a integer,\n    b text\n);\n\n\
    CREATE TABLE public.cast (\n    a integer,\n    b text\n);\n\n\
    INSERT INTO public.ok VALUES (1, 'x');\nINSERT INTO public.ok VALUES (2, NULL);\n\n\
    INSERT INTO public.vt VALUES (1, 'x');\nINSERT INTO public.vt VALUES (2, E'a\\vb');\n\n\
    INSERT INTO public.cast VALUES (1, 'x');\nINSERT INTO public.cast VALUES (2::integer, 'y');\n";

/// **A run a read could contradict keeps nothing of its rows**: one holding
/// a `\v`, which a read under a floor reads and this pass never saw, and one
/// holding a statement no read takes. Each keeps its count and its finding;
/// the run beside them is censused, gathered and, under a strict parse,
/// checked — by the eager pass too, which censuses alone.
#[tokio::test]
async fn a_run_a_read_could_contradict_keeps_nothing_of_its_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("runs.sql");
    std::fs::write(&path, KEPT_AND_NOT).unwrap();
    let read = ReadOptions::default();
    let strict = PostgresInvalidValues::Strict;
    let index = mapped(&path, read, &StatisticsRequest::DATA, strict).await.unwrap();
    let source = LocalFileSource::open(&path).unwrap();
    let eager = build_index(&source, &ScanOptions::default()).await.unwrap();
    for (pass, index) in [("map_file", &index), ("build_index", &eager)] {
        let runs = blocks(index, true);
        let names: Vec<&str> = runs.iter().map(|run| run.header.table.as_str()).collect();
        assert_eq!(names, ["ok", "vt", "cast"], "{pass}");
        let [ok, vt, cast] = [&runs[0].record, &runs[1].record, &runs[2].record];
        assert!(ok.census.is_some(), "{pass}: the kept run is censused");
        assert_eq!(ok.statistics.is_some(), pass == "map_file", "{pass}");
        assert_eq!(ok.checked_in_full, pass == "map_file", "{pass}");
        assert!(vt.vertical_tab_statement.is_some() && cast.unread_statement.is_some(), "{pass}");
        // A statement the reader refuses counts its tuples before the token
        // refusing it.
        for (record, rows) in [(vt, 2), (cast, 1)] {
            assert_eq!(record.row_count, rows, "{pass}");
            assert!(record.census.is_none() && record.statistics.is_none(), "{pass}");
            assert!(!record.checked_in_full && record.ignored_refusals.is_none(), "{pass}");
        }
    }
}

/// The byte offset of `token`'s only occurrence in `text`.
fn offset_of(text: &str, token: &str) -> u64 {
    assert_eq!(text.matches(token).count(), 1, "{token} once");
    text.find(token).unwrap() as u64
}

/// **A field a run's column's type refuses fails a data-level parse keying
/// it as its statement closes**, naming its table, its column, its value,
/// the line psql numbers the statement's `;` on, its tuple's place and the
/// field's offset (`docs/design/decisions.md`, "D183"); a metadata-level
/// parse keys nothing, and one told to ignore it goes on, its record naming
/// it so, which a default parse over the cache names as the read did.
#[tokio::test]
async fn a_run_s_field_its_type_refuses_fails_a_data_level_parse() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("refused.sql");
    let dump = "CREATE TABLE public.t (\n    a integer\n);\n\n\
                INSERT INTO public.t VALUES (1);\nINSERT INTO public.t VALUES ('x');\n";
    std::fs::write(&path, dump).unwrap();
    let read = ReadOptions::default();
    let default = PostgresInvalidValues::Default;
    let error = mapped(&path, read, &StatisticsRequest::DATA, default).await.unwrap_err();
    let expected = Error::InsertFieldRefused {
        table: "public.t".into(),
        column: "a".into(),
        declared_type: "integer".into(),
        line: 6,
        tuple: 1,
        field_offset: offset_of(dump, "'x'"),
        value: Some("x".into()),
    };
    assert_eq!(error.to_string(), expected.to_string());

    let index = mapped(&path, read, &StatisticsRequest::METADATA, default).await.unwrap();
    assert_eq!(blocks(&index, true)[0].record.row_count, 2);
    let ignore = PostgresInvalidValues::Ignore;
    let index = mapped(&path, read, &StatisticsRequest::DATA, ignore).await.unwrap();
    let run = blocks(&index, true)[0];
    let recorded = run.record.ignored_refusals.as_deref().expect("the field gone past");
    let first = &recorded.columns[0].first;
    let data = run.address.data_offset;
    let place = StatementPlace { field: offset_of(dump, "'x'") - data, place: 0, end_lines: 1 };
    assert_eq!(first.statement, Some(place));
    let at = (data, run.address.line.get());
    let cache = Path::new("t.pgdt");
    let Some(Error::FieldRefusedRecorded { refused, .. }) =
        recorded.error_for(&[true], &run.header, at, cache)
    else {
        panic!("{recorded:?} names nothing");
    };
    assert_eq!(refused.to_string(), expected.to_string());
}

/// **A run's refused field is raised as its statement closes, and named by
/// it**: a `--rows-per-insert` statement over several lines names the line
/// of its `;` and the tuple's place in it, a NULL a `NOT NULL` refuses
/// included, under a strict parse as under a default one; one before a
/// statement no read takes fails the parse there, where a field of that
/// statement, our shortfall, fails none (`docs/design/decisions.md`, "D183").
#[tokio::test]
async fn a_run_s_refused_field_is_raised_as_its_statement_closes() {
    let dir = tempfile::tempdir().unwrap();
    let ddl = "CREATE TABLE public.t (\n    a integer,\n    b text NOT NULL\n);\n\n";
    let written = |name: &str, rows: &str| {
        let path = dir.path().join(name);
        let text = format!("{ddl}{rows}");
        std::fs::write(&path, &text).unwrap();
        (path, text)
    };
    let read = ReadOptions::default();
    let data = &StatisticsRequest::DATA;
    let statement = "INSERT INTO public.t VALUES\n\t(1, 'a'),\n\t(2, NULL),\n\t(3, 'c');\n";
    let (path, text) = written("rows.sql", statement);
    for invalid in [PostgresInvalidValues::Default, PostgresInvalidValues::Strict] {
        let error = mapped(&path, read, data, invalid).await.unwrap_err();
        let Error::InsertFieldRefused { column, line, tuple, field_offset, value, .. } = &error
        else {
            panic!("{invalid:?}: {error}");
        };
        let named = (column.as_str(), *line, *tuple, *field_offset, value.as_deref());
        assert_eq!(named, ("b", 9, 2, offset_of(&text, "NULL)"), None), "{invalid:?}");
    }

    let before = "INSERT INTO public.t VALUES (1, 'a');\nINSERT INTO public.t VALUES ('x', 'b');\n\
                  INSERT INTO public.t VALUES (3, 'c') RETURNING a;\n";
    let (path, text) = written("before.sql", before);
    let default = PostgresInvalidValues::Default;
    let error = mapped(&path, read, data, default).await.unwrap_err();
    let Error::InsertFieldRefused { line, tuple, field_offset, .. } = &error else {
        panic!("{error}");
    };
    assert_eq!((*line, *tuple, *field_offset), (7, 1, offset_of(&text, "'x'")));

    let within = "INSERT INTO public.t VALUES (1, 'a');\n\
                  INSERT INTO public.t VALUES ('x', 'b') RETURNING a;\n";
    let (path, _) = written("within.sql", within);
    let index = mapped(&path, read, data, default).await.unwrap();
    let run = &blocks(&index, true)[0].record;
    assert!(run.unread_statement.is_some() && run.census.is_none(), "{run:?}");
}

/// **A value PostgreSQL refuses to assign to a run's column is a refused
/// field, whatever its type's `*_in` makes of its text**: `1` in a `boolean`
/// column, which `boolin` reads as `true`, fails a data-level parse keying
/// it and a strict parse, as `'x'` there does, naming the value as written;
/// a metadata-level parse keys nothing; and one told to ignore it goes on,
/// recording it and keeping of it exactly what it keeps of `'x'`.
#[tokio::test]
async fn a_value_a_run_s_column_is_refused_is_a_refused_field() {
    let dir = tempfile::tempdir().unwrap();
    let dump = |value: &str| {
        format!(
            "CREATE TABLE public.t (\n    a boolean,\n    b integer\n);\n\n\
             INSERT INTO public.t VALUES (false, 1);\nINSERT INTO public.t VALUES ({value}, 2);\n"
        )
    };
    let written = |name: &str, value: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, dump(value)).unwrap();
        path
    };
    let (assigned, typed, read) =
        (written("1.sql", "1"), written("x.sql", "'x'"), written("t.sql", "true"));
    let options = ReadOptions::default();
    let data = &StatisticsRequest::DATA;
    for invalid in [PostgresInvalidValues::Default, PostgresInvalidValues::Strict] {
        let error = mapped(&assigned, options, data, invalid).await.unwrap_err();
        let Error::InsertFieldRefused { table, column, declared_type, line, tuple, value, .. } =
            &error
        else {
            panic!("{invalid:?}: {error}");
        };
        let named = (table.as_str(), column.as_str(), declared_type.as_str(), *line, *tuple);
        assert_eq!(named, ("public.t", "a", "boolean", 7, 1), "{invalid:?}");
        assert_eq!(value.as_deref(), Some("1"), "{invalid:?}");
    }
    let default = PostgresInvalidValues::Default;
    let index = mapped(&assigned, options, &StatisticsRequest::METADATA, default).await.unwrap();
    assert_eq!(blocks(&index, true)[0].record.row_count, 2);

    let ignore = PostgresInvalidValues::Ignore;
    let mut kept = Vec::new();
    for path in [&assigned, &typed, &read] {
        let index = mapped(path, options, data, ignore).await.unwrap();
        kept.push(blocks(&index, true)[0].record.clone());
    }
    let [assigned, typed, read] = [&kept[0], &kept[1], &kept[2]];
    let refusals = assigned.ignored_refusals.as_ref().expect("the value gone past is recorded");
    let [refused] = &refusals.columns[..] else { panic!("{refusals:?}") };
    assert_eq!((refused.first.column, refused.count), (0, 1));
    assert_eq!(refused.first.value.as_deref(), Some("1"));
    // Each column's, the files' lengths differing.
    let columns = |record: &BlockRecord| record.statistics.as_ref().map(|s| s.columns.clone());
    assert_eq!(columns(assigned), columns(typed), "kept as a value its type refuses is");
    assert_ne!(columns(assigned), columns(read), "never read as `true`");
    assert!(read.ignored_refusals.is_none());
}

/// **A run keeping nothing still checks every row it wrote**, before its
/// shortfall and after it, its shortfall's own statement unchecked
/// (`docs/design/decisions.md`, "D182"): a field PostgreSQL refuses after a
/// statement no read takes, or after one holding a `\v`, fails a default and
/// a strict parse, one in that statement failing none and stopping no later
/// check; an ignoring parse records each it went past but that statement's,
/// the run keeping nothing else.
#[tokio::test]
async fn a_run_keeping_nothing_checks_every_row_it_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let ddl = "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n";
    let written = |name: &str, rows: &str| {
        let path = dir.path().join(name);
        let text = format!("{ddl}{rows}");
        std::fs::write(&path, &text).unwrap();
        (path, text)
    };
    let read = ReadOptions::default();
    let data = &StatisticsRequest::DATA;
    let after = "INSERT INTO public.t VALUES (1, 'a');\n\
                 INSERT INTO public.t VALUES (2, 'b') RETURNING a;\n\
                 INSERT INTO public.t VALUES ('x', 'c');\n";
    let within = "INSERT INTO public.t VALUES ('y', 'a') RETURNING a;\n\
                  INSERT INTO public.t VALUES ('x', 'c');\n";
    let around = "INSERT INTO public.t VALUES ('y', 'a'), (2, E'a\\vb');\n\
                  INSERT INTO public.t VALUES ('x', 'c');\n";
    for (name, rows, line) in [("after", after, 8), ("within", within, 7), ("around", around, 7)] {
        let (path, text) = written(&format!("{name}.sql"), rows);
        for invalid in [PostgresInvalidValues::Default, PostgresInvalidValues::Strict] {
            let error = mapped(&path, read, data, invalid).await.unwrap_err();
            let Error::InsertFieldRefused { line: at, tuple, field_offset, .. } = &error else {
                panic!("{name}, {invalid:?}: {error}");
            };
            let named = (*at, *tuple, *field_offset);
            assert_eq!(named, (line, 1, offset_of(&text, "'x'")), "{name}, {invalid:?}");
        }
    }

    let gone_past = "INSERT INTO public.t VALUES ('y', 'a') RETURNING a;\n\
                     INSERT INTO public.t VALUES ('w', 'b');\n\
                     INSERT INTO public.t VALUES (3, E'a\\vb');\n\
                     INSERT INTO public.t VALUES ('x', 'c');\n";
    let (path, text) = written("gone_past.sql", gone_past);
    let index = mapped(&path, read, data, PostgresInvalidValues::Ignore).await.unwrap();
    let run = blocks(&index, true)[0];
    let record = &run.record;
    assert!(record.unread_statement.is_some() && record.vertical_tab_statement.is_some());
    assert!(record.census.is_none() && record.statistics.is_none() && !record.checked_in_full);
    let recorded = record.ignored_refusals.as_deref().expect("the fields gone past");
    let [column] = &recorded.columns[..] else { panic!("{recorded:?}") };
    assert_eq!((column.first.column, column.count), (0, 2), "'w' and 'x', never 'y'");
    let data = run.address.data_offset;
    let place = StatementPlace { field: offset_of(&text, "'w'") - data, place: 0, end_lines: 1 };
    assert_eq!(column.first.statement, Some(place));
}
