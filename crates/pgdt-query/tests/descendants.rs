//! A table read with its descendants, and alone, held to the server's
//! answers over a restore of the same dump (`docs/design/decisions.md`,
//! "D130", "D131", "D132"): every table the restore holds, `INHERITS`
//! children and partitions alike, listed and read as `SELECT … FROM <table>`
//! and `SELECT … FROM ONLY <table>` read it — over a complete map and by a
//! cold query's pass — or refused where a `--load-via-partition-root` dump
//! writes its rows through its root (`KD158`), a partitioned table read alone
//! reading none (I93) — an `INSERT` run's rows among them; and a read whose
//! filter prunes a descendant whole reading none of its bytes.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use futures::StreamExt;
use pgdt_codec::SchemaMode;
use pgdt_core::{Error, Position};
use pgdt_dump::ReadOptions;
use pgdt_io::OwnedSource;
use pgdt_io::{ByteRangeSource, LocalFileSource, Parallelism};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::{DiagnosticKind, Sortedness, TableName};
use pgdt_query::{
    Dump, DynamicFilter, Expr, Inheritance, Predicate, PredicateOp, QueryOptions, RowEvaluation,
    TableSelector,
};

use common::{
    Answer, Cold, INSERT_FLAG_SETS, Reading, VERSIONS, answers, arranged, arranged_as,
    inheritance_fixture, mapped, partitions_fixture, read, rows_of, sweep_request,
};

const FLAG_SETS: [&str; 2] = ["default", "load-via-partition-root"];

/// Tables whose columns are all generated: the server computes them, and a
/// dump carries no value of one (I5), so a read here has none to answer.
const GENERATED: [&str; 1] = ["public.derived"];

fn source(path: &Path) -> OwnedSource {
    LocalFileSource::open(path).unwrap().into()
}

/// The mode a query reads a table in as the server read it.
fn inheritance(reading: Reading) -> Inheritance {
    match reading {
        Reading::Descendants => Inheritance::Descendants,
        Reading::Only => Inheritance::Only,
    }
}

/// The listed table `qualified` names, in the one database a plain dump has.
fn listed<'a>(dump: &'a Dump, qualified: &str) -> &'a TableName {
    dump.tables()
        .iter()
        .find(|name| name.qualified_name() == qualified)
        .unwrap_or_else(|| panic!("{qualified} is not listed: {:?}", dump.tables()))
}

/// Every table `path`'s restore answers, read each way the server read it
/// over a complete map in both schema modes and held to the server's rows
/// and its summary's count; the names of those refused as written through
/// their partition root, under each mode.
async fn held_to_answers(path: &Path) -> BTreeMap<Reading, BTreeSet<String>> {
    let answers = answers(path);
    assert!(answers.restore_errors.is_empty(), "{}: {:?}", path.display(), answers.restore_errors);
    let dump = mapped(source(path), &StatisticsRequest::DATA).await;
    let (through, named) = through_root_findings(&dump);
    let mut refused: BTreeMap<Reading, BTreeSet<String>> = BTreeMap::new();
    for ((qualified, reading), answer) in &answers.tables {
        let Answer::Rows(expected) = answer else {
            panic!("{}: {qualified} is refused by the server: {answer:?}", path.display());
        };
        let name = listed(&dump, qualified);
        if GENERATED.contains(&qualified.as_str()) {
            continue;
        }
        let table = dump.table(&TableSelector::from(name)).unwrap().unwrap();
        let inheritance = inheritance(*reading);
        for schema_mode in [SchemaMode::Typed, SchemaMode::Strings] {
            let at = format!("{} {qualified} {reading:?} {schema_mode:?}", path.display());
            match read(&table, schema_mode, inheritance).await {
                Ok(rows) => assert_eq!(&rows, expected, "{at}"),
                Err(Error::PartitionThroughRoot { table, root, header_offsets, .. }) => {
                    assert_eq!(&table, qualified);
                    let found = through.get(&root).unwrap_or_else(|| panic!("{at}: no finding"));
                    let named = header_offsets.iter().all(|offset| found.contains(offset));
                    assert!(named, "{at}: {header_offsets:?} beyond {found:?}");
                    refused.entry(*reading).or_default().insert(table);
                    continue;
                }
                Err(error) => panic!("{at}: {error}"),
            }
            let options = QueryOptions { schema_mode, inheritance, ..QueryOptions::default() };
            let summary = table.summary(&options).unwrap();
            assert_eq!(summary.rows, expected.len() as u64, "{at}");
            // A table read alone keeps the columns it reads with its
            // descendants (`docs/design/decisions.md`, "D132"), and no
            // descendant here moves a type.
            let through = QueryOptions { inheritance: Inheritance::Descendants, ..options.clone() };
            if let Ok(schema) = table.schema(&through) {
                assert_eq!(table.schema(&options).unwrap().schema(), schema.schema(), "{at}");
            }
        }
    }
    // A finding names every partition refused alone, and a root above every
    // table refused with its descendants.
    let at = path.display();
    assert_eq!(refused.get(&Reading::Only).cloned().unwrap_or_default(), named, "{at}");
    let ddl = &dump.index().metadata.as_ref().unwrap().databases[0];
    for table in refused.get(&Reading::Descendants).into_iter().flatten() {
        let below = through.keys().any(|root| ddl.descendants(root).contains(&table.as_str()));
        assert!(below, "{at}: {table} is below no root a finding names: {through:?}");
    }
    refused
}

