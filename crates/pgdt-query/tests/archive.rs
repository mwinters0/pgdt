//! **A table read out of an archive is its plain twin's**
//! (`docs/design/decisions.md`, "D304"): every table of every generated
//! archive but the cut one, as written and its entries uncompressed, under either mode, cold and over a
//! complete map, answering the plain dump's rows or refusing as it does; its
//! groups pruned, skipped and resumed into from an entry's first byte, where a
//! plain block has a header; and a cold query reading its own blocks alone,
//! walking to them where the archive does not say where they are, once
//! ("D307"), and refused where the file ends ahead of them; and a wide
//! compressed entry is read by index once a read has finished it ("D334").

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use arrow::array::RecordBatch;
use arrow::compute::concat_batches;
use futures::StreamExt;
use pgdt_codec::SchemaMode;
use pgdt_core::{ArchiveRefusal, Error};
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheMode, Held, colocated_path};
use pgdt_io::OwnedSource;
use pgdt_io::{ByteRangeSource, CheckpointBudget, LocalFileSource, Origin};
use pgdt_mapping::statistics::{
    RowGroupSize, StatisticsRequest, StatisticsSelection, StatisticsSizing,
};
use pgdt_model::{Archive, ArchiveEntry, ArchiveMethod, DumpIndex, EntryData, TableName};
use pgdt_query::{
    Dump, DynamicFilter, Expr, Inheritance, PlanNoteKind, Predicate, PredicateOp, QueryOptions,
    RowEvaluation, Table, TableSelector, TableStream,
};

use common::{
    Cold, EntryMethod, all_archives, archive_fixture, arranged, last_stored_byte, mapped,
    recompressed_archive, rows_of, sweep_request, unplaced_archive, with_stream,
};

fn source(path: &Path) -> OwnedSource {
    LocalFileSource::open(path).unwrap().into()
}

/// What the table of contents of the archive at `path` states.
async fn stated(path: &Path) -> Arc<Archive> {
    let opened = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
    opened.contents.unwrap().index.archive.unwrap()
}

/// Where the data of each entry `archive` places starts.
fn places(archive: &Archive) -> Vec<u64> {
    let place = |entry: &ArchiveEntry| match entry.data {
        EntryData::At(at) => Some(at),
        EntryData::None | EntryData::Unplaced | EntryData::Cut => None,
    };
    archive.entries.iter().filter_map(place).collect()
}

/// The archive at `path` written again into `dir` as a pipe takes it.
async fn to_a_pipe(path: &Path, dir: &Path) -> PathBuf {
    let places = places(&*stated(path).await);
    let written = dir.join("piped.dump");
    std::fs::write(&written, unplaced_archive(&std::fs::read(path).unwrap(), &places)).unwrap();
    written
}

/// The archive at `path` written again into `dir`, a row a chunk and
/// uncompressed, or `None` where its data is under lz4 or zstd or its places
/// are not stated.
async fn uncompressed(path: &Path, dir: &Path) -> Option<PathBuf> {
    let archive = stated(path).await;
    if archive.unplaced() || matches!(archive.method, ArchiveMethod::Lz4 | ArchiveMethod::Zstd) {
        return None;
    }
    let places = places(&archive);
    let row = |rest: &[u8]| rest.iter().position(|b| *b == b'\n').map_or(rest.len(), |at| at + 1);
    let written = dir.join("a.dump");
    let bytes = std::fs::read(path).unwrap();
    std::fs::write(&written, recompressed_archive(&bytes, &places, EntryMethod::None, row))
        .unwrap();
    Some(written)
}

/// Every row of `table` typed under `inheritance`, in file order, as one
/// batch, or which refusal the read made.
async fn outcome(table: &Table, inheritance: Inheritance) -> Result<RecordBatch, String> {
    let read = async {
        let options = QueryOptions { inheritance, ..QueryOptions::default() };
        let plan = table.plan(ReadOptions::default(), options, &arranged(1))?;
        let batches: Vec<_> = plan.in_file_order(8192).collect().await;
        let batches = batches.into_iter().collect::<pgdt_core::Result<Vec<RecordBatch>>>()?;
        let schema = plan.resolved_schema().schema().clone();
        Ok::<_, Error>(concat_batches(&schema, &batches).unwrap())
    };
    read.await.map_err(|error| {
        // Its variant: where each names a place, the two name different ones.
        let debug = format!("{error:?}");
        debug.split([' ', '(', '{']).next().unwrap().to_owned()
    })
}

