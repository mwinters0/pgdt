//! **A table read out of a `--format=tar` archive is its plain twin's**
//! (`docs/design/decisions.md`, "D314"): every table of every generated tar,
//! cold and over a complete map, read by one reader and by four; and over one
//! cut short, each table whose member is whole answering and every other
//! refused by the first entry the file ends inside, with a cache and with none.

mod common;

use std::path::Path;
use std::sync::Arc;

use arrow::array::RecordBatch;
use arrow::compute::concat_batches;
use futures::StreamExt;
use pgdt_codec::SchemaMode;
use pgdt_core::{ArchiveRefusal, Error};
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheMode, colocated_path};
use pgdt_io::{ByteRangeSource, LocalFileSource};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_query::{Dump, QueryOptions, Table};

use common::{Cold, all_tars, arranged, mapped, selector, sweep_request, tar_fixture, tar_members};

fn local(path: &Path) -> Arc<dyn ByteRangeSource> {
    Arc::new(LocalFileSource::open(path).unwrap())
}

/// Every row of `table`, in file order, read by `jobs` readers, as one batch,
/// or which refusal the read made.
async fn rows(table: &Table, jobs: usize) -> Result<RecordBatch, String> {
    let read = async {
        let read = ReadOptions::default().with_chunk_size(1 << 10);
        let plan = table.plan(read, QueryOptions::default(), &arranged(jobs))?;
        let batches: Vec<_> = plan.in_file_order(8192).collect().await;
        let batches = batches.into_iter().collect::<pgdt_core::Result<Vec<RecordBatch>>>()?;
        Ok::<_, Error>(concat_batches(plan.resolved_schema().schema(), &batches).unwrap())
    };
    read.await.map_err(|error| {
        let debug = format!("{error:?}");
        debug.split([' ', '(', '{']).next().unwrap().to_owned()
    })
}

fn names(dump: &Dump) -> Vec<String> {
    dump.tables().iter().map(|name| name.qualified_name()).collect()
}

/// **Each table of each tar answers as its plain twin's does**, cold and over
/// its whole map, by one reader and by four.
#[tokio::test]
async fn every_table_of_a_tar_reads_as_its_plain_twin_s() {
    let (mut tables, mut read) = (0, 0);
    for (tar, _, twin) in all_tars() {
        let request = sweep_request(&twin);
        let plain = mapped(local(&twin), &request).await;
        let whole = mapped(local(&tar), &request).await;
        assert_eq!(names(&whole), names(&plain), "{}", tar.display());
        for name in plain.tables() {
            let qualified = name.qualified_name();
            let at = format!("{}: {qualified}", tar.display());
            let cold = Cold::default().table(local(&tar), &qualified, SchemaMode::Typed).await;
            let own =
                [cold.unwrap().unwrap(), whole.table(&selector(&qualified)).unwrap().unwrap()];
            let expected = rows(&plain.table(&selector(&qualified)).unwrap().unwrap(), 1).await;
            for (table, jobs) in own.iter().flat_map(|table| [(table, 1), (table, 4)]) {
                assert_eq!(rows(table, jobs).await, expected, "{at}, {jobs}");
            }
            (tables, read) = (tables + 1, read + expected.map_or(0, |rows| rows.num_rows()));
        }
    }
    assert!(tables > 300 && read > 20_000, "{tables}, {read}");
}

/// **Over a tar cut short, a query of a table whose member is whole answers,
/// and one of any other is refused by its own entry**, with a cache saying
/// where it ends and with none.
#[tokio::test]
async fn a_query_of_a_cut_tar_answers_what_is_whole() {
    let (mut answered, mut refused) = (0, 0);
    let fixture = tar_fixture(16, "edge_cases", "tar");
    let bytes = std::fs::read(&fixture).unwrap();
    let whole = mapped(local(&fixture), &StatisticsRequest::default()).await;
    let index = whole.index();
    let archive = index.archive.as_deref().unwrap();
    let held: Vec<_> = archive.entries.iter().filter(|entry| entry.name.table.is_some()).collect();
    // Each table's member: where its header is.
    let mut headers = Vec::new();
    let mut at = 0u64;
    for (name, data) in tar_members(&bytes) {
        if let Some(entry) = held.iter().find(|entry| name == format!("{}.dat", entry.name.dump_id))
        {
            headers.push((at, Arc::clone(&entry.name)));
        }
        at += 512 + (data.len() as u64).next_multiple_of(512);
    }
    assert_eq!(headers.len(), held.len());
    for (cut_in, (header, cut)) in headers.iter().enumerate().skip(1) {
        for cached in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("a.tar");
            std::fs::write(&path, &bytes[..*header as usize + 3]).unwrap();
            let cache = match cached {
                true => CacheMode::enabled(colocated_path(&path)),
                false => CacheMode::DISABLED,
            };
            let cold = Cold { cache, ..Cold::default() };
            // The last first, so that its walk is what the rest are read over.
            for (nth, (_, entry)) in headers.iter().enumerate().rev() {
                let table = entry.table.as_deref().unwrap();
                let at = format!("{table}, cut in {cut}, cached {cached}");
                match cold.table(local(&path), table, SchemaMode::Typed).await {
                    Ok(read) => {
                        assert!(nth < cut_in, "{at}");
                        let expected = whole.table(&selector(table)).unwrap().unwrap();
                        let (read, expected) = (read.unwrap(), rows(&expected, 1).await.unwrap());
                        assert_eq!(rows(&read, 1).await.unwrap(), expected, "{at}");
                        answered += 1;
                    }
                    Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(of))) => {
                        assert!(nth >= cut_in && of == *entry, "{at}: {of}");
                        refused += 1;
                    }
                    Err(other) => panic!("{at}: {other}"),
                }
            }
        }
    }
    assert!(answered > 20 && refused > 20, "{answered} answered, {refused} refused");
}
