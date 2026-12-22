//! **An `INSERT` run reads as the `COPY` block of the same table does**
//! (`docs/design/decisions.md`, "D185", "D210"): every table of every generated `INSERT` set, at
//! every routine major, read alone in both schema modes, answers the rows its
//! `COPY` reference's read answers, or refuses as it does — but where its
//! server answers otherwise.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{
    Array, ArrayRef, AsArray, Float32Array, Float64Array, RecordBatch, RecordBatchOptions,
    StringViewArray,
};
use arrow::compute::concat_batches;
use arrow::datatypes::{DataType, Float32Type, Float64Type};
use futures::StreamExt;
use pgdt_codec::SchemaMode;
use pgdt_core::{Error, Position};
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_io::{ByteRangeSource, LocalFileSource};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::{
    RowGroupSize, StatisticsRequest, StatisticsSelection, StatisticsSizing,
};
use pgdt_model::PostgresInvalidValues;
use pgdt_model::timescaledb::{Resolution, TimescaleDb};
use pgdt_query::{
    Dump, Expr, Inheritance, MajorFloor, Predicate, PredicateOp, QueryOptions, Table, TableSelector,
};
use tokio_util::sync::CancellationToken;

use common::{INSERT_FLAG_SETS, VERSIONS, arranged, fixture, fixtures_root, mapped, sweep_request};

/// The generated `INSERT` sets, each beside its schema's `COPY` reference.
fn insert_sets() -> Vec<(u32, String, PathBuf)> {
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

/// `path` mapped whole at the data level, but a column holding a field
/// PostgreSQL refuses.
async fn dump(path: &Path) -> Dump {
    let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(path).unwrap());
    mapped(source, &sweep_request(path)).await
}

/// `table` read alone under `schema_mode`, in file order, as one batch.
async fn read(table: &Table, schema_mode: SchemaMode) -> pgdt_core::Result<RecordBatch> {
    let options =
        QueryOptions { schema_mode, inheritance: Inheritance::Only, ..Default::default() };
    let plan = table.plan(ReadOptions::default(), options, &arranged(1))?;
    let schema = plan.resolved_schema().schema().clone();
    let mut stream = plan.in_file_order(97);
    let mut batches = Vec::new();
    while let Some(batch) = stream.next().await {
        batches.push(batch?);
    }
    Ok(zero_signed(concat_batches(&schema, &batches).unwrap()))
}

/// `batch` with each float's `-0` read as `0`, as a restore of a run stores
/// the integer constant `pg_dump` wrote for it (`docs/design/decisions.md`,
/// "D205") — and a strings read's `-0` as `0`.
fn zero_signed(batch: RecordBatch) -> RecordBatch {
    let columns: Vec<ArrayRef> = batch
        .columns()
        .iter()
        .map(|column| -> ArrayRef {
            match column.data_type() {
                DataType::Float64 => {
                    let floats = column.as_primitive::<Float64Type>();
                    Arc::new(floats.iter().map(|v| v.map(|v| v + 0.0)).collect::<Float64Array>())
                }
                DataType::Float32 => {
                    let floats = column.as_primitive::<Float32Type>();
                    Arc::new(floats.iter().map(|v| v.map(|v| v + 0.0)).collect::<Float32Array>())
                }
                DataType::Utf8View => {
                    let text = column.as_string_view();
                    let zeroed = text.iter().map(|v| v.map(|v| if v == "-0" { "0" } else { v }));
                    Arc::new(zeroed.collect::<StringViewArray>())
                }
                _ => Arc::clone(column),
            }
        })
        .collect();
    let rows = RecordBatchOptions::new().with_row_count(Some(batch.num_rows()));
    RecordBatch::try_new_with_options(batch.schema(), columns, &rows).unwrap()
}

/// Each listed table's read alone under `schema_mode`, or the refusal's
/// kind.
async fn reads(
    dump: &Dump,
    schema_mode: SchemaMode,
) -> BTreeMap<String, Result<RecordBatch, String>> {
    let mut reads = BTreeMap::new();
    for name in dump.tables() {
        let table = dump.table(&TableSelector::from(name)).unwrap().unwrap();
        let read = read(&table, schema_mode).await.map_err(|error| refusal(&error));
        reads.insert(name.qualified_name(), read);
    }
    reads
}

/// A refusal by its kind, which a `COPY` block's and a run's share where
/// they refuse alike.
fn refusal(error: &Error) -> String {
    match error {
        Error::PartitionThroughRoot { .. } => "through a root".to_owned(),
        Error::CompressedChunks { .. } => "compressed".to_owned(),
        Error::TableAtMetadataLevel { .. } => "metadata level".to_owned(),
        Error::FieldDecode { column, value, .. } => format!("{column} `{value}` decodes not"),
        other => panic!("{other}"),
    }
}