/// **Each table of each archive but the cut one answers as its plain twin's
/// does**, as `pg_dump` wrote it, as a pipe takes it and with its entries
/// uncompressed.
#[tokio::test]
async fn every_table_of_an_archive_reads_as_its_plain_twin_s() {
    let (mut tables, mut rows, mut refused) = (0, 0, 0);
    let whole = |path: &Path| path.file_stem().unwrap() != "custom-cut";
    for (archive, _, twin) in all_archives().into_iter().filter(|(path, ..)| whole(path)) {
        let dir = tempfile::tempdir().unwrap();
        let mut paths = vec![archive.clone(), to_a_pipe(&archive, dir.path()).await];
        paths.extend(uncompressed(&archive, dir.path()).await);
        let request = sweep_request(&twin);
        let plain = mapped(source(&twin), &request).await;
        let names = |dump: &Dump| -> Vec<String> {
            dump.tables().iter().map(|name| name.qualified_name()).collect()
        };
        let mut wholes = Vec::new();
        for path in &paths {
            let whole = mapped(source(path), &request).await;
            assert_eq!(names(&whole), names(&plain), "{}", path.display());
            wholes.push(whole);
        }
        for name in plain.tables() {
            let qualified = name.qualified_name();
            let select = TableSelector::named(&name.table)
                .in_schema(name.schema.clone().expect("every fixture's table has a schema"));
            let mut read = Vec::new();
            for (path, whole) in paths.iter().zip(&wholes) {
                let cold = Cold::default().table(source(path), &qualified, SchemaMode::Typed).await;
                read.push(cold.unwrap().unwrap());
                read.push(whole.table(&select).unwrap().unwrap());
            }
            let expected = plain.table(&select).unwrap().unwrap();
            for inheritance in [Inheritance::Descendants, Inheritance::Only] {
                let at = format!("{}: {qualified}, {inheritance:?}", archive.display());
                let expected = outcome(&expected, inheritance).await;
                for table in &read {
                    let found = outcome(table, inheritance).await;
                    assert_eq!(found, expected, "{at}");
                }
                match expected {
                    Ok(read) => rows += read.num_rows(),
                    Err(_) => refused += 1,
                }
            }
            tables += 1;
        }
    }
    assert!(tables > 800 && rows > 50_000 && refused > 10, "{tables}, {rows}, {refused}");
}

/// Every row `stream` yields, in its order.
async fn drained(mut stream: TableStream<'static>) -> Vec<Vec<Option<String>>> {
    let mut rows = Vec::new();
    while let Some(batch) = stream.next().await {
        rows.extend(rows_of(&batch.unwrap()));
    }
    rows
}

/// `column <op> value`.
fn term(column: &str, op: fn(String) -> PredicateOp, value: &str) -> Expr {
    Expr::Term(Predicate { column: column.into(), op: op(value.into()) })
}

/// A dynamic filter whose state never moves.
struct Constant(Arc<Expr>);

impl DynamicFilter for Constant {
    fn generation(&self) -> u64 {
        0
    }
    fn current(&self) -> (u64, Arc<Expr>) {
        (0, Arc::clone(&self.0))
    }
}

/// **An entry's groups are pruned, skipped and resumed into as a block's are**:
/// over `ordered`, whose `id` ascends, at groups from a byte up, under filters
/// keeping its first rows, some inside it, its last, and two runs apart; each
/// plan skipping what the plain one skips, and the tokens of a read a few rows
/// a batch, some twenty of them, each resuming at the next; a compressed
/// one's, read by its index, as an uncompressed one's.
#[tokio::test]
async fn an_entry_is_entered_where_a_block_is() {
    let dir = tempfile::tempdir().unwrap();
    let (archive, _) = archive_fixture(16, "statistics", "custom");
    let rewritten = uncompressed(&archive, dir.path()).await.unwrap();
    for (path, compressed) in [(rewritten, false), (archive, true)] {
        let cut = entered_as_a_block(&path).await;
        assert!(cut > 0, "compressed {compressed}: an entry is cut where its runs are apart");
    }
}