/// **The map's finding of each partition root rows are written through**:
/// each root's blocks' offsets, which are exactly those of the blocks
/// marked written through it, and every partition the findings name.
fn through_root_findings(dump: &Dump) -> (BTreeMap<String, Vec<Position>>, BTreeSet<String>) {
    let (mut through, mut named) = (BTreeMap::new(), BTreeSet::new());
    for diagnostic in &dump.index().diagnostics {
        let DiagnosticKind::PartitionsThroughRoot { database, root, header_offsets, partitions } =
            diagnostic.kind()
        else {
            continue;
        };
        assert_eq!(*database, None, "{root}");
        let marked: Vec<Position> = dump
            .index()
            .blocks()
            .filter(|b| b.partition_root.is_some() && b.header.qualified_name() == *root)
            .map(|b| b.address.header())
            .collect();
        assert_eq!(*header_offsets, marked, "{root}");
        named.extend(partitions.clone().unwrap_or_else(|| panic!("{root}: a TOC names each")));
        assert!(through.insert(root.clone(), header_offsets.clone()).is_none(), "{root}");
    }
    (through, named)
}

/// The tables `names` names, each `public.`.
fn public(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| format!("public.{name}")).collect()
}

/// The refusals expected of a dump under each mode: `descendants` read with
/// them, `only` alone, neither entry where nothing refuses.
fn expected(descendants: &[&str], only: &[&str]) -> BTreeMap<Reading, BTreeSet<String>> {
    [(Reading::Descendants, public(descendants)), (Reading::Only, public(only))]
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .collect()
}

/// The inheritance schema: every table answers as its restore does — three
/// levels of `INHERITS` with rows at each, a child in another schema, a
/// child of two parents read under both, a child's own column projected
/// away, and a partitioned table, which holds no block, read through a
/// partition itself partitioned, and read alone as empty — and under
/// `--load-via-partition-root` every table below the root refuses read with
/// its descendants while the root reads whole; read alone, each leaf
/// refuses, and the root and the partitioned table below it read empty
/// (I93).
#[tokio::test]
async fn an_inherited_table_reads_its_descendants_as_its_restore_does() {
    let leaves = ["reading_2020_north", "reading_2020_south", "reading_2021"];
    let below_root: Vec<&str> = leaves.iter().copied().chain(["reading_2020"]).collect();
    for version in VERSIONS {
        for flag_set in FLAG_SETS {
            let refused = held_to_answers(&inheritance_fixture(version, flag_set)).await;
            let expected = match flag_set {
                "default" => expected(&[], &[]),
                _ => expected(&below_root, &leaves),
            };
            assert_eq!(refused, expected, "{version} {flag_set}");
        }
    }
}