/// **Every run's table reads its `COPY` reference's rows**, typed and as
/// strings, alone: a table of no rows listed by its run of no rows, and one
/// its DDL declares nowhere listed by its `COPY` dump alone (D174) — but a
/// compressed chunk where a plain run's catalog names no column, so does not
/// read, which reads as a chunk unchecked for compression does
/// (`docs/design/decisions.md`, "D137").
#[tokio::test]
async fn every_fixture_run_reads_its_copy_block_s_rows() {
    let mut compared = 0;
    for (version, schema, path) in insert_sets() {
        let reference = dump(&fixture(version, &schema, "default")).await;
        let inserts = dump(&path).await;
        let unreadable = TimescaleDb::of(inserts.index(), None)
            .is_some_and(|ts| matches!(ts.resolution, Resolution::Unreadable { .. }));
        for schema_mode in [SchemaMode::Typed, SchemaMode::Strings] {
            let expected = reads(&reference, schema_mode).await;
            let found = reads(&inserts, schema_mode).await;
            for (table, read) in &expected {
                let at = format!("{} {table} {schema_mode:?}", path.display());
                // timescaledb: TS5 — a `hypercore` chunk's run holds rows its block lacks.
                // timescaledb: TS8 — a root's run from 2.28 holds none of its block's rows.
                let otherwise = schema == "timescaledb"
                    && matches!(
                        (version, table.as_str()),
                        (15, "_timescaledb_internal._hyper_6_20_chunk") | (18, "public.metrics")
                    );
                let Some(run) = found.get(table) else {
                    // An empty table its DDL declares nowhere, an
                    // extension's, is listed by its `COPY` dump alone.
                    assert_eq!(read.as_ref().map(RecordBatch::num_rows), Ok(0), "{at}: unlisted");
                    continue;
                };
                if otherwise {
                    continue;
                }
                // A plain run of a table its DDL declares nowhere names its
                // columns as PostgreSQL names an unnamed `VALUES` list's.
                let unnamed = |batch: &RecordBatch| {
                    let schema = batch.schema();
                    let names = schema.fields().iter().enumerate();
                    names.into_iter().all(|(i, field)| *field.name() == format!("column{}", i + 1))
                };
                match (run, read) {
                    (Ok(run), Ok(read)) if unnamed(run) && !unnamed(read) => {
                        assert_eq!(run.columns(), read.columns(), "{at}");
                    }
                    (Ok(_), Err(refused)) if unreadable && refused == "compressed" => continue,
                    _ => assert_eq!(run, read, "{at}"),
                }
                compared += 1;
            }
            let extra: Vec<_> = found.keys().filter(|t| !expected.contains_key(*t)).collect();
            assert!(extra.is_empty(), "{}: {extra:?}", path.display());
        }
    }
    assert!(compared > 0);
}

/// **A table's summary counts a run's rows as its block's**: the rows a
/// read of every table of an `INSERT` set settles before reading one, as its
/// `COPY` reference's does.
#[tokio::test]
async fn a_run_s_table_summary_counts_its_rows() {
    for version in VERSIONS {
        let path = fixture(version, "types", "inserts");
        let (reference, inserts) =
            (dump(&fixture(version, "types", "default")).await, dump(&path).await);
        for name in reference.tables() {
            let options = QueryOptions::default();
            let summary = |dump: &Dump| {
                let table = dump.table(&TableSelector::from(name)).unwrap().unwrap();
                table.summary(&options).map(|summary| summary.rows).map_err(|e| e.to_string())
            };
            assert_eq!(summary(&inserts), summary(&reference), "{} {name:?}", path.display());
        }
    }
}

/// The line `needle` begins in `text`, as psql numbers it.
fn line_of(text: &str, needle: &str) -> u64 {
    let at = text.find(needle).unwrap_or_else(|| panic!("{needle}"));
    text[..at].matches('\n').count() as u64 + 1
}

/// **A run whose statement no read takes as written refuses its table's
/// read, naming the line that statement begins on**, its offset and what
/// refused it (`docs/design/decisions.md`, "D177") — every table of the
/// hand-written `refused` dump but `readable`, which reads its restore's
/// rows, and `with_query`, whose `WITH` opens no run (`KD188`).
#[tokio::test]
async fn a_run_s_unread_statement_refuses_its_table_by_its_line() {
    let (path, reference) = pgdt_fixtures::inserts("refused");
    let text = std::fs::read_to_string(&path).unwrap();
    let inserts = dump(&path).await;
    let copy = reads(&dump(&reference).await, SchemaMode::Typed).await;
    let firsts = [
        ("public.cast", "INSERT INTO public.\"cast\""),
        ("public.expression", "INSERT INTO public.expression"),
        ("public.function_call", "INSERT INTO public.function_call"),
        ("public.insert_select", "INSERT INTO public.insert_select"),
        ("public.on_conflict_update", "INSERT INTO public.on_conflict_update"),
        ("public.operator", "INSERT INTO public.operator"),
        ("public.returning", "INSERT INTO public.\"returning\""),
    ];
    for (table, first) in firsts {
        let selected = dump_table(&inserts, table);
        let read = read(&selected, SchemaMode::Typed).await;
        let refused = read.map(|_| ()).err().unwrap_or_else(|| panic!("{table} reads"));
        let Error::InsertStatementUnread { table: named, line, offset, construct, floor } =
            &refused
        else {
            panic!("{table}: {refused}");
        };
        assert_eq!((named.as_str(), *line), (table, line_of(&text, first)), "{refused}");
        assert_eq!(*floor, None, "no floor reads it: {refused}");
        assert_eq!(*offset, Position::in_file(text.find(first).unwrap() as u64), "{refused}");
        assert!(!construct.is_empty(), "{refused}");
    }
    let readable = read(&dump_table(&inserts, "public.readable"), SchemaMode::Typed).await;
    assert_eq!(Ok(readable.unwrap()), copy["public.readable"]);
    let with_query = read(&dump_table(&inserts, "public.with_query"), SchemaMode::Typed).await;
    assert_eq!(with_query.unwrap().num_rows(), 1, "KD188: the second statement's row alone");
}

