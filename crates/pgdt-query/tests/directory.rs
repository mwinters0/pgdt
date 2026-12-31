//! **A table read out of a directory archive is its plain twin's**
//! (`docs/design/decisions.md`, "D309", "D313"): every table of every generated
//! directory, as `pg_dump` wrote it and its files decompressed by hand, cold and
//! over a complete map, read by one reader and by as many as its blocks are cut
//! for; and over one
//! whose file is missing or short, every other table answering and that one
//! refused by its own file, a short one's with a cache and with none; and a wide compressed
//! entry is read by index once a read has finished it.

mod common;

use std::io::Write;
use std::path::Path;

use arrow::array::RecordBatch;
use arrow::compute::concat_batches;
use futures::StreamExt;
use pgdt_codec::SchemaMode;
use pgdt_core::{ArchiveRefusal, Error, NotWhole, Unusable};
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheMode, Held, colocated_path};
use pgdt_io::{
    ArrangementRequest, CheckpointBudget, CompressionIndex, DirectorySource, EntryStored, Jobs,
    LocalFileSource, Origin,
};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::PostgresInvalidValues;
use pgdt_query::{Dump, Inheritance, QueryOptions, Table, TableSelector};
use tokio_util::sync::CancellationToken;

use common::{
    Cold, all_directories, arranged, compressed_as, compressed_directory, decompressed_directory,
    directory_fixture, mapped, sandboxed_directory, sweep_request,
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
/// a short one's with a cache and with none, cut before its `\.` or between it
/// and the newline after it.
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
        // How much of its `\.` line a short file keeps, or none for a file gone.
        let damages =
            [(None, true), (Some(0), true), (Some(0), false), (Some(2), true), (Some(2), false)];
        for (kept, cached) in damages {
            let (_dir, path) = sandboxed_directory(&fixture, "a.dir");
            match kept {
                None => std::fs::remove_file(path.join(&name)).unwrap(),
                Some(kept) => {
                    let bytes = std::fs::read(path.join(&name)).unwrap();
                    let rows = bytes.windows(3).rposition(|w| w == b"\\.\n").unwrap();
                    std::fs::write(path.join(&name), &bytes[..rows + kept]).unwrap();
                }
            }
            let cache = match cached {
                true => CacheMode::enabled(colocated_path(&path)),
                false => CacheMode::DISABLED,
            };
            let cold = Cold { cache, ..Cold::default() };
            for (nth, entry) in held.iter().enumerate() {
                let table = entry.name.table.as_deref().unwrap();
                let at = format!("{table}, {name} damaged, keeping {kept:?}, cached {cached}");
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
                        let expected = kept.map_or(NotWhole::Missing, |_| NotWhole::Short);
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

/// A checkpoint's distance under which a [`widened`] entry spans several
/// pallets.
const SPACING: std::num::NonZeroU64 = std::num::NonZeroU64::new(256 << 10).unwrap();

/// The table a [`Widened`] directory holds rows of a test's own in.
const WIDE: &str = "public.escapes";

/// A directory of `edge_cases` its files under one suffix, [`WIDE`]'s rows ten
/// [`SPACING`]s and more, beside its twin under none.
struct Widened {
    _dirs: [tempfile::TempDir; 2],
    path: std::path::PathBuf,
    twin: std::path::PathBuf,
    /// The name [`WIDE`]'s file is under in `path`.
    file: String,
}

/// The files under `suffix`, a checkpoint in the widest every [`SPACING`] or
/// few: an lz4 stream of short frames, one being between blocks, which
/// [`compressed_as`] writes wide ones of, and a zstd one of a narrow window,
/// none being closer than twelve of them (`docs/design/decisions.md`, "D286").
async fn widened(suffix: &str) -> Widened {
    let fixture = directory_fixture(16, "edge_cases", "directory-uncompressed");
    let (twin_dir, twin) = decompressed_directory(&fixture, "a.dir");
    let whole = mapped(directory(&twin), &StatisticsRequest::default()).await;
    let archive = whole.index().archive.as_deref().unwrap();
    let held = |entry: &&pgdt_model::ArchiveEntry| entry.name.table.as_deref() == Some(WIDE);
    let file = archive.entries.iter().find(held).unwrap().file.as_ref().unwrap();
    let bare = file.found.clone().unwrap();

    // No two alike, or a codec makes one block of them all.
    let row = |n: u64| format!("{n}\t{:016x}\n", n.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let mut wide: String = (0..12 * SPACING.get() / 20).map(row).collect();
    wide.push_str("\\.\n\n\n");
    let wide = wide.into_bytes();
    std::fs::write(twin.join(&bare), &wide).unwrap();
    let (dir, path) = compressed_directory(&twin, "a.dir", suffix);
    let file = format!("{bare}{suffix}");
    let stream = match suffix {
        ".lz4" => wide.chunks(16 << 10).flat_map(|piece| compressed_as(piece, suffix)).collect(),
        ".zst" => {
            let mut encoder = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
            encoder.window_log(16).unwrap();
            encoder.write_all(&wide).unwrap();
            encoder.finish().unwrap()
        }
        _ => compressed_as(&wide, suffix),
    };
    std::fs::write(path.join(&file), stream).unwrap();
    Widened { _dirs: [twin_dir, dir], path, twin, file }
}

/// Every row of `table` in file order, read by `jobs` readers, and how many
/// partitions its plan was cut into.
async fn split(table: &Table, jobs: usize) -> (RecordBatch, usize) {
    let read = ReadOptions::default().with_chunk_size(64 << 10);
    let plan = table.plan(read, QueryOptions::default(), &arranged(jobs)).unwrap();
    let cut = plan.len();
    let batches: Vec<_> = plan.in_file_order(8192).collect().await;
    let batches: Vec<RecordBatch> = batches.into_iter().map(Result::unwrap).collect();
    (concat_batches(&plan.resolved_schema().schema().clone(), &batches).unwrap(), cut)
}

/// **A compressed entry a parse has read is indexed in the cache, and a query
/// of it is split among readers** (`docs/design/decisions.md`, "D333"): one
/// row a file of rows, each complete, loaded by the next open; the widest
/// entry's plan then cut at its pallets and its rows its plain twin's, a count
/// nobody stated its pallets' too ("D336"); and a
/// cold query, which stops once its table is settled, indexes what it read
/// alone.
#[tokio::test]
async fn an_entry_read_once_is_read_by_index_after() {
    for suffix in [".gz", ".lz4", ".zst"] {
        let wide = widened(suffix).await;
        let twin = mapped(directory(&wide.twin), &StatisticsRequest::default()).await;
        let twin = twin.table(&common::selector(WIDE)).unwrap().unwrap();
        let (expected, _) = split(&twin, 1).await;
        let origin = Origin::local(&wide.path);
        // Checkpoints this close take more than the default share.
        let budget = Some(CheckpointBudget::percent(1000));
        let mode = CacheMode::enabled(colocated_path(&wide.path)).with_checkpoint_budget(budget);

        let opened = mode.open(&origin).await.unwrap();
        opened.source.dump().space_entries(SPACING);
        let (read, token) = (ReadOptions::default(), CancellationToken::new());
        let (invalid, request) = (PostgresInvalidValues::Default, StatisticsRequest::default());
        let run = map_file(opened, read, &arranged(4), invalid, &request, &token).await.unwrap();
        let entries = run.index.blocks().count();
        drop(run);

        let opened = mode.open(&origin).await.unwrap();
        assert!(matches!(opened.cache, Held::Loaded(_)), "{suffix}: {:?}", opened.cache);
        let indexes = opened.source.dump().compression_indexes();
        assert_eq!(indexes.len(), entries, "{suffix}");
        assert!(indexes.iter().all(|(entry, index)| entry.is_some() && index.is_complete()));
        let dump = Dump::opened(opened).await.unwrap();
        let table = dump.table(&common::selector(WIDE)).unwrap().unwrap();
        for jobs in [1, 4] {
            let (rows, cut) = split(&table, jobs).await;
            assert!(rows == expected, "{suffix}, {jobs} readers");
            assert_eq!(cut > 1, jobs > 1, "{suffix}, {jobs} readers: {cut} partitions");
        }
        let widest = indexes.iter().map(|(_, index)| index.pallet_count()).max().unwrap();
        let given = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        let unstated = ArrangementRequest::planned(&**table.source(), 64 << 10, None);
        assert_eq!(unstated.jobs, Jobs::Recommended(given.min(widest)), "{suffix}");

        std::fs::remove_file(colocated_path(&wide.path)).unwrap();
        let cold = Cold { cache: mode.clone(), ..Cold::default() };
        let read = cold.table(directory(&wide.path), WIDE, SchemaMode::Typed).await;
        assert!(split(&read.unwrap().unwrap(), 1).await.0 == expected, "{suffix}");
        let opened = mode.open(&origin).await.unwrap();
        let read = opened.source.dump().compression_indexes();
        let named = |name: &pgdt_core::EntryName| name.table.as_deref() == Some(WIDE);
        assert!(read.iter().any(|(name, _)| named(name.as_ref().unwrap())), "{suffix}: {read:?}");
    }
}

/// **A cache one of whose entries' indexes describes another stream is
/// refused**, as one of a file's own is, and nothing of it is believed.
#[tokio::test]
async fn an_entry_s_index_of_another_stream_refuses_the_cache() {
    let wide = widened(".gz").await;
    let mode = CacheMode::enabled(colocated_path(&wide.path));
    let opened = mode.open(&Origin::local(&wide.path)).await.unwrap();
    let token = CancellationToken::new();
    let (invalid, request) = (PostgresInvalidValues::Default, StatisticsRequest::default());
    let (read, one) = (ReadOptions::default(), arranged(1));
    let run = map_file(opened, read, &one, invalid, &request, &token);
    let index = run.await.unwrap().index;

    // Every index the entry's that is the longest, filed as each other's.
    let opened = mode.open_source(directory(&wide.path)).await.unwrap();
    let dump = opened.source.dump();
    let stored = std::fs::metadata(wide.path.join(&wide.file)).unwrap().len();
    let indexes = dump.compression_indexes();
    let named = |name: &pgdt_core::EntryName| name.table.as_deref() == Some(WIDE);
    let (_, longest) = indexes.iter().find(|(name, _)| named(name.as_ref().unwrap())).unwrap();
    let longest: CompressionIndex = longest.clone();
    let all = indexes
        .into_iter()
        .map(|(name, _)| (name.unwrap(), EntryStored::File(stored), longest.clone()));
    assert!(dump.load_entry_indexes(all));
    opened.writer.finish(&opened.watch, &opened.source, &index).await.unwrap();
    drop(opened);

    let source = directory(&wide.path);
    let refused = mode.open_source(source.clone()).await.map(drop);
    let contradicted = Unusable::CompressionContradicted;
    match refused {
        Err(Error::CacheUnusable { unusable, .. }) => assert_eq!(unusable, contradicted),
        other => panic!("{other:?}"),
    }
    assert!(source.dump().compression_indexes().is_empty());
}