/// The partitions schema: each root reads its partitions, and alone reads
/// none, those whose partitions' rows `pg_dump` wrote through them included
/// (I93), and the only tables refused, either way, are partitions whose rows
/// it wrote through their root — by the flag, or forced for a hash key on an
/// enum.
#[tokio::test]
async fn a_partitioned_table_reads_its_partitions_as_its_restore_does() {
    let forced =
        ["feel_a", "feel_z", "shuffle_a", "shuffle_z", "spread_a", "spread_z", "swap_a", "swap_z"];
    let by_flag = ["evt_a", "evt_z"];
    for version in VERSIONS {
        for flag_set in FLAG_SETS {
            let path = partitions_fixture(version, flag_set);
            let refused = held_to_answers(&path).await;
            let mut through: Vec<&str> = forced.to_vec();
            if flag_set != "default" {
                through.extend(by_flag);
            }
            assert_eq!(refused, expected(&through, &through), "{version} {flag_set}");
        }
    }
}

/// A cold query's pass reads what a complete map's table reads, in either
/// mode: a parent runs to the end of the file for its descendants' blocks, a
/// partitioned table holding none is found by its descendants', and a
/// partition written through its root refuses.
#[tokio::test]
async fn a_cold_query_reads_a_table_s_descendants() {
    for version in VERSIONS {
        for flag_set in FLAG_SETS {
            let path = inheritance_fixture(version, flag_set);
            let answers = answers(&path);
            for ((qualified, reading), answer) in &answers.tables {
                let Answer::Rows(expected) = answer else { unreachable!() };
                let cold = Cold::default();
                let table = cold.table(source(&path), qualified, SchemaMode::Typed).await;
                let table = table.unwrap().unwrap_or_else(|| panic!("{qualified} not found cold"));
                let at = format!("{version} {flag_set} {qualified} {reading:?}");
                match read(&table, SchemaMode::Typed, inheritance(*reading)).await {
                    Ok(rows) => assert_eq!(&rows, expected, "{at}"),
                    Err(Error::PartitionThroughRoot { .. }) => {
                        assert_ne!(flag_set, "default", "{at}");
                    }
                    Err(error) => panic!("{at}: {error}"),
                }
            }
        }
    }
}

/// A filter or a projection naming a descendant's own column refuses a read
/// of its parent, as the server's would — the column is not the parent's,
/// though every row read from the descendant's block carries it.
#[tokio::test]
async fn a_descendant_s_own_column_is_not_its_parent_s() {
    let path = inheritance_fixture(18, "default");
    let dump = mapped(source(&path), &StatisticsRequest::DATA).await;
    let animal = dump.table(&TableSelector::named("animal").in_schema("public")).unwrap().unwrap();
    let projected =
        QueryOptions { projection: Some(vec!["breed".into()]), ..QueryOptions::default() };
    assert!(matches!(
        animal.plan(ReadOptions::default(), projected, &pgdt_fixtures::arranged(1)).map(|_| ()),
        Err(Error::UnknownProjectionColumn { column, .. }) if column == "breed"
    ));
    let breed = Predicate { column: "breed".into(), op: PredicateOp::IsNotNull };
    let filtered = QueryOptions { filter: Expr::Term(breed), ..QueryOptions::default() };
    assert!(matches!(
        animal.plan(ReadOptions::default(), filtered, &pgdt_fixtures::arranged(1)).map(|_| ()),
        Err(Error::UnknownPredicateColumn { column, .. }) if column == "breed"
    ));
    let pet = dump.table(&TableSelector::named("pet").in_schema("public")).unwrap().unwrap();
    let schema = pet.schema(&QueryOptions::default()).unwrap();
    let names: Vec<&str> = schema.schema().fields().iter().map(|f| f.name().as_str()).collect();
    assert_eq!(names, ["owner"]);
}