/// [`an_entry_is_entered_where_a_block_is`] over the archive at `path`: how
/// many plans cut its one entry.
async fn entered_as_a_block(path: &Path) -> usize {
    let twin = common::statistics_fixture(16, "default");
    let select = TableSelector::named("ordered").in_schema("public");
    let filters = [
        term("id", PredicateOp::Lt, "4"),
        term("id", PredicateOp::Ge, "990"),
        Expr::And(vec![term("id", PredicateOp::Gt, "400"), term("id", PredicateOp::Le, "420")]),
        Expr::Or(vec![term("id", PredicateOp::Lt, "3"), term("id", PredicateOp::Gt, "700")]),
        Expr::default(),
    ];
    let (mut skipped, mut cut) = (0, 0);
    for size in [1, 64, 1024] {
        let request = StatisticsRequest {
            selection: StatisticsSelection::DATA,
            sizing: StatisticsSizing::Stated(RowGroupSize::new(size).unwrap()),
        };
        let table = async |path: &Path| -> Table {
            mapped(source(path), &request).await.table(&select).unwrap().unwrap()
        };
        let (own, plain) = (table(path).await, table(&twin).await);
        for (filter, jobs) in filters.iter().flat_map(|filter| [(filter, 1), (filter, 3)]) {
            let at = format!("groups of {size}, {filter:?}, {jobs} readers");
            let options = QueryOptions { filter: filter.clone(), ..QueryOptions::default() };
            let read = ReadOptions::default().with_chunk_size(700);
            let plan = |table: &Table, options: &QueryOptions| {
                Arc::new(table.plan(read, options.clone(), &arranged(jobs)).unwrap())
            };
            let (own_plan, plain_plan) = (plan(&own, &options), plan(&plain, &options));
            cut += usize::from(own_plan.len() > 1);
            let expected = drained(plain_plan.in_file_order(100)).await;
            assert_eq!(drained(own_plan.in_file_order(100)).await, expected, "{at}");
            // Less a span narrowed for what an entry's reader holds beside its
            // chunk, the plain file's holding nothing there.
            let notes = |plan: &pgdt_query::TablePartitions| -> Vec<String> {
                let notes = plan.plan_notes().iter().map(|note| format!("{note:?}"));
                notes.filter(|note| !note.contains("BatchSpanNarrowed")).collect()
            };
            assert_eq!(notes(&own_plan), notes(&plain_plan), "{at}");
            skipped += usize::from(notes(&own_plan).concat().contains("StatisticsPruned"));

            // Resumed past some twenty batches, the rest is what was left.
            let mut stream = own_plan.in_file_order(7);
            let mut before = 0;
            let mut tokens = vec![(0, stream.resume_token())];
            while let Some(batch) = stream.next().await {
                before += batch.unwrap().num_rows();
                tokens.push((before, stream.resume_token()));
            }
            let every = (tokens.len() / 20).max(1);
            for (before, token) in tokens.into_iter().step_by(every) {
                let rest = drained(own_plan.resume(token, 100).unwrap()).await;
                assert_eq!(rest, expected[before..], "{at}: past {before}");
            }

            // The same filter as a dynamic one's state, each row evaluated.
            let unfiltered = plan(&own, &QueryOptions::default());
            let state = Arc::new(Constant(Arc::new(filter.clone())));
            let under = unfiltered.under(state, RowEvaluation::On);
            let mut rows = Vec::new();
            for partition in 0..unfiltered.len() {
                rows.extend(drained(under.stream(partition, 100)).await);
            }
            assert_eq!(rows, expected, "{at}: dynamic");
        }
    }
    assert!(skipped >= 24, "{skipped} plans pruned");
    cut
}

/// **A replay of every row of an entry compares its check**, though its reads
/// end where the rows do.
#[tokio::test]
async fn a_replay_to_an_entry_s_end_compares_its_check() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.dump");
    std::fs::copy(archive_fixture(16, "statistics", "custom").0, &path).unwrap();
    let dump = mapped(source(&path), &StatisticsRequest::default()).await;
    let select = TableSelector::named("ordered").in_schema("public");
    let table = dump.table(&select).unwrap().unwrap();
    let opened = CacheMode::DISABLED.open(&Origin::local(&path)).await.unwrap();
    let archive = opened.contents.unwrap().index.archive.unwrap();
    let ordered = |entry: &&pgdt_model::ArchiveEntry| {
        entry.name.kind == "TABLE DATA" && entry.name.table.as_deref() == Some("public.ordered")
    };
    let EntryData::At(start) = archive.entries.iter().find(ordered).unwrap().data else {
        panic!("a placed entry")
    };
    let mut bytes = std::fs::read(&path).unwrap();
    let last = last_stored_byte(&bytes, start);
    bytes[last] ^= 1;
    // In place and dated as it was, so that the read alone can tell.
    let written = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::write(&path, bytes).unwrap();
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(written).unwrap();

    let end = table.blocks().last().unwrap().address.end_offset as usize;
    for jobs in [1, 3] {
        let read = ReadOptions::default().with_chunk_size(end);
        let plan = table.plan(read, QueryOptions::default(), &arranged(jobs)).unwrap();
        let read: Vec<_> = plan.in_file_order(100).collect().await;
        let refused = read.into_iter().find_map(Result::err).expect("refused at its end");
        assert!(refused.to_string().contains("Adler-32"), "{refused}");
    }
}