/// The table `qualified` names in `dump`.
fn dump_table(dump: &Dump, qualified: &str) -> Table {
    let name = dump.tables().iter().find(|name| name.qualified_name() == qualified);
    let name = name.unwrap_or_else(|| panic!("{qualified}: {:?}", dump.tables()));
    dump.table(&TableSelector::from(name)).unwrap().unwrap()
}

/// `text` written to a dump in `dir` and mapped at the data level, each
/// field PostgreSQL refuses gone past ([`PostgresInvalidValues::Ignore`]).
async fn written(dir: &Path, text: &str) -> Dump {
    let path = dir.join("dump.sql");
    std::fs::write(&path, text).unwrap();
    let local_file = LocalFileSource::open(&path).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let opened = CacheMode::DISABLED.open_source(source, &holdings).await.unwrap();
    let (read, ignore) = (ReadOptions::default(), PostgresInvalidValues::Ignore);
    let token = CancellationToken::new();
    let request = StatisticsRequest::DATA;
    let run = map_file(opened, read, &arranged(1), ignore, &request, &token).await.unwrap();
    Dump::mapped(run).await.unwrap()
}

/// **A bare number PostgreSQL refuses to assign fails a typed read reading
/// its field, as its statement closes** (`docs/design/decisions.md`, "D183"):
/// `1` in a `boolean` column, whose input would read it as `true`, named by
/// its statement's `;` line, its tuple and its offset — in every value mode,
/// none giving it a value. A read not reading the field, or reading it
/// verbatim in the strings schema mode, reads every row ("D185").
#[tokio::test]
async fn a_refused_bare_number_fails_a_read_of_its_field() {
    let statement = "INSERT INTO public.t VALUES\n\t(true, 1),\n\t(1, 2);\n";
    let text = format!(
        "CREATE TABLE public.t (\n    a boolean,\n    b integer\n);\n\n\
         INSERT INTO public.t VALUES (false, 0);\n{statement}"
    );
    let dir = tempfile::tempdir().unwrap();
    let dump = written(dir.path(), &text).await;
    let table = dump_table(&dump, "public.t");
    for invalid in [
        PostgresInvalidValues::Default,
        PostgresInvalidValues::Strict,
        PostgresInvalidValues::Ignore,
    ] {
        let options = QueryOptions { postgres_invalid_values: invalid, ..Default::default() };
        let plan = table.plan(ReadOptions::default(), options, &arranged(1)).unwrap();
        let mut stream = plan.in_file_order(1);
        let mut refused = None;
        while let Some(batch) = stream.next().await {
            if let Err(error) = batch {
                refused = Some(error);
                break;
            }
        }
        let refused = refused.unwrap_or_else(|| panic!("{invalid:?}: read"));
        let Error::InsertFieldRefused { table, column, line, tuple, field_offset, value, .. } =
            &refused
        else {
            panic!("{invalid:?}: {refused}");
        };
        let at = text.find(statement).unwrap();
        let last = line_of(&text, statement) + 2;
        let field = (at + statement.find("(1, 2)").unwrap() + 1) as u64;
        assert_eq!((table.as_str(), column.as_str()), ("public.t", "a"), "{refused}");
        assert_eq!((*line, *tuple, field_offset.offset()), (last, 2, field), "{refused}");
        assert_eq!(value.as_deref(), Some("1"), "{refused}");
    }
    let only_b = QueryOptions { projection: Some(vec!["b".into()]), ..Default::default() };
    let plan = table.plan(ReadOptions::default(), only_b, &arranged(1)).unwrap();
    let rows: usize = plan
        .in_file_order(8)
        .map(|b| b.unwrap().num_rows())
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .sum();
    assert_eq!(rows, 3);
    let strings = read(&table, SchemaMode::Strings).await.unwrap();
    assert_eq!(strings.num_rows(), 3);
}