/// **A table's `INSERT` runs are read as its `COPY` blocks are**
/// (`docs/design/decisions.md`, "D185"), over a complete map and by a cold
/// query's pass alike: every table of `path` answering rows answers its
/// restore — a table of no rows listed by its run of no rows, and one
/// unlisted answering none ("D174") — but where it reads rows a run writes
/// through a partition root, refused as a block's are (`KD158`), or a value
/// its column's type refuses, which its restore refused too: each partition
/// a run is written through its root for, read either way, and each table
/// such a value refuses, and how it is read. The map's findings name each
/// such partition (`docs/design/decisions.md`, "D136").
async fn runs_read(path: &Path) -> BTreeSet<(String, Reading)> {
    let answers = answers(path);
    // `shuffle`'s refused field kept unkeyed (`common::sweep_request`).
    let dump = mapped(source(path), &sweep_request(path)).await;
    let runs = dump.index().listed().filter(|(_, block, _)| block.syntax().is_insert());
    let mut through = BTreeSet::new();
    for (_, run, held) in runs {
        if let Some(held) = held.filter(|_| run.partition_root().is_some()) {
            through.insert((held.qualified_name(), Reading::Descendants));
            through.insert((held.qualified_name(), Reading::Only));
        }
    }
    // The map's findings name every partition a run is written through
    // its root for, each root's runs among its blocks.
    let (_, named) = through_root_findings(&dump);
    let held: BTreeSet<String> = through.iter().map(|(table, _)| table.clone()).collect();
    assert_eq!(named, held, "{}", path.display());
    let (mut refused, mut decoded) = (BTreeSet::new(), BTreeSet::new());
    for ((qualified, reading), answer) in &answers.tables {
        let Answer::Rows(expected) = answer else { unreachable!() };
        let at = format!("{} {qualified} {reading:?}", path.display());
        let Some(name) = dump.tables().iter().find(|name| name.qualified_name() == *qualified)
        else {
            assert!(expected.is_empty(), "{at}: unlisted");
            continue;
        };
        if GENERATED.contains(&qualified.as_str()) {
            continue;
        }
        let complete = dump.table(&TableSelector::from(name)).unwrap().unwrap();
        let cold = Cold::default().table(source(path), qualified, SchemaMode::Typed).await;
        let cold = cold.unwrap().unwrap_or_else(|| panic!("{at}: not found cold"));
        for (how, table) in [("complete", &complete), ("cold", &cold)] {
            match read(table, SchemaMode::Typed, inheritance(*reading)).await {
                Ok(rows) => assert_eq!(&rows, expected, "{at} {how}"),
                Err(Error::PartitionThroughRoot { table, .. }) => {
                    assert_eq!(&table, qualified, "{at} {how}");
                    refused.insert((table, *reading));
                }
                Err(Error::FieldDecode { table, .. }) if !answers.restore_errors.is_empty() => {
                    decoded.insert((table, *reading));
                }
                Err(error) => panic!("{at} {how}: {error}"),
            }
        }
    }
    let at = path.display();
    assert_eq!(refused, through, "{at}");
    assert!(decoded.iter().all(|(table, _)| table == "public.shuffle"), "{at}: {decoded:?}");
    refused.into_iter().chain(decoded).collect()
}

/// Every `INSERT` set of the inheritance and partitions schemas, at every
/// routine major: no table reads short of its restore, and each refused is
/// refused in the `COPY` set's `--load-via-partition-root` sibling too.
#[tokio::test]
async fn a_table_s_insert_runs_read_as_its_restore_holds_them() {
    for version in VERSIONS {
        for flag_set in INSERT_FLAG_SETS {
            let refused = runs_read(&inheritance_fixture(version, flag_set)).await;
            assert!(refused.is_empty(), "{version} {flag_set}: {refused:?}");
            let refused = runs_read(&partitions_fixture(version, flag_set)).await;
            assert!(!refused.is_empty(), "{version} {flag_set}");
        }
    }
}

