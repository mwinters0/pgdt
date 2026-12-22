//! **A table read out of a directory archive is its plain twin's**
//! (`docs/design/decisions.md`, "D309", "D313"): every table of every generated
//! directory, as `pg_dump` wrote it and its files decompressed by hand, cold and
//! over a complete map, read by one reader and by as many as its blocks are cut
//! for; and over one
//! whose file is missing or short, every other table answering and that one
//! refused by its own file, with a cache and with none.

mod common;

use std::path::Path;

use arrow::array::RecordBatch;
use arrow::compute::concat_batches;
use futures::StreamExt;
use pgdt_codec::SchemaMode;
use pgdt_core::{ArchiveRefusal, Error, NotWhole};
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheMode, colocated_path};
use pgdt_io::{DirectorySource, LocalFileSource};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_query::{Dump, Inheritance, QueryOptions, Table, TableSelector};

use common::{
    Cold, all_directories, arranged, decompressed_directory, directory_fixture, mapped,
    sandboxed_directory, sweep_request,
};

fn directory(path: &Path) -> pgdt_io::OwnedSource {
    DirectorySource::open(path).unwrap().into()
}

/// Every row of `table` under `inheritance`, in file order, read by `jobs`
/// readers, as one batch, or which refusal the read made.
async fn outcome(
    table: &Table,
    inheritance: Inheritance,
    jobs: usize,
) -> Result<RecordBatch, String> {
    let read = async {
        let options = QueryOptions { inheritance, ..QueryOptions::default() };
        let read = ReadOptions::default().with_chunk_size(1 << 10);
        let plan = table.plan(read, options, &arranged(jobs))?;
        let batches: Vec<_> = plan.in_file_order(8192).collect().await;
        let batches = batches.into_iter().collect::<pgdt_core::Result<Vec<RecordBatch>>>()?;
        let schema = plan.resolved_schema().schema().clone();
        Ok::<_, Error>(concat_batches(&schema, &batches).unwrap())
    };
    read.await.map_err(|error| {
        let debug = format!("{error:?}");
        debug.split([' ', '(', '{']).next().unwrap().to_owned()
    })
}

fn names(dump: &Dump) -> Vec<String> {
    dump.tables().iter().map(|name| name.qualified_name()).collect()
}

fn select(name: &pgdt_model::TableName) -> TableSelector {
    TableSelector::named(&name.table)
        .in_schema(name.schema.clone().expect("every fixture's table has a schema"))
}

/// **Each table of each directory answers as its plain twin's does**, as
/// written and decompressed, cold and over its whole map, by one reader and by
/// four.
#[tokio::test]
async fn every_table_of_a_directory_reads_as_its_plain_twin_s() {
    let (mut tables, mut rows) = (0, 0);
    let written = all_directories()
        .into_iter()
        .flat_map(|fixture| [(fixture.clone(), false), (fixture, true)]);
    for ((fixture, _, twin), decompressed) in written {
        let (_dir, path) = match decompressed {
            true => decompressed_directory(&fixture, "a.dir"),
            false => sandboxed_directory(&fixture, "a.dir"),
        };
        let request = sweep_request(&twin);
        let plain =
            mapped(pgdt_io::OwnedSource::from(LocalFileSource::open(&twin).unwrap()), &request)
                .await;
        let whole = mapped(directory(&path), &request).await;
        assert_eq!(names(&whole), names(&plain), "{}", fixture.display());
        for name in plain.tables() {
            let qualified = name.qualified_name();
            let cold = Cold::default();
            let cold = cold.table(directory(&path), &qualified, SchemaMode::Typed).await;
            let read = [cold.unwrap().unwrap(), whole.table(&select(name)).unwrap().unwrap()];
            let expected = plain.table(&select(name)).unwrap().unwrap();
            for inheritance in [Inheritance::Descendants, Inheritance::Only] {
                let at =
                    format!("{} ({decompressed}): {qualified}, {inheritance:?}", fixture.display());
                let expected = outcome(&expected, inheritance, 1).await;
                for (table, jobs) in read.iter().flat_map(|table| [(table, 1), (table, 4)]) {
                    assert_eq!(outcome(table, inheritance, jobs).await, expected, "{at}, {jobs}");
                }
                rows += expected.map_or(0, |read| read.num_rows());
            }
            tables += 1;
        }
    }
    assert!(tables > 600 && rows > 40_000, "{tables}, {rows}");
}

/// **Over a directory one of whose files is missing or short, a query of
/// another table answers, and one of its own table is refused by its file**,
/// with a cache and with none.
#[tokio::test]
async fn a_query_of_a_directory_not_whole_answers_what_is_whole() {
    let (mut answered, mut refused) = (0, 0);
    let fixture = directory_fixture(16, "edge_cases", "directory-uncompressed");
    let whole = mapped(directory(&fixture), &StatisticsRequest::default()).await;
    let index = whole.index();
    let archive = index.archive.as_deref().unwrap();
    let held: Vec<_> = archive.entries.iter().filter(|entry| entry.name.table.is_some()).collect();
    for (damaged, entry) in held.iter().enumerate() {
        let name = entry.file.as_ref().unwrap().found.clone().unwrap();
        for (missing, cached) in [(true, true), (false, true), (false, false)] {
            let (_dir, path) = sandboxed_directory(&fixture, "a.dir");
            match missing {
                true => std::fs::remove_file(path.join(&name)).unwrap(),
                // Ended before its `\.`.
                false => {
                    let bytes = std::fs::read(path.join(&name)).unwrap();
                    let rows = bytes.windows(3).rposition(|w| w == b"\\.\n").unwrap();
                    std::fs::write(path.join(&name), &bytes[..rows]).unwrap();
                }
            }
            let cache = match cached {
                true => CacheMode::enabled(colocated_path(&path)),
                false => CacheMode::DISABLED,
            };
            let cold = Cold { cache, ..Cold::default() };
            for (nth, entry) in held.iter().enumerate() {
                let table = entry.name.table.as_deref().unwrap();
                let at = format!("{table}, {name} damaged, missing {missing}, cached {cached}");
                match cold.table(directory(&path), table, SchemaMode::Typed).await {
                    Ok(read) => {
                        assert_ne!(nth, damaged, "{at}");
                        let expected = whole.table(&common::selector(table)).unwrap().unwrap();
                        let inheritance = Inheritance::Only;
                        let read = outcome(&read.unwrap(), inheritance, 1).await;
                        assert_eq!(read, outcome(&expected, inheritance, 1).await, "{at}");
                        answered += 1;
                    }
                    Err(Error::ArchiveRefused(ArchiveRefusal::FileNotWhole {
                        entry,
                        file,
                        how,
                    })) => {
                        assert_eq!(nth, damaged, "{at}");
                        assert_eq!((entry.dump_id, &file), (held[damaged].name.dump_id, &name));
                        let expected = if missing { NotWhole::Missing } else { NotWhole::Short };
                        assert_eq!(how, expected, "{at}");
                        refused += 1;
                    }
                    Err(other) => panic!("{at}: {other}"),
                }
            }
        }
    }
    assert!(answered > 50 && refused > 10, "{answered}, {refused}");
}