/// **A column of an `information_schema` domain reads as its base type**
/// (I104; `docs/design/decisions.md`, "D207"):
/// a table made from `information_schema.columns`, as `pg_dump --inserts`
/// writes it — the schema never dumped, `cardinal_number`'s integer bare —
/// types each column as its base and reads its run as the `COPY` block of
/// the same rows, a bit-string constant written into a string domain as its
/// digits.
#[tokio::test]
async fn an_information_schema_domain_reads_as_its_base_type() {
    let columns = "    table_name information_schema.sql_identifier,\n    \
                   ordinal_position information_schema.cardinal_number,\n    \
                   is_nullable information_schema.yes_or_no,\n    \
                   created information_schema.time_stamp,\n    \
                   note information_schema.character_data\n";
    let text = format!(
        "CREATE TABLE public.cols (\n{columns});\n\nCREATE TABLE public.copied (\n{columns});\n\n\
         INSERT INTO public.cols VALUES ('pg_class', 1, 'NO', '2020-01-01 00:00:00.12+00', B'101');\n\
         INSERT INTO public.cols VALUES ('pg_class', 2, 'YES', NULL, NULL);\n\n\
         COPY public.copied (table_name, ordinal_position, is_nullable, created, note) FROM stdin;\n\
         pg_class\t1\tNO\t2020-01-01 00:00:00.12+00\t101\n\
         pg_class\t2\tYES\t\\N\t\\N\n\\.\n\n"
    );
    let dir = tempfile::tempdir().unwrap();
    let dump = written(dir.path(), &text).await;
    let run = read(&dump_table(&dump, "public.cols"), SchemaMode::Typed).await.unwrap();
    let block = read(&dump_table(&dump, "public.copied"), SchemaMode::Typed).await.unwrap();
    assert_eq!(run.columns(), block.columns());
    let types: Vec<_> = run.schema().fields().iter().map(|f| f.data_type().clone()).collect();
    assert_eq!(types[..3], [DataType::Utf8View, DataType::Int32, DataType::Utf8View]);
    assert!(matches!(types[3], DataType::Timestamp(_, Some(_))), "{types:?}");
    assert_eq!(types[4], DataType::Utf8View);
    let ordinals = run.column(1).as_primitive::<arrow::datatypes::Int32Type>();
    assert_eq!(ordinals.values().as_ref(), [1, 2]);
    assert_eq!(run.column(4).as_string_view().value(0), "101");
}

/// How much each `i32` offset buffer of `array` grows over its rows `rows`:
/// a `Binary`'s or a `Utf8`'s bytes, a `List`'s or a `Map`'s elements and
/// then its child's, a `Struct`'s children's and a dictionary's values'.
fn offset_growth(array: &dyn Array, rows: std::ops::Range<usize>, out: &mut Vec<usize>) {
    match array.data_type() {
        DataType::Binary => {
            let offsets = array.as_binary::<i32>().value_offsets();
            out.push((offsets[rows.end] - offsets[rows.start]) as usize);
        }
        DataType::Utf8 => {
            let offsets = array.as_string::<i32>().value_offsets();
            out.push((offsets[rows.end] - offsets[rows.start]) as usize);
        }
        DataType::List(_) => {
            let list = array.as_list::<i32>();
            let offsets = list.value_offsets();
            let elements = offsets[rows.start] as usize..offsets[rows.end] as usize;
            out.push(elements.len());
            offset_growth(list.values().as_ref(), elements, out);
        }
        DataType::Map(..) => {
            let map = array.as_map();
            let offsets = map.value_offsets();
            let entries = offsets[rows.start] as usize..offsets[rows.end] as usize;
            out.push(entries.len());
            offset_growth(map.entries(), entries, out);
        }
        DataType::Struct(_) => {
            for column in array.as_struct().columns() {
                offset_growth(column.as_ref(), rows.clone(), out);
            }
        }
        DataType::Dictionary(..) => {
            let dictionary = array.as_any_dictionary();
            for row in rows {
                let key = dictionary.normalized_keys()[row];
                offset_growth(dictionary.values().as_ref(), key..key + 1, out);
            }
        }
        _ => {}
    }
}

