//! **A read needing a block no pass has read is refused, saying so**
//! (`docs/design/decisions.md`, "D302"), and every table such a block names
//! is listed as a read one's is: each table of the partitions and inheritance
//! fixtures, under each mode, over a map listing some of its blocks unread;
//! and any table of a database whose TimescaleDB catalog is unread.

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use pgdt_codec::SchemaMode;
use pgdt_core::Error;
use pgdt_dump::ReadOptions;
use pgdt_io::{ByteRangeSource, LocalFileSource};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::{Block, DataBlock, DumpIndex, SpanBody};
use pgdt_query::{Dump, Inheritance, QueryOptions, TableSelector};

use common::{
    arranged, dump_over, fixture, inheritance_fixture, mapped, partitions_fixture, read, selector,
    timescaledb_fixture,
};

fn source(path: &Path) -> Arc<dyn ByteRangeSource> {
    Arc::new(LocalFileSource::open(path).unwrap())
}

/// `path`'s map whole, and that map with each block `unread` says listed as
/// no pass has read it.
async fn both(path: &Path, dir: &Path, unread: impl Fn(&Block) -> bool) -> (Dump, Dump) {
    let whole = mapped(source(path), &StatisticsRequest::DATA).await;
    let mut index: DumpIndex = whole.index().clone();
    for span in &mut index.spans {
        if let SpanBody::Data(DataBlock::Rows(block)) = &span.body
            && unread(block)
        {
            span.body = SpanBody::Data(DataBlock::Unread(block.unread()));
        }
    }
    let listed = dump_over(source(path), &index, dir).await.unwrap();
    (whole, listed)
}

/// What a plan of `table` over `dump` refuses for, and what its schema does,
/// which is the same.
fn refusal(dump: &Dump, table: &TableSelector, inheritance: Inheritance) -> Option<Error> {
    let table = dump.table(table).unwrap().expect("a listed table");
    let options = QueryOptions { inheritance, ..QueryOptions::default() };
    let schema = table.schema(&options).err();
    let plan = table.plan(ReadOptions::default(), options, &arranged(1)).err();
    assert_eq!(schema.map(|e| e.to_string()), plan.as_ref().map(|e| e.to_string()));
    plan
}

/// How many blocks `table`'s refused read needs that no pass has read.
fn not_read(refused: Option<Error>, table: &str) -> Option<usize> {
    match refused? {
        Error::BlocksNotRead { table: named, blocks } => {
            assert_eq!(named, table);
            Some(blocks)
        }
        other => panic!("{table}: refused otherwise: {other}"),
    }
}