/// **A parent whose descendant's rows are a run reads them with its own**:
/// `kennel.puppy`'s block made a run in the `COPY` dump, every reading
/// answering its restore.
#[tokio::test]
async fn a_descendant_s_run_is_read_with_its_parent() {
    let path = inheritance_fixture(18, "default");
    let copy =
        "COPY kennel.puppy (id, name, legs, breed, weeks) FROM stdin;\n5\tbit\t4\tpug\t8\n\\.\n";
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches(copy).count(), 1);
    let text = text.replace(copy, "INSERT INTO kennel.puppy VALUES (5, 'bit', 4, 'pug', 8);\n");
    let dir = tempfile::tempdir().unwrap();
    let mixed = dir.path().join("mixed.sql");
    std::fs::write(&mixed, text).unwrap();
    let dump = mapped(source(&mixed), &StatisticsRequest::DATA).await;
    let runs = dump.index().blocks().filter(|block| block.syntax.is_insert());
    assert_eq!(runs.count(), 1);
    for ((qualified, reading), answer) in &answers(&path).tables {
        let Answer::Rows(expected) = answer else { unreachable!() };
        if GENERATED.contains(&qualified.as_str()) {
            continue;
        }
        let complete = dump.table(&common::selector(qualified)).unwrap().unwrap();
        let cold = Cold::default().table(source(&mixed), qualified, SchemaMode::Typed).await;
        let cold = cold.unwrap().unwrap();
        for (how, table) in [("complete", &complete), ("cold", &cold)] {
            let at = format!("{qualified} {reading:?} {how}");
            let rows = read(table, SchemaMode::Typed, inheritance(*reading)).await;
            assert_eq!(&rows.unwrap_or_else(|e| panic!("{at}: {e}")), expected, "{at}");
        }
    }
}

/// The partitions written through their root in another column order than
/// it, as each partition's DDL declares them: `shuffle_z` refused where a
/// value does not fit its root column, `swap`'s two leaves swapping two text
/// columns.
const REORDERED: [(&str, &[&str], &[&str]); 3] = [
    ("public.shuffle_z", &["id", "m", "note"], &["note", "m", "id"]),
    ("public.swap_a", &["id", "m", "a", "b"], &["id", "m", "b", "a"]),
    ("public.swap_z", &["id", "m", "a", "b"], &["id", "m", "b", "a"]),
];

/// A reordered partition's finding: its root's columns, its own, and its
/// runs' offsets.
type Reordered = (Vec<String>, Vec<String>, Vec<Position>);

/// **A plain run through a root in another order is warned of, a named one
/// is not** (I101): in every plain `INSERT` set of the partitions schema at
/// every major, each partition of [`REORDERED`] whose run holds rows has one
/// finding naming its root, both orders and those runs, and nothing else
/// has one, in a `--column-inserts` set or a `COPY` set; and wherever a
/// value fits, the restore holds it in the root's column, `swap`'s plain
/// sets answering its `COPY` set's rows with `a` and `b` swapped.
#[tokio::test]
async fn a_partition_written_through_its_root_in_another_order_is_warned_of() {
    let swapped = |rows: &[String]| {
        let mut rows: Vec<String> = rows
            .iter()
            .map(|row| {
                let mut fields: Vec<&str> = row.split('\t').collect();
                fields.swap(2, 3);
                fields.join("\t")
            })
            .collect();
        rows.sort();
        rows
    };
    for version in VERSIONS {
        let copy = answers(&partitions_fixture(version, "default"));
        for flag_set in INSERT_FLAG_SETS.into_iter().chain(FLAG_SETS) {
            let path = partitions_fixture(version, flag_set);
            let dump = mapped(source(&path), &StatisticsRequest::METADATA).await;
            let plain =
                !matches!(flag_set, "column-inserts" | "default" | "load-via-partition-root");
            let mut expected: BTreeMap<String, Reordered> = BTreeMap::new();
            for (_, run, held) in dump.index().listed() {
                let run = run.read().expect("a map the pass read whole");
                let held = held.map(|held| held.qualified_name());
                let found = REORDERED.iter().find(|(name, ..)| Some(*name) == held.as_deref());
                let Some((partition, root, own)) = found.filter(|_| plain) else { continue };
                if !run.syntax.is_insert() || run.record.row_count == 0 {
                    continue;
                }
                let owned = |columns: &[&str]| columns.iter().map(|c| c.to_string()).collect();
                let entry = expected
                    .entry(partition.to_string())
                    .or_insert_with(|| (owned(root), owned(own), Vec::new()));
                entry.2.push(run.address.header());
            }
            let at = format!("{version} {flag_set}");
            if plain {
                let swap = expected.keys().filter(|p| p.starts_with("public.swap_")).count();
                assert!(swap > 0, "{at}: no row of `swap` in a reordered leaf");
            }
            let mut found = BTreeMap::new();
            for diagnostic in &dump.index().diagnostics {
                let DiagnosticKind::PartitionColumnsReordered {
                    database,
                    root,
                    partition,
                    root_columns,
                    partition_columns,
                    header_offsets,
                } = diagnostic.kind()
                else {
                    continue;
                };
                assert_eq!(*database, None, "{at}");
                assert_eq!(Some(root.as_str()), partition.rsplit_once('_').map(|(r, _)| r));
                let finding =
                    (root_columns.clone(), partition_columns.clone(), header_offsets.clone());
                assert!(found.insert(partition.clone(), finding).is_none(), "{at}: {partition}");
            }
            assert_eq!(found, expected, "{at}");
            if plain {
                let answered = answers(&path);
                for reading in [Reading::Descendants, Reading::Only] {
                    let key = ("public.swap".to_string(), reading);
                    let (Answer::Rows(rows), Answer::Rows(reference)) =
                        (&answered.tables[&key], &copy.tables[&key])
                    else {
                        unreachable!()
                    };
                    assert_eq!(*rows, swapped(reference), "{at} {reading:?}");
                }
            }
        }
    }
}