/// The map the cache beside `path` holds.
async fn saved(path: &Path) -> DumpIndex {
    let mode = CacheMode::enabled(colocated_path(path));
    match mode.open(&Origin::local(path)).await.unwrap().cache {
        Held::Loaded(loaded) => loaded.index,
        other => panic!("no cache: {other:?}"),
    }
}

/// **A cold query reads its table's blocks and no other's, and saves them**:
/// the next over the same table reading none, one over another table adding
/// its own, and the parse after both the rest, into the map a parse alone
/// builds.
#[tokio::test]
async fn a_cold_query_reads_its_own_blocks_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.dump");
    let fixture = archive_fixture(17, "edge_cases", "custom-uncompressed").0;
    std::fs::copy(fixture, &path).unwrap();
    let cold = Cold { cache: CacheMode::enabled(colocated_path(&path)), ..Cold::default() };
    let read = |index: &DumpIndex| -> Vec<String> {
        index.blocks().map(|block| block.header.qualified_name()).collect()
    };
    cold.table(source(&path), "public.widgets", SchemaMode::Typed).await.unwrap().unwrap();
    let first = saved(&path).await;
    assert_eq!(read(&first), ["public.widgets"]);
    assert!(first.unread().count() > 3);
    cold.table(source(&path), "widgets", SchemaMode::Typed).await.unwrap().unwrap();
    assert_eq!(saved(&path).await, first);
    cold.table(source(&path), "logs.events", SchemaMode::Typed).await.unwrap().unwrap();
    assert_eq!(read(&saved(&path).await), ["logs.events", "public.widgets"]);

    let opened = cold.cache.open(&Origin::local(&path)).await.unwrap();
    let (request, token) = (StatisticsRequest::DATA, tokio_util::sync::CancellationToken::new());
    let invalid = pgdt_model::PostgresInvalidValues::Default;
    let (options, serial) = (ReadOptions::default(), arranged(1));
    let run = pgdt_mapping::map_file(opened, options, &serial, invalid, &request, &token);
    let run = run.await.unwrap();
    assert_eq!(run.index, *mapped(source(&path), &request).await.index());
}

/// **A cold query of a TimescaleDB chunk reads the catalog before it answers**:
/// one whose rows are compressed is refused as over a complete map, its own
/// rows left unread.
#[tokio::test]
async fn a_compressed_chunk_is_refused_before_its_rows_are_read() {
    let mut refused = 0;
    for version in [15, 18] {
        let dir = tempfile::tempdir().unwrap();
        let (archive, _) = archive_fixture(version, "timescaledb", "custom");
        let path = uncompressed(&archive, dir.path()).await.unwrap();
        let whole = mapped(source(&path), &StatisticsRequest::METADATA).await;
        let chunk = |name: &&TableName| name.schema.as_deref() == Some("_timescaledb_internal");
        for name in whole.tables().iter().filter(chunk) {
            let options = QueryOptions { schema_mode: SchemaMode::Strings, ..Default::default() };
            let complete = whole.table(&name.into()).unwrap().unwrap();
            let Err(Error::CompressedChunks { .. }) = complete.schema(&options) else { continue };
            let cache = dir.path().join(format!("{refused}.pgdt"));
            let cold = Cold { cache: CacheMode::enabled(cache), ..Cold::default() };
            let qualified = name.qualified_name();
            let table = cold.table(source(&path), &qualified, SchemaMode::Typed).await;
            let table = table.unwrap().unwrap();
            assert!(matches!(table.schema(&options), Err(Error::CompressedChunks { .. })));
            let opened = cold.cache.open(&Origin::local(&path)).await.unwrap();
            let Held::Loaded(loaded) = opened.cache else { panic!("the query left a cache") };
            let catalog = |schema: Option<&str>| schema == Some("_timescaledb_catalog");
            let mut read = loaded.index.blocks().map(|block| block.header.schema.as_deref());
            assert!(read.all(catalog), "{qualified}");
            refused += 1;
        }
    }
    assert!(refused > 2, "{refused}");
}

/// A file telling where each read of it started and how long it was.
struct Recorded {
    file: Arc<dyn ByteRangeSource>,
    reads: Arc<Mutex<Vec<(u64, u64)>>>,
}

type Reading<'a, T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = pgdt_core::Result<T>> + Send + 'a>>;

impl ByteRangeSource for Recorded {
    fn read_range(&self, offset: u64, len: usize) -> Reading<'_, bytes::Bytes> {
        self.reads.lock().unwrap().push((offset, len as u64));
        self.file.read_range(offset, len)
    }
    fn read_at_most(&self, offset: u64, len: usize) -> Reading<'_, bytes::Bytes> {
        self.reads.lock().unwrap().push((offset, len as u64));
        self.file.read_at_most(offset, len)
    }
    fn extent(&self) -> Reading<'_, pgdt_io::Extent> {
        self.file.extent()
    }
}