/// **Every table is listed, and refused under each mode** where no block has
/// been read — one a whole map refuses, written through its root, for that.
#[tokio::test]
async fn a_map_of_unread_blocks_lists_every_table_and_refuses_each_read() {
    let mut refused = BTreeSet::new();
    for path in [
        inheritance_fixture(18, "default"),
        inheritance_fixture(18, "inserts"),
        partitions_fixture(18, "default"),
        partitions_fixture(18, "column-inserts"),
        partitions_fixture(18, "load-via-partition-root"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (whole, listed) = both(&path, dir.path(), |_| true).await;
        assert_eq!(listed.tables(), whole.tables(), "{}", path.display());
        for name in whole.tables() {
            for inheritance in [Inheritance::Descendants, Inheritance::Only] {
                let select = TableSelector::from(name);
                let shown = format!("{}: {name:?} {inheritance:?}", path.display());
                let as_whole = refusal(&whole, &select, inheritance);
                let found = refusal(&listed, &select, inheritance);
                match as_whole {
                    Some(Error::PartitionThroughRoot { .. }) => {
                        let found = found.map(|e| e.to_string());
                        assert_eq!(found, as_whole.map(|e| e.to_string()), "{shown}");
                    }
                    _ => {
                        let blocks = not_read(found, &name.qualified_name());
                        assert!(blocks.is_some_and(|blocks| blocks > 0), "{shown}: {blocks:?}");
                        refused.insert((name.qualified_name(), format!("{inheritance:?}")));
                    }
                }
            }
        }
    }
    assert!(refused.len() > 10, "{refused:?}");
}

/// **A read refuses for the blocks it needs alone**: one table unread leaves
/// each other's rows as they were, a parent's refused with its descendants
/// and read alone.
#[tokio::test]
async fn a_read_needing_no_unread_block_answers() {
    let dir = tempfile::tempdir().unwrap();
    let text = "CREATE TABLE public.p (\n    id integer\n);\n\n\
        CREATE TABLE public.c (\n)\nINHERITS (public.p);\n\n\
        CREATE TABLE public.other (\n    id integer\n);\n\n\
        COPY public.p (id) FROM stdin;\n1\n\\.\n\n\
        COPY public.c (id) FROM stdin;\n2\n\\.\n\n\
        COPY public.other (id) FROM stdin;\n3\n\\.\n\n";
    let path = dir.path().join("inherits.sql");
    std::fs::write(&path, text).unwrap();
    let (_, listed) = both(&path, dir.path(), |block| block.header.table == "c").await;
    let (with, alone) = (Inheritance::Descendants, Inheritance::Only);
    for (table, inheritance, rows) in [
        ("public.p", with, None),
        ("public.p", alone, Some("1")),
        ("public.c", with, None),
        ("public.c", alone, None),
        ("public.other", with, Some("3")),
        ("public.other", alone, Some("3")),
    ] {
        let found = listed.table(&selector(table)).unwrap().unwrap();
        for schema_mode in [SchemaMode::Typed, SchemaMode::Strings] {
            match (read(&found, schema_mode, inheritance).await, rows) {
                (Ok(read), Some(rows)) => assert_eq!(read, [rows], "{table} {inheritance:?}"),
                (Err(Error::BlocksNotRead { table: named, blocks: 1 }), None) => {
                    assert_eq!(named, table);
                }
                (other, _) => panic!("{table} {inheritance:?}: {other:?}"),
            }
        }
    }
}

/// **A partitioned table read alone needs the blocks its columns are settled
/// from**, its partitions', though it reads no row of them (I93).
#[tokio::test]
async fn a_partitioned_table_read_alone_needs_its_partitions_columns() {
    let dir = tempfile::tempdir().unwrap();
    let text = "CREATE TABLE public.r (\n    id integer\n)\nPARTITION BY RANGE (id);\n\n\
        CREATE TABLE public.r1 (\n    id integer\n);\n\n\
        ALTER TABLE ONLY public.r ATTACH PARTITION public.r1 FOR VALUES FROM (0) TO (9);\n\n\
        CREATE TABLE public.r2 (\n    id integer\n);\n\n\
        ALTER TABLE ONLY public.r ATTACH PARTITION public.r2 FOR VALUES FROM (9) TO (19);\n\n\
        COPY public.r1 (id) FROM stdin;\n1\n\\.\n\n\
        COPY public.r2 (id) FROM stdin;\n10\n\\.\n\n";
    let path = dir.path().join("partitioned.sql");
    std::fs::write(&path, text).unwrap();
    let root = selector("public.r");
    let (whole, listed) = both(&path, dir.path(), |_| true).await;
    assert!(refusal(&whole, &root, Inheritance::Only).is_none());
    assert_eq!(not_read(refusal(&listed, &root, Inheritance::Only), "public.r"), Some(2));
    let (_, listed) = both(&path, dir.path(), |block| block.header.table == "r2").await;
    assert!(refusal(&listed, &root, Inheritance::Only).is_none());
    let descendants = refusal(&listed, &root, Inheritance::Descendants);
    assert_eq!(not_read(descendants, "public.r"), Some(1));
}

/// **A database whose TimescaleDB catalog is unread refuses every read**,
/// nothing saying which rows are compressed, and one that is no TimescaleDB
/// database's reads what it has.
#[tokio::test]
async fn an_unread_timescaledb_catalog_refuses_each_table_of_its_database() {
    let in_catalog = |block: &Block| block.header.schema.as_deref() == Some("_timescaledb_catalog");
    for version in [13, 15, 18] {
        let dir = tempfile::tempdir().unwrap();
        let path = timescaledb_fixture(version, "default");
        let (whole, listed) = both(&path, dir.path(), in_catalog).await;
        assert_eq!(listed.tables(), whole.tables());
        for name in whole.tables() {
            let select = TableSelector::from(name);
            let refused = refusal(&listed, &select, Inheritance::Descendants);
            let blocks = not_read(refused, &name.qualified_name());
            assert!(blocks.is_some_and(|blocks| blocks > 3), "{version}: {name:?}: {blocks:?}");
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let (_, listed) = both(&fixture(18, "types", "default"), dir.path(), in_catalog).await;
    assert_eq!(listed.index().unread().count(), 0);
}