/// `public.parent`, holding no row of its own, over an `INHERITS` child
/// `public.c<i>` per `days[i]`, five rows each — `id` `100·i` on, ascending
/// through the file, and `day` the child's own, one value a block.
fn descendants_dump(dir: &Path, days: &[i32]) -> std::path::PathBuf {
    let mut text =
        "CREATE TABLE public.parent (\n    id integer,\n    day integer\n);\n\n".to_string();
    for i in 0..days.len() {
        text += &format!("CREATE TABLE public.c{i:02} (\n)\nINHERITS (public.parent);\n\n");
    }
    for (i, day) in days.iter().enumerate() {
        text += &format!("COPY public.c{i:02} (id, day) FROM stdin;\n");
        for k in 0..5 {
            text += &format!("{}\t{day}\n", 100 * i + k);
        }
        text += "\\.\n\n";
    }
    let path = dir.join("descendants.sql");
    std::fs::write(&path, text).unwrap();
    path
}

/// A local file recording every range it serves.
struct Counting {
    inner: Arc<LocalFileSource>,
    reads: std::sync::Mutex<Vec<std::ops::Range<u64>>>,
}

impl Counting {
    fn open(path: &Path) -> Arc<Self> {
        let inner = Arc::new(LocalFileSource::open(path).unwrap());
        Arc::new(Self { inner, reads: std::sync::Mutex::new(Vec::new()) })
    }

    /// It, paired with its file's owner.
    fn owned(self: &Arc<Self>) -> OwnedSource {
        OwnedSource::built(Arc::clone(&self.inner)).wrap(|_| Arc::clone(self) as _)
    }

    /// The ranges served since the last call.
    fn taken(&self) -> Vec<std::ops::Range<u64>> {
        std::mem::take(&mut *self.reads.lock().unwrap())
    }
}

impl ByteRangeSource for Counting {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>,
    > {
        self.reads.lock().unwrap().push(offset..offset + len as u64);
        self.inner.read_range(offset, len)
    }