/// **A row written from a tuple carries no offset-bounded value longer than
/// its tuple**, the premise `OFFSET_CUT_BYTES` stands on for a run's rows
/// (`docs/design/decisions.md`, "D164"): every form a written row grows by —
/// an `X''` string, a bare number with an exponent or a sign, and a byte
/// each spelling of a string doubles — assigned to a `bytea`, an array, an
/// enum, a composite holding a `bytea`, a range over one and a multirange,
/// is refused — as the server refuses it, or as a spelling this build does
/// not read — or decodes to no more in any of its `i32` offset buffers than
/// its token's bytes.
#[tokio::test]
async fn no_written_value_grows_an_offset_past_its_tuple() {
    let types = [
        ("bytea", "bytea"),
        ("array", "integer[]"),
        ("bytes", "bytea[]"),
        ("enum", "public.mood"),
        ("composite", "public.pair"),
        ("range", "public.byterange"),
        ("multirange", "int4multirange"),
    ];
    let forms = [
        "X'41424344'",
        "x'0'",
        "B'0101'",
        "1e9",
        "-1",
        "'\\\\\\\\'",
        "E'\\\\\\\\'",
        "U&'\\005C\\005C'",
        "$$\\\\$$",
        "'\t\t\n\r'",
        "'\\x4142'",
        "'{1,22}'",
        "'{\"\\\\x41\",\"\\\\\\\\\"}'",
        "'b'",
        "'(\"\\\\x41\",1)'",
        "'[\"\\\\x41\",\"\\\\x4142\")'",
        "'{[1,22)}'",
    ];
    let mut text = String::from(
        "CREATE TYPE public.mood AS ENUM (\n    'a',\n    'b'\n);\n\n\
         CREATE TYPE public.pair AS (\n\tb bytea,\n\tn integer\n);\n\n\
         CREATE TYPE public.byterange AS RANGE (\n    subtype = bytea\n);\n\n",
    );
    let mut tables = Vec::new();
    for (name, declared) in types {
        for (k, form) in forms.iter().enumerate() {
            let table = format!("public.{name}_{k}");
            text.push_str(&format!("CREATE TABLE {table} (\n    v {declared}\n);\n\n"));
            tables.push((table, name, *form));
        }
    }
    for (table, _, form) in &tables {
        text.push_str(&format!("INSERT INTO {table} VALUES ({form});\n\n"));
    }
    let dir = tempfile::tempdir().unwrap();
    let dump = written(dir.path(), &text).await;
    let (mut refused, mut read) = (0, std::collections::BTreeSet::new());
    for (name, kind, form) in tables {
        let table = dump_table(&dump, &name);
        let plan = table.plan(ReadOptions::default(), QueryOptions::default(), &arranged(1));
        let plan = plan.unwrap_or_else(|error| panic!("{name} {form}: {error}"));
        let mut stream = plan.in_file_order(8);
        while let Some(batch) = stream.next().await {
            let batch = match batch {
                Ok(batch) => batch,
                Err(Error::InsertFieldRefused { .. } | Error::FieldDecode { .. }) => {
                    refused += 1;
                    break;
                }
                Err(error) => panic!("{name} {form}: {error}"),
            };
            let column = batch.column(0);
            let mut growth = Vec::new();
            offset_growth(column.as_ref(), 0..batch.num_rows(), &mut growth);
            assert!(!growth.is_empty(), "{name}: {:?} holds no offset", column.data_type());
            assert!(growth.iter().all(|&g| g <= form.len()), "{name} {form}: {growth:?}");
            read.insert(kind);
        }
    }
    assert!(refused > 0, "none refused");
    assert_eq!(read.len(), types.len(), "each type read a value: {read:?}");
}

/// **A token pausing inside a run resumes it with no gap or repeat**, the
/// run entered again at the checkpoint before the pause, or its first
/// statement where none is, and the tuples between passed by
/// (`docs/design/decisions.md`, "D185"), at each place a batch of one row
/// ends — over a map placing no checkpoint in it and one placing many.
#[tokio::test]
async fn a_token_paused_inside_a_run_resumes_it() {
    let path = fixture(18, "types", "rows-per-insert");
    for dump in [dump(&path).await, grouped(&path, 256).await] {
        let name = dump.tables().iter().max_by_key(|name| {
            let table = dump.table(&TableSelector::from(*name)).unwrap().unwrap();
            table.summary(&QueryOptions::default()).map_or(0, |summary| summary.rows)
        });
        let table = dump.table(&TableSelector::from(name.unwrap())).unwrap().unwrap();
        let whole = read(&table, SchemaMode::Typed).await.unwrap();
        assert!(whole.num_rows() > 3, "{}", whole.num_rows());
        let options = QueryOptions { inheritance: Inheritance::Only, ..Default::default() };
        let plan = table.plan(ReadOptions::default(), options, &arranged(1)).unwrap();
        let schema = plan.resolved_schema().schema().clone();
        for stop_after in 1..whole.num_rows() {
            let mut stream = plan.in_file_order(1);
            let mut batches = Vec::new();
            for _ in 0..stop_after {
                batches.push(stream.next().await.unwrap().unwrap());
            }
            let token = stream.resume_token();
            drop(stream);
            let mut resumed = plan.resume(token, 1).unwrap();
            while let Some(batch) = resumed.next().await {
                batches.push(batch.unwrap());
            }
            let resumed = zero_signed(concat_batches(&schema, &batches).unwrap());
            assert_eq!(resumed, whole, "stop after {stop_after}");
        }
    }
}

/// `table` read alone in file order by a replay planned for `jobs`
/// sub-streams under `options`, as one batch, and how many sub-streams the
/// plan cut it into.
async fn read_split(
    table: &Table,
    options: QueryOptions,
    jobs: usize,
) -> pgdt_core::Result<(RecordBatch, usize)> {
    let plan = table.plan(ReadOptions::default(), options, &arranged(jobs))?;
    let schema = plan.resolved_schema().schema().clone();
    let batches: Vec<_> = plan.in_file_order(64).collect().await;
    let batches = batches.into_iter().collect::<pgdt_core::Result<Vec<_>>>()?;
    Ok((zero_signed(concat_batches(&schema, &batches).unwrap()), plan.len()))
}