/// **A cold query of an archive stating no place walks to its table and no
/// further, and no later one walks there again**: the map it saves places every
/// entry as far as the next past its own, one ahead of it is read where it lies,
/// and one past it walked to from there.
#[tokio::test]
async fn a_cold_query_walks_to_its_table_once() {
    let dir = tempfile::tempdir().unwrap();
    let archive = archive_fixture(16, "types", "custom").0;
    let path = to_a_pipe(&archive, dir.path()).await;
    let whole = stated(&archive).await;
    let held: Vec<&ArchiveEntry> =
        whole.entries.iter().filter(|entry| entry.data != EntryData::None).collect();
    let starts = places(&whole);
    let cold = Cold { cache: CacheMode::enabled(colocated_path(&path)), ..Cold::default() };
    let last = held.len() - 1;
    assert!(last > 8);
    let mut reached = 0;
    for at in [last / 2, 1, last / 2, last - 2, last / 2 + 1, last] {
        let reads = Arc::new(Mutex::new(Vec::new()));
        let file = OwnedSource::from(LocalFileSource::open(&path).unwrap());
        let recorded = Arc::clone(&reads);
        let source = file.wrap(|file| Arc::new(Recorded { file, reads: recorded }));
        let name = held[at].name.table.as_deref().unwrap();
        cold.table(source, name, SchemaMode::Typed).await.unwrap().unwrap();
        // Its own data, and what lies between it and the last place known.
        let from = starts[at.min(reached)];
        let reads = std::mem::take(&mut *reads.lock().unwrap());
        let data = reads.iter().filter(|(start, _)| *start >= starts[0]).min();
        assert!(data.is_none_or(|(start, _)| *start >= from), "{name}: {data:?}, from {from}");
        reached = reached.max(at + 1);
        let saved = saved(&path).await.archive.unwrap();
        for (nth, entry) in held.iter().enumerate() {
            let found = saved.entries[entry.name.place as usize].data;
            let expected = if nth < reached { entry.data } else { EntryData::Unplaced };
            assert_eq!(found, expected, "{name}: {}", entry.name);
        }
    }
    assert!(!saved(&path).await.archive.unwrap().unplaced());
}

/// **Over an archive cut short, a query of a table whose data is whole answers,
/// and one of any other is refused by its own entry**, whether the archive
/// states its places or not, with a cache saying where it ends and with none.
#[tokio::test]
async fn a_query_of_a_cut_archive_answers_what_is_whole() {
    let (mut answered, mut refused) = (0, 0);
    let fixture = archive_fixture(16, "edge_cases", "custom").0;
    let (archive, bytes) = (stated(&fixture).await, std::fs::read(&fixture).unwrap());
    let starts = places(&archive);
    let held: Vec<&ArchiveEntry> =
        archive.entries.iter().filter(|entry| entry.data != EntryData::None).collect();
    let whole = mapped(source(&fixture), &StatisticsRequest::default()).await;
    for (cut_in, &start) in starts.iter().enumerate().skip(1) {
        for (bytes, cached) in [
            (bytes.clone(), true),
            (unplaced_archive(&bytes, &starts), true),
            (unplaced_archive(&bytes, &starts), false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("a.dump");
            std::fs::write(&path, &bytes[..start as usize + 8]).unwrap();
            let cache = match cached {
                true => CacheMode::enabled(colocated_path(&path)),
                false => CacheMode::DISABLED,
            };
            let cold = Cold { cache, ..Cold::default() };
            // The last first, so that its walk is what the rest are read over.
            for (nth, entry) in held.iter().enumerate().rev() {
                let name = entry.name.table.as_deref().unwrap();
                let at = format!("{name}, cut in {cut_in}, cached {cached}");
                match cold.table(source(&path), name, SchemaMode::Typed).await {
                    Ok(table) => {
                        assert!(nth < cut_in, "{at}");
                        let expected = whole.table(&common::selector(name)).unwrap().unwrap();
                        let inheritance = Inheritance::Descendants;
                        let read = outcome(&table.unwrap(), inheritance).await;
                        assert_eq!(read, outcome(&expected, inheritance).await, "{at}");
                        answered += 1;
                    }
                    Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(of))) => {
                        assert!(nth >= cut_in && of == entry.name, "{at}: {of}");
                        refused += 1;
                    }
                    Err(other) => panic!("{at}: {other}"),
                }
            }
        }
    }
    assert!(answered > 20 && refused > 20, "{answered}, {refused}");
}