    /// The file's own advice, without which a split query is one sub-stream.
    fn partitions(
        &self,
        range: std::ops::Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> pgdt_io::Partitioning {
        self.inner.partitions(range, chunk, budget)
    }

    fn extent(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<pgdt_io::Extent>> + Send + '_>,
    > {
        self.inner.extent()
    }

    fn modified(
        &self,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = pgdt_core::Result<Option<std::time::SystemTime>>>
                + Send
                + '_,
        >,
    > {
        self.inner.modified()
    }
}

/// A dynamic filter whose state never moves.
struct Fixed(Arc<Expr>);

impl DynamicFilter for Fixed {
    fn generation(&self) -> u64 {
        0
    }

    fn current(&self) -> (u64, Arc<Expr>) {
        (0, Arc::clone(&self.0))
    }
}

/// `day = <day>`.
fn day_is(day: i32) -> Expr {
    Expr::Term(Predicate { column: "day".into(), op: PredicateOp::Eq(day.to_string()) })
}

/// Every row of `streams`, drained, each as its fields' text, sorted.
async fn drained(streams: Vec<pgdt_query::TableStream<'static>>) -> Vec<Vec<Option<String>>> {
    let mut rows = Vec::new();
    for mut stream in streams {
        while let Some(batch) = stream.next().await {
            rows.extend(rows_of(&batch.unwrap()));
        }
    }
    rows.sort();
    rows
}

/// **A parent's read reads no byte of a descendant its statistics prune
/// whole**, header included, split and serially, and when a dynamic filter's
/// state prunes it at the first poll — answering the rows a read consulting
/// no statistics answers, which reads every descendant.
#[tokio::test]
async fn a_descendant_pruned_whole_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let days: Vec<i32> = (0..24).collect();
    let source = Counting::open(&descendants_dump(dir.path(), &days));
    let dump = mapped(source.owned(), &StatisticsRequest::DATA).await;
    let table = dump.table(&common::selector("public.parent")).unwrap().unwrap();
    let blocks: Vec<_> = dump.index().blocks().map(|b| b.address.clone()).collect();
    assert_eq!(blocks.len(), days.len());
    let kept = &blocks[7];
    let others: Vec<std::ops::Range<u64>> = blocks
        .iter()
        .filter(|address| address.id() != kept.id())
        .map(|address| address.header_offset..address.end_offset)
        .collect();
    let touched = |reads: &[std::ops::Range<u64>]| {
        others
            .iter()
            .filter(|block| {
                reads.iter().any(|read| read.start < block.end && block.start < read.end)
            })
            .count()
    };
    source.taken();

    let read = ReadOptions::default();
    let split = arranged_as(Parallelism::workers(3, 1 << 30));
    let options = |filter: Expr, use_statistics| QueryOptions {
        filter,
        use_statistics,
        ..QueryOptions::default()
    };
    let unpruned = table.plan(read, options(day_is(7), false), &split).unwrap();
    let expected = drained(vec![unpruned.in_file_order(8192)]).await;
    assert_eq!(expected.len(), 5);
    assert_eq!(touched(&source.taken()), others.len(), "unpruned, every descendant is read");

    let pruned = table.plan(read, options(day_is(7), true), &split).unwrap();
    let streams = (0..pruned.len()).map(|i| pruned.stream(i, 8192)).collect();
    assert_eq!(drained(streams).await, expected, "split");
    assert_eq!(touched(&source.taken()), 0, "split");
    let serial = table.plan(read, options(day_is(7), true), &arranged(1)).unwrap();
    assert_eq!(drained(vec![serial.in_file_order(8192)]).await, expected, "serial");
    assert_eq!(touched(&source.taken()), 0, "serial");

    let unfiltered = Arc::new(table.plan(read, options(Expr::default(), true), &split).unwrap());
    let dynamic = unfiltered.under(Arc::new(Fixed(Arc::new(day_is(7)))), RowEvaluation::Off);
    let streams = (0..unfiltered.len()).map(|i| dynamic.stream(i, 8192)).collect();
    assert_eq!(drained(streams).await, expected, "dynamic");
    assert_eq!(touched(&source.taken()), 0, "dynamic");
}

/// **An order is declared across a descendant pruned whole between two in
/// order**: `day` is 0, 50 and 2 in file order, so read whole the second
/// block breaks the order, and under `day < 10`, which prunes it whole, the
/// one partition reads the first and the third alone, ascending.
#[tokio::test]
async fn an_order_is_declared_across_a_descendant_pruned_whole() {
    let dir = tempfile::tempdir().unwrap();
    let path = descendants_dump(dir.path(), &[0, 50, 2]);
    let dump = mapped(source(&path), &StatisticsRequest::DATA).await;
    let table = dump.table(&common::selector("public.parent")).unwrap().unwrap();
    let below = Expr::Term(Predicate { column: "day".into(), op: PredicateOp::Lt("10".into()) });
    let order = |use_statistics| {
        let options =
            QueryOptions { filter: below.clone(), use_statistics, ..QueryOptions::default() };
        let plan = table.plan(ReadOptions::default(), options, &arranged(1)).unwrap();
        assert_eq!(plan.len(), 1);
        plan.orders()[1]
    };
    assert_eq!(order(false), Sortedness::Unsorted);
    assert_eq!(order(true), Sortedness::Ascending);
}