/// **A partitioned replay cuts a run at its checkpoints**
/// (`docs/design/decisions.md`, "D185"): every table of each `statistics`
/// `INSERT` set, mapped with a checkpoint every few hundred bytes, read by
/// two, three, four and seven sub-streams in file order answers its serial
/// read, and a run is cut into several.
#[tokio::test]
async fn a_run_is_cut_at_its_checkpoints_by_a_partitioned_replay() {
    let mut cut = 0;
    for version in [VERSIONS[0], 18] {
        for set in INSERT_FLAG_SETS {
            let path = fixture(version, "statistics", set);
            let dump = grouped(&path, 256).await;
            for name in dump.tables() {
                let table = dump.table(&TableSelector::from(name)).unwrap().unwrap();
                let options = QueryOptions { inheritance: Inheritance::Only, ..Default::default() };
                let serial = read_split(&table, options.clone(), 1).await;
                let serial = serial.map(|(batch, _)| batch).map_err(|e| e.to_string());
                for jobs in [2, 3, 4, 7] {
                    let split = read_split(&table, options.clone(), jobs).await;
                    let at = format!("{} {} {jobs} jobs", path.display(), name.qualified_name());
                    if split.as_ref().is_ok_and(|(_, streams)| *streams > 1) {
                        cut += 1;
                    }
                    let split = split.map(|(batch, _)| batch).map_err(|e| e.to_string());
                    assert_eq!(split, serial, "{at}");
                }
            }
        }
    }
    assert!(cut > 0, "no run was cut");
}

/// **A run's line holding several tuples is cut inside them and keeps each
/// its piece owns** (`docs/design/decisions.md`, "D185"): hand-written runs —
/// statements of one line, and statements whose lines hold five tuples
/// each — mapped with a checkpoint every few hundred bytes, so most land
/// inside a line, read by two, three, four and seven sub-streams in file
/// order answer every row in order, as their serial read does.
#[tokio::test]
async fn a_run_cut_inside_a_line_of_several_tuples_keeps_each() {
    let tuple = |id: usize| format!("({id}, 'v{id}')");
    let line = |first: usize| (first..first + 5).map(tuple).collect::<Vec<_>>().join(", ");
    let one_line: String =
        (0..40).map(|s| format!("INSERT INTO public.t VALUES {};\n", line(s * 5))).collect();
    let lines: String = (0..8)
        .map(|s| {
            let lines: Vec<String> =
                (0..5).map(|l| format!("\t{}", line(s * 25 + l * 5))).collect();
            format!("INSERT INTO public.t VALUES\n{};\n", lines.join(",\n"))
        })
        .collect();
    for statements in [one_line, lines] {
        let text =
            format!("CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n{statements}");
        let dir = tempfile::tempdir().unwrap();
        let dump = written_grouped(dir.path(), &text, 256).await;
        let run = dump.index().blocks().next().unwrap();
        let data = run.address.data_offset as usize;
        let inside = run.record.checkpoints.iter().filter(|checkpoint| {
            let at = data + checkpoint.offset as usize;
            text.as_bytes()[at - 2..at] == *b", "
        });
        assert!(inside.count() > 2, "{:?}", run.record.checkpoints);
        let t = dump_table(&dump, "public.t");
        let mut cut = false;
        for jobs in [1, 2, 3, 4, 7] {
            let (read, streams) = read_split(&t, QueryOptions::default(), jobs).await.unwrap();
            cut |= streams > 1;
            let a = read.column_by_name("a").unwrap().as_primitive::<arrow::datatypes::Int32Type>();
            let a: Vec<i32> = a.iter().map(Option::unwrap).collect();
            assert_eq!(a, (0..200).collect::<Vec<_>>(), "{jobs} jobs");
        }
        assert!(cut, "the run is cut");
    }
}

/// **A token taken inside a run's line of several tuples resumes at the
/// next one** (`docs/design/decisions.md`, "D185"): hand-written runs —
/// statements of one line, two statements sharing a line, and a line ending
/// inside a tuple whose literal holds an LF — read in batches of one,
/// stopped after each and resumed, answer every row in order, mapped with
/// checkpoints at the spacing and every few dozen bytes.
#[tokio::test]
async fn a_token_taken_inside_a_line_of_several_tuples_resumes_at_the_next() {
    let tuple = |id: usize| format!("({id}, 'v{id}')");
    let tuples = |ids: std::ops::Range<usize>| ids.map(tuple).collect::<Vec<_>>().join(", ");
    let one_line: String = (0..4)
        .map(|s| format!("INSERT INTO public.t VALUES {};\n", tuples(s * 5..s * 5 + 5)))
        .collect();
    let shared: String = (0..4)
        .map(|s| {
            let (first, second) = (tuples(s * 5..s * 5 + 3), tuples(s * 5 + 3..s * 5 + 5));
            format!("INSERT INTO public.t VALUES {first}; INSERT INTO public.t VALUES {second};\n")
        })
        .collect();
    let open: String = (0..4)
        .map(|s| {
            let (head, tail) = (tuples(s * 5..s * 5 + 2), tuples(s * 5 + 3..s * 5 + 5));
            let id = s * 5 + 2;
            format!("INSERT INTO public.t VALUES {head}, ({id}, 'v\n{id}'), {tail};\n")
        })
        .collect();
    for statements in [one_line, shared, open] {
        let text =
            format!("CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n{statements}");
        let (d1, d2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for dump in [written(d1.path(), &text).await, written_grouped(d2.path(), &text, 64).await] {
            let t = dump_table(&dump, "public.t");
            let plan = t.plan(ReadOptions::default(), QueryOptions::default(), &arranged(1));
            let plan = plan.unwrap();
            let schema = plan.resolved_schema().schema().clone();
            for stop_after in 1..20 {
                let mut stream = plan.in_file_order(1);
                let mut batches = Vec::new();
                for _ in 0..stop_after {
                    batches.push(stream.next().await.unwrap().unwrap());
                }
                let token = stream.resume_token();
                drop(stream);
                let mut resumed = plan.resume(token, 1).unwrap();
                while let Some(batch) = resumed.next().await {
                    batches.push(batch.unwrap());
                }
                let all = concat_batches(&schema, &batches).unwrap();
                let a = all.column_by_name("a").unwrap();
                let a: Vec<i32> =
                    a.as_primitive::<arrow::datatypes::Int32Type>().iter().flatten().collect();
                assert_eq!(a, (0..20).collect::<Vec<_>>(), "{text}\nstop after {stop_after}");
            }
        }
    }
}

/// `path` mapped at the data level, its row groups `size` bytes.
async fn grouped(path: &Path, size: u64) -> Dump {
    let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(path).unwrap());
    let request = StatisticsRequest {
        selection: StatisticsSelection::DATA,
        sizing: StatisticsSizing::Stated(RowGroupSize::new(size).unwrap()),
    };
    mapped(source, &request).await
}