/// A checkpoint's distance under which [`WIDE`]'s entry spans several pallets.
const SPACING: std::num::NonZeroU64 = std::num::NonZeroU64::new(256 << 10).unwrap();

/// The table whose entry holds rows of a test's own.
const WIDE: &str = "public.escapes";

/// [`WIDE`]'s rows, twelve [`SPACING`]s and more of them as `COPY` text, no two alike, or
/// a codec makes one block of them all.
fn wide_rows() -> impl Iterator<Item = (u64, String)> {
    let row = |n: u64| (n, format!("{:016x}", n.wrapping_mul(0x9e37_79b9_7f4a_7c15)));
    (0..12 * SPACING.get() / 20).map(row)
}

/// `edge_cases` uncompressed, [`WIDE`]'s rows twelve [`SPACING`]s, and the same
/// archive under each codec, written into `dir`; a checkpoint in the widest
/// every [`SPACING`] or few, as `tests/directory.rs`'s are.
async fn widened(dir: &Path) -> (PathBuf, Vec<PathBuf>) {
    let place = async |path: &Path| {
        let archive = stated(path).await;
        let held = |entry: &&ArchiveEntry| entry.name.table.as_deref() == Some(WIDE);
        let EntryData::At(at) = archive.entries.iter().find(held).unwrap().data else {
            panic!("an archive written to a file states its places")
        };
        (places(&archive), at)
    };
    let mut wide: String = wide_rows().map(|(n, text)| format!("{n}\t{text}\n")).collect();
    wide.push_str("\\.\n\n\n");
    let wide = wide.as_bytes();

    let fixture = archive_fixture(16, "edge_cases", "custom-uncompressed").0;
    let (starts, at) = place(&fixture).await;
    let bytes = with_stream(&std::fs::read(&fixture).unwrap(), &starts, at, wide, 64 << 10);
    let twin = dir.join("twin.dump");
    std::fs::write(&twin, &bytes).unwrap();
    let (starts, _) = place(&twin).await;

    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    zlib.write_all(wide).unwrap();
    let mut zstd = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
    zstd.window_log(16).unwrap();
    zstd.write_all(wide).unwrap();
    let lz4 = wide.chunks(16 << 10).flat_map(|piece| common::compressed_as(piece, ".lz4"));
    let mut written = Vec::new();
    for (method, stream) in [
        (EntryMethod::Gzip, zlib.finish().unwrap()),
        (EntryMethod::Lz4, lz4.collect()),
        (EntryMethod::Zstd, zstd.finish().unwrap()),
    ] {
        let path = dir.join(format!("{method:?}.dump"));
        let bytes = recompressed_archive(&bytes, &starts, method, |_| 4096);
        std::fs::write(&path, &bytes).unwrap();
        let (starts, at) = place(&path).await;
        std::fs::write(&path, with_stream(&bytes, &starts, at, &stream, 4096)).unwrap();
        written.push(path);
    }
    (twin, written)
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

/// **A compressed entry a parse has read is indexed in the cache and its places
/// kept in the archive's map, and a query of it is split among readers**
/// (`docs/design/decisions.md`, "D334"), whether the archive states where its
/// data is or not: one row an entry of rows, each complete, loaded by the next
/// open; the widest entry's plan then cut at its pallets and its rows its
/// uncompressed twin's; a cold query indexes what it read alone; and an index
/// whose entry the map holds no places of is left out of a save, which the next
/// open then loads.
#[tokio::test]
async fn an_entry_read_once_is_read_by_index_after() {
    let dir = tempfile::tempdir().unwrap();
    let (twin, written) = widened(dir.path()).await;
    let twin = mapped(source(&twin), &StatisticsRequest::default()).await;
    let twin = twin.table(&common::selector(WIDE)).unwrap().unwrap();
    let (expected, _) = split(&twin, 1).await;
    for path in written {
        let piped = tempfile::tempdir().unwrap();
        for path in [path.clone(), to_a_pipe(&path, piped.path()).await] {
            let (at, origin) = (path.display(), Origin::local(&path));
            // Checkpoints this close take more than the default share.
            let budget = Some(CheckpointBudget::percent(1000));
            let mode = CacheMode::enabled(colocated_path(&path)).with_checkpoint_budget(budget);

            let opened = mode.open(&origin).await.unwrap();
            opened.source.dump().space_entries(SPACING);
            let (four, token) = (arranged(4), tokio_util::sync::CancellationToken::new());
            let invalid = pgdt_model::PostgresInvalidValues::Default;
            let (read, request) = (ReadOptions::default(), StatisticsRequest::default());
            let run = pgdt_mapping::map_file(opened, read, &four, invalid, &request, &token);
            let mut index = run.await.unwrap().index;
            let entries = index.blocks().count();
            assert_eq!(placed(&index), entries, "{at}");
            assert_eq!(saved(&path).await, index, "{at}");

            let opened = mode.open(&origin).await.unwrap();
            let indexes = opened.source.dump().compression_indexes();
            assert_eq!(indexes.len(), entries, "{at}");
            assert!(indexes.iter().all(|(entry, index)| entry.is_some() && index.is_complete()));
            let dump = Dump::opened(opened).await.unwrap();
            let table = dump.table(&common::selector(WIDE)).unwrap().unwrap();
            for jobs in [1, 4] {
                let (rows, cut) = split(&table, jobs).await;
                assert!(rows == expected, "{at}, {jobs} readers");
                assert_eq!(cut > 1, jobs > 1, "{at}, {jobs} readers: {cut} partitions");
            }

            let opened = mode.open(&origin).await.unwrap();
            let archive = Arc::make_mut(index.archive.as_mut().unwrap());
            let held = archive.entries.iter_mut().find(|entry| !entry.places.is_empty());
            held.unwrap().places = Arc::default();
            opened.writer.finish(&opened.watch, &opened.source, &index).await.unwrap();
            drop(opened);
            let opened = mode.open(&origin).await.unwrap();
            assert!(matches!(opened.cache, Held::Loaded(_)), "{at}: {:?}", opened.cache);
            assert_eq!(opened.source.dump().compression_indexes().len(), entries - 1, "{at}");
            drop(opened);

            std::fs::remove_file(colocated_path(&path)).unwrap();
            let cold = Cold { cache: mode.clone(), ..Cold::default() };
            let read = cold.table(source(&path), WIDE, SchemaMode::Typed).await;
            assert!(split(&read.unwrap().unwrap(), 1).await.0 == expected, "{at}");
            let opened = mode.open(&origin).await.unwrap();
            let read = opened.source.dump().compression_indexes();
            let named = |name: &pgdt_core::EntryName| name.table.as_deref() == Some(WIDE);
            assert!(read.iter().any(|(name, _)| named(name.as_ref().unwrap())), "{at}: {read:?}");
        }
    }
}

/// How many of the entries of `index`'s archive it keeps the places of.
fn placed(index: &DumpIndex) -> usize {
    let archive = index.archive.as_deref().unwrap();
    archive.entries.iter().filter(|entry| !entry.places.is_empty()).count()
}

/// `edge_cases` under `--inserts`, uncompressed, [`WIDE`]'s rows those of
/// [`widened`]'s and a chunk ending inside each, written into `dir`.
async fn widened_inserts(dir: &Path) -> PathBuf {
    let fixture = archive_fixture(16, "edge_cases", "custom-inserts").0;
    let path = uncompressed(&fixture, dir).await.unwrap();
    let archive = stated(&path).await;
    let held = |entry: &&ArchiveEntry| entry.name.table.as_deref() == Some(WIDE);
    let EntryData::At(at) = archive.entries.iter().find(held).unwrap().data else {
        panic!("an archive written to a file states its places")
    };
    let row = |(n, text)| format!("INSERT INTO {WIDE} VALUES ({n}, '{text}');\n");
    let mut wide: String = wide_rows().map(row).collect();
    wide.push_str("\n\n");
    let bytes = std::fs::read(&path).unwrap();
    let bytes = with_stream(&bytes, &places(&archive), at, wide.as_bytes(), 37);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// **One reader's batches are narrowed to its budget over a plain dump alone**
/// (`docs/design/decisions.md`, "D84"): over an archive's uncompressed entry,
/// and over a dump compressed whole whose budget declines its parcels, they
/// keep the span stated (`KD220`). The arrangement is carved crediting the same
/// span, and none over a source recommended the budget its parcels take.
#[tokio::test]
async fn one_reader_s_batches_are_narrowed_over_a_plain_dump_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (archive, _) = archive_fixture(16, "edge_cases", "custom");
    let framed = uncompressed(&archive, dir.path()).await.expect("a gzip archive with places");
    let plain = pgdt_fixtures::fixtures_root().join("16/edge_cases/default.sql");
    let whole = common::compressed_as(&std::fs::read(&plain).unwrap(), ".gz");
    let compressed = dir.path().join("default.sql.gz");
    std::fs::write(&compressed, whole).unwrap();

    let (read, options) = (ReadOptions::default(), QueryOptions::default());
    let chunk = read.chunk() as u64;
    let span = pgdt_io::BatchSpan::new(chunk, options.max_source_span.unwrap() as u64);
    // A budget no reader fits, so a narrowed span is on its floor.
    let one = common::arranged_as(pgdt_io::Parallelism::workers(1, 0));
    for (path, carved, narrowed) in [
        (plain, span.narrowing_one(true), vec![chunk]),
        (framed, span, vec![]),
        (compressed, pgdt_io::BatchSpan::default(), vec![]),
    ] {
        let at = path.display();
        let opened = CacheMode::DISABLED.open(&Origin::local(&path)).await.unwrap();
        let dump = mapped(opened.source, &StatisticsRequest::DATA).await;
        let table = dump.table(&common::selector("public.widgets")).unwrap().unwrap();
        assert_eq!(table.span_charge(read, &options).unwrap(), carved, "{at}");
        let plan = table.plan(read, options.clone(), &one).unwrap();
        let spans = plan.plan_notes().iter().filter_map(|note| match note.kind {
            PlanNoteKind::BatchSpanNarrowed { planned_bytes, .. } => Some(planned_bytes),
            _ => None,
        });
        assert_eq!(spans.collect::<Vec<_>>(), narrowed, "{at}: {:?}", plan.plan_notes());
    }
}

/// **An uncompressed entry read once is cut among readers after**
/// (`docs/design/decisions.md`, "D335"), whether the archive states where its
/// data is or not, inside a file compressed whole, and of `INSERT` statements:
/// its places are in the map its first read ends on and in the one its cache
/// holds, at which the next open's back-fill and query are cut, the map and the
/// rows one reader's; and so are a cold query's, of what it read alone.
#[tokio::test]
async fn an_uncompressed_entry_read_once_is_cut_after() {
    let dir = tempfile::tempdir().unwrap();
    let (twin, _) = widened(dir.path()).await;
    let piped = tempfile::tempdir().unwrap();
    let piped = to_a_pipe(&twin, piped.path()).await;
    let wrapped = dir.path().join("wrapped.xz");
    let wrote = common::compressed_as(&std::fs::read(&twin).unwrap(), ".xz");
    std::fs::write(&wrapped, wrote).unwrap();
    let inserts = widened_inserts(dir.path()).await;
    let mut expected = None;
    for path in [twin, piped, wrapped, inserts] {
        let (at, origin) = (path.display(), Origin::local(&path));
        let budget = Some(CheckpointBudget::percent(1000));
        let mode = CacheMode::enabled(colocated_path(&path)).with_checkpoint_budget(budget);
        // What the map of a parse gathering what `request` asks is, saved.
        let parsed = async |request: StatisticsRequest, jobs| {
            let opened = mode.open(&origin).await.unwrap();
            opened.source.dump().space_entries(SPACING);
            let (arranged, token) = (arranged(jobs), tokio_util::sync::CancellationToken::new());
            let (read, invalid) = (ReadOptions::default(), Default::default());
            let run = pgdt_mapping::map_file(opened, read, &arranged, invalid, &request, &token);
            let index = run.await.unwrap().index;
            assert_eq!(placed(&index), index.blocks().count(), "{at}");
            assert_eq!(saved(&path).await, index, "{at}");
            index
        };
        let whole = parsed(StatisticsRequest::DATA, 1).await;
        std::fs::remove_file(colocated_path(&path)).unwrap();
        // Read once by one reader, and again by four for what it lacks.
        let first = parsed(StatisticsRequest::METADATA, 4).await;
        assert!(first != whole, "{at}: nothing was left for a back-fill");
        assert!(parsed(StatisticsRequest::DATA, 4).await == whole, "{at}: another map");

        let table = Dump::opened(mode.open(&origin).await.unwrap()).await.unwrap();
        let table = table.table(&common::selector(WIDE)).unwrap().unwrap();
        for jobs in [1, 4] {
            let (rows, cut) = split(&table, jobs).await;
            let expected = expected.get_or_insert_with(|| rows.clone());
            assert!(rows == *expected && rows.num_rows() > 100_000, "{at}, {jobs} readers");
            assert_eq!(cut > 1, jobs > 1, "{at}, {jobs} readers: {cut} partitions");
        }

        std::fs::remove_file(colocated_path(&path)).unwrap();
        let cold = Cold { cache: mode.clone(), ..Cold::default() };
        let source = match path.extension().unwrap() == "xz" {
            true => pgdt_io::CompressedFileSource::open(&path).unwrap().into(),
            false => source(&path),
        };
        let read = cold.table(source, WIDE, SchemaMode::Typed).await;
        assert!(split(&read.unwrap().unwrap(), 1).await.0 == expected.clone().unwrap(), "{at}");
        assert_eq!(placed(&saved(&path).await), 1, "{at}");
    }
}