/// **A filter its statistics prune by reads a run's rows as its block's**:
/// over row groups of a quarter and of a whole kibibyte, a sorted column's
/// `=`, `<` and `>` keep the rows its `COPY` reference's read keeps, and one
/// past every row none, serially and split, a run's kept groups each entered
/// at the checkpoint its first tuple is (`docs/design/decisions.md`, "D181",
/// "D185").
#[tokio::test]
async fn a_pruned_read_of_a_run_keeps_its_block_s_rows() {
    for size in [256, 1024] {
        let (reference, inserts) =
            (fixture(18, "statistics", "default"), fixture(18, "statistics", "inserts"));
        let (reference, inserts) = (grouped(&reference, size).await, grouped(&inserts, size).await);
        let run = inserts.index().blocks().find(|b| b.header.table == "ordered");
        let groups = run.and_then(|run| run.record.statistics.as_ref().map(|s| s.groups.len()));
        assert!(groups.is_some_and(|groups| groups > 2), "{groups:?}");
        assert!(run.is_some_and(|run| run.record.checkpoints.len() + 1 >= groups.unwrap()));
        let past = PredicateOp::Eq("100000".into());
        let ops = [
            PredicateOp::Eq("500".into()),
            PredicateOp::Lt("10".into()),
            PredicateOp::Gt("990".into()),
            PredicateOp::Gt("300".into()),
            past.clone(),
        ];
        for op in ops {
            let term = Predicate { column: "id".into(), op: op.clone() };
            let options = QueryOptions { filter: Expr::Term(term), ..Default::default() };
            let copy = dump_table(&reference, "public.ordered");
            let expected = read_split(&copy, options.clone(), 1).await.unwrap().0;
            assert_eq!(expected.num_rows() == 0, op == past, "{op:?}");
            for jobs in [1, 2, 3] {
                let table = dump_table(&inserts, "public.ordered");
                let (found, _) = read_split(&table, options.clone(), jobs).await.unwrap();
                assert_eq!(found, expected, "{size} {op:?} {jobs} jobs");
            }
        }
    }
}

/// `text` written to a dump in `dir` and mapped at the data level, its row
/// groups `size` bytes, each field PostgreSQL refuses gone past
/// ([`PostgresInvalidValues::Ignore`]).
async fn written_grouped(dir: &Path, text: &str, size: u64) -> Dump {
    let path = dir.join("dump.sql");
    std::fs::write(&path, text).unwrap();
    let local_file = LocalFileSource::open(&path).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let opened = CacheMode::DISABLED.open_source(source, &holdings).await.unwrap();
    let (read, ignore) = (ReadOptions::default(), PostgresInvalidValues::Ignore);
    let token = CancellationToken::new();
    let request = StatisticsRequest {
        selection: StatisticsSelection::DATA,
        sizing: StatisticsSizing::Stated(RowGroupSize::new(size).unwrap()),
    };
    let run = map_file(opened, read, &arranged(1), ignore, &request, &token).await.unwrap();
    Dump::mapped(run).await.unwrap()
}

/// **A refused field in a statement a cut falls inside still fails the
/// read, named by that statement's `;` line** (`docs/design/decisions.md`,
/// "D183"): the sub-stream holding its tuple reads on past its limit to the
/// statement's close, as a serial read does.
#[tokio::test]
async fn a_refused_field_fails_a_read_cut_inside_its_statement() {
    let tuples: Vec<String> = (0..200)
        .map(|i| if i == 10 { format!("\t(1, {i})") } else { format!("\t(true, {i})") })
        .collect();
    let statement = format!("INSERT INTO public.t VALUES\n{};\n", tuples.join(",\n"));
    let text = format!("CREATE TABLE public.t (\n    a boolean,\n    b integer\n);\n\n{statement}");
    let dir = tempfile::tempdir().unwrap();
    let dump = written_grouped(dir.path(), &text, 256).await;
    let table = dump_table(&dump, "public.t");
    let last = line_of(&text, &statement) + 200;
    for jobs in [1, 2, 4] {
        let refused = read_split(&table, QueryOptions::default(), jobs).await;
        let refused = refused.map(|(_, streams)| streams).expect_err("read");
        let Error::InsertFieldRefused { column, line, tuple, .. } = &refused else {
            panic!("{jobs} jobs: {refused}");
        };
        assert_eq!((column.as_str(), *line, *tuple), ("a", last, 11), "{jobs} jobs: {refused}");
    }
    let plan = table.plan(ReadOptions::default(), QueryOptions::default(), &arranged(4));
    assert!(plan.unwrap().len() > 1, "the run is cut");
}

/// **A run's `\v` statement is read as v17 reads it under a floor of 17 or
/// later, and refuses its table's read under a lower one** by its first
/// line, naming the floor that reads it (`docs/design/decisions.md`,
/// "D186"): serially and cut at its checkpoints, the `\v` a vertical tab.
/// A statement no floor reads still refuses under every one, by its own
/// line where a `\v` statement precedes it.
#[tokio::test]
async fn a_vertical_tab_run_reads_under_a_floor_of_17() {
    let statements: Vec<String> = (0..40)
        .map(|s| {
            let tuples: Vec<String> = (0..5)
                .map(|t| {
                    let id = s * 5 + t;
                    match s % 7 == 3 {
                        true => format!("({id}, E'v\\v{id}')"),
                        false => format!("({id}, 'v{id}')"),
                    }
                })
                .collect();
            format!("INSERT INTO public.t VALUES\n\t{};\n", tuples.join(",\n\t"))
        })
        .collect();
    let (first_vt, cast) = (&statements[3], "INSERT INTO public.u VALUES (2, 'x'::text);\n");
    let text = format!(
        "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
         CREATE TABLE public.u (\n    a integer,\n    b text\n);\n\n{}\
         INSERT INTO public.u VALUES (1, E'\\v');\n{cast}",
        statements.concat()
    );
    let expected: Vec<String> = (0..200)
        .map(|id| match (id / 5) % 7 == 3 {
            true => format!("v\u{b}{id}"),
            false => format!("v{id}"),
        })
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let dump = written_grouped(dir.path(), &text, 256).await;
    let (t, u) = (dump_table(&dump, "public.t"), dump_table(&dump, "public.u"));
    let floor = |major| QueryOptions {
        restoring_major_floor: MajorFloor::new(major).unwrap(),
        ..Default::default()
    };
    for major in [13, 16] {
        let refused = read_split(&t, floor(major), 1).await.expect_err("read");
        let Error::InsertStatementUnread { line, floor: reading, .. } = &refused else {
            panic!("{major}: {refused}");
        };
        assert_eq!((*line, *reading), (line_of(&text, first_vt), Some(17)), "{refused}");
        let refused = read_split(&u, floor(major), 1).await.expect_err("read");
        let vt = "INSERT INTO public.u VALUES (1";
        let Error::InsertStatementUnread { line, floor: Some(17), .. } = &refused else {
            panic!("{major}: {refused}");
        };
        assert_eq!(*line, line_of(&text, vt), "{refused}");
    }
    for major in [17, 18] {
        let mut cut = false;
        for jobs in [1, 2, 4] {
            let (read, streams) = read_split(&t, floor(major), jobs).await.unwrap();
            cut |= streams > 1;
            let b = read.column_by_name("b").unwrap().as_string_view();
            let b: Vec<&str> = b.iter().map(Option::unwrap).collect();
            assert_eq!(b, expected, "{major}, {jobs} jobs");
        }
        assert!(cut, "the run is cut");
        let refused = read_split(&u, floor(major), 1).await.expect_err("read");
        let Error::InsertStatementUnread { line, floor: None, .. } = &refused else {
            panic!("{major}: {refused}");
        };
        assert_eq!(*line, line_of(&text, cast), "{refused}");
    }
}

/// **A floor names a major the fixtures are generated at**, the oldest
/// standing for every one, so a major added to or dropped from them moves
/// [`MajorFloor`]'s bounds with it.
#[test]
fn a_floor_spans_the_majors_the_fixtures_are_generated_at() {
    let (oldest, newest) = (VERSIONS[0], VERSIONS[VERSIONS.len() - 1]);
    assert_eq!((MajorFloor::OLDEST.major(), MajorFloor::NEWEST.major()), (oldest, newest));
    assert_eq!(MajorFloor::default(), MajorFloor::OLDEST);
    for major in VERSIONS {
        assert_eq!(major.to_string().parse::<MajorFloor>().map(MajorFloor::major), Ok(major));
    }
    for refused in [oldest - 1, newest + 1] {
        assert!(MajorFloor::new(refused).is_err(), "{refused}");
    }
}
