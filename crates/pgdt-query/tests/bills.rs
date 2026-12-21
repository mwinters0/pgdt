//! **What a run is billed, and what the pools its sources hold may hold**, for
//! each kind of read: a plain file; a custom, a directory and a tar archive,
//! one query reading several of its entries; a file compressed whole under
//! gzip, zstd and lz4, across its first pass's hand-over; and one under xz,
//! whose index is read at its open. Each is opened, parsed and queried as
//! `pgdt query` does, each run carved under one stated allowance, and the
//! census of every pool alive taken as the dump is opened, once it is parsed,
//! while a query's first reader reads its first row, and once the query has
//! read every row.
//!
//! **A change to who holds a run's buffers leaves every bill as it is**, and
//! the pools it moves show here: each count and bound below is what the code
//! holds, not a target, and a change lowering one rewrites it. Exact under
//! nextest, which runs each test in its own process; under libtest the tests
//! here take one lock, the census being the process's.

mod common;

use std::path::Path;

use futures::StreamExt;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_io::internal::{PoolKind, PoolReading, pool_census};
use pgdt_io::{Allowance, Arrangement, ArrangementRequest, Origin};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::PostgresInvalidValues;
use pgdt_query::{Dump, QueryOptions};
use tokio_util::sync::CancellationToken;

use common::{
    archive_fixture, compressed_as, directory_fixture, inheritance_fixture, selector, tar_fixture,
};

/// Every test here runs one at a time, the census being the process's: held
/// across the reads it pins, so the runtime's own lock, which no panic poisons.
static ALONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The readers every run states.
const JOBS: usize = 2;

/// What every run is carved under.
const ALLOWANCE: Allowance = Allowance::Stated(512 << 20);

/// The table every query reads: its own rows and six descendants', each an
/// entry of an archive.
const TABLE: &str = "public.animal";

/// What a run was carved: its readers, and the bytes its sources may hold for
/// them.
type Bill = (usize, Option<u64>);

fn bill(arrangement: &Arrangement) -> Bill {
    let parallelism = arrangement.parallelism();
    (parallelism.jobs(), parallelism.memory_bytes())
}

/// **Every pool alive, as how many read alike**: its kind, its slot in bytes,
/// and the slots its free list may take and its retained parcels hold.
fn pools() -> Vec<String> {
    let mut census = pool_census();
    census.sort();
    let mut alike: Vec<(PoolReading, usize)> = Vec::new();
    for read in census {
        match alike.last_mut() {
            Some((last, count)) if *last == read => *count += 1,
            _ => alike.push((read, 1)),
        }
    }
    let shown = |(read, count): (PoolReading, usize)| {
        let kind = match read.kind {
            PoolKind::Chunk => "chunk",
            PoolKind::Parcel => "parcel",
        };
        let PoolReading { slot_bytes, free_slots, retained, .. } = read;
        format!("{count} {kind} {slot_bytes}x{free_slots}+{retained}")
    };
    alike.into_iter().map(shown).collect()
}

/// One kind of read's bills and pools, at each moment the census is taken.
#[derive(Debug, PartialEq, Eq)]
struct Bills {
    /// As the dump is opened, nothing read.
    opened: Vec<String>,
    /// The mapping pass's.
    parse: Bill,
    /// Once it has mapped the whole dump.
    parsed: Vec<String>,
    /// The query's replay's.
    query: Bill,
    /// While its first reader reads its first row.
    reading: Vec<String>,
    /// Once every row is read and its streams dropped, its plan kept.
    read: Vec<String>,
}

/// What a test states of one moment's pools.
fn alike(pools: &[&str]) -> Vec<String> {
    pools.iter().map(|pool| pool.to_string()).collect()
}

/// **`path` opened, parsed whole and [`TABLE`] queried, as `pgdt query` does
/// each**: a pass carved by what the file recommends at [`JOBS`] readers, and
/// the replay by what it plans before it reads, its line, its readers' rows
/// and its span carved beside them, both under [`ALLOWANCE`].
async fn bills_of(path: &Path) -> Bills {
    let opening = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
    let opened = pools();
    let read = ReadOptions::default();
    let request = ArrangementRequest::of(opening.source.as_ref(), read.chunk(), Some(JOBS));
    let parse = Arrangement::resolve(&ALLOWANCE, request).unwrap();
    let invalid = PostgresInvalidValues::Default;
    let token = CancellationToken::new();
    let request = StatisticsRequest::DATA;
    let run = map_file(opening, read, &parse, invalid, &request, &token).await.unwrap();
    let dump = Dump::mapped(run).await.unwrap();
    let parsed = pools();

    let table = dump.table(&selector(TABLE)).unwrap().expect("the table is in every fixture");
    let options = QueryOptions::default();
    let request = ArrangementRequest {
        line_charge: table.line_charge(read, &options).unwrap(),
        reader_charge: table.reader_charge(read, &options).unwrap(),
        span: table.span_charge(read, &options).unwrap(),
        ..ArrangementRequest::planned(table.source().as_ref(), read.chunk(), Some(JOBS))
    };
    let query = Arrangement::resolve(&ALLOWANCE, request).unwrap();
    let plan = table.plan(read, options, &query).unwrap();
    let mut first = plan.stream(0, 1);
    first.next().await.expect("a row").unwrap();
    let reading = pools();
    drop(first);
    let batches: Vec<_> = plan.in_file_order(8192).collect().await;
    let rows: usize = batches.into_iter().map(|batch| batch.unwrap().num_rows()).sum();
    assert!(rows > 1, "the table and its descendants hold rows");
    let read = pools();
    Bills { opened, parse: bill(&parse), parsed, query: bill(&query), reading, read }
}

/// [`inheritance_fixture`]'s plain dump compressed whole under `suffix`, in
/// `dir`.
fn compressed(dir: &Path, suffix: &str) -> std::path::PathBuf {
    let plain = std::fs::read(inheritance_fixture(16, "default")).unwrap();
    let path = dir.join(format!("default.sql{suffix}"));
    std::fs::write(&path, compressed_as(&plain, suffix)).unwrap();
    path
}

/// The pool every file opened unread holds: its chunk pool, at the slot it
/// keeps unannounced.
const UNREAD: &str = "1 chunk 8388608x4+0";

/// **A plain file is one chunk pool**, seating its run's readers.
#[tokio::test]
async fn a_plain_file_holds_one_pool() {
    let _alone = ALONE.lock().await;
    let file = alike(&["1 chunk 1048576x4+0"]);
    let expected = Bills {
        opened: alike(&[UNREAD]),
        parse: (2, Some(2 << 20)),
        parsed: file.clone(),
        query: (2, Some(128 << 20)),
        reading: file.clone(),
        read: file,
    };
    assert_eq!(bills_of(&inheritance_fixture(16, "default")).await, expected);
}

/// **A custom archive's query holds one pool an entry beside its file's**:
/// the entry read sized by the run, those not yet read at the default, and
/// once read each giving back all it held, the file's unregistered.
#[tokio::test]
async fn a_custom_archive_holds_a_pool_an_entry_read() {
    let _alone = ALONE.lock().await;
    let file = "1 chunk 1048576x4+0";
    let expected = Bills {
        opened: alike(&[UNREAD]),
        parse: (2, Some(4653056)),
        parsed: alike(&[file]),
        query: (2, Some(128 << 20)),
        reading: alike(&["2 chunk 1048576x4+0", "6 chunk 8388608x4+0"]),
        read: alike(&["7 chunk 1048576x0+0", file]),
    };
    assert_eq!(bills_of(&archive_fixture(16, "inheritance", "custom").0).await, expected);
}

/// **A directory archive's query holds two pools a compressed entry**, its
/// file's and its decode's, beside `toc.dat`'s: no run is registered with an
/// entry's file, which stays at the default.
#[tokio::test]
async fn a_directory_archive_holds_two_pools_a_compressed_entry() {
    let _alone = ALONE.lock().await;
    let contents = "1 chunk 1048576x4+0";
    let expected = Bills {
        opened: alike(&[UNREAD]),
        parse: (2, Some(4653056)),
        parsed: alike(&[contents]),
        query: (2, Some(128 << 20)),
        reading: alike(&["2 chunk 1048576x4+0", "13 chunk 8388608x4+0"]),
        read: alike(&["7 chunk 1048576x0+0", contents, "7 chunk 8388608x4+0"]),
    };
    let directory = directory_fixture(16, "inheritance", "directory");
    assert_eq!(bills_of(&directory).await, expected);
}

/// **A tar archive is its file's one pool**, every member read through it.
#[tokio::test]
async fn a_tar_archive_holds_its_file_s_pool() {
    let _alone = ALONE.lock().await;
    let file = alike(&["1 chunk 1048576x4+0"]);
    let expected = Bills {
        opened: alike(&[UNREAD]),
        parse: (2, Some(2 << 20)),
        parsed: file.clone(),
        query: (2, Some(128 << 20)),
        reading: file.clone(),
        read: file,
    };
    assert_eq!(bills_of(&tar_fixture(16, "inheritance", "tar")).await, expected);
}

/// **A file a first pass reads holds the pass's pool, and from its hand-over
/// the indexed source's two beside it**: the pass's chunk pool read at the
/// indexed one's size, both narrowed where a query's budget is.
#[tokio::test]
async fn a_first_pass_holds_its_pool_beside_the_indexed_source_s() {
    let _alone = ALONE.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let handed = alike(&["2 chunk 1048576x4+0", "1 parcel 5968x3+1"]);
    let narrowed = alike(&["2 chunk 1048576x2+0", "1 parcel 5968x3+1"]);
    let expected = |parse, query, reading: &Vec<String>| Bills {
        opened: alike(&[UNREAD]),
        parse: (2, Some(parse)),
        parsed: handed.clone(),
        query: (2, Some(query)),
        reading: reading.clone(),
        read: handed.clone(),
    };
    for (suffix, parse, query, reading) in [
        (".gz", 4718592, 2326086, &narrowed),
        (".zst", 41561060, 20747478, &handed),
        (".lz4", 72352336, 2655030, &narrowed),
    ] {
        let found = bills_of(&compressed(dir.path(), suffix)).await;
        assert_eq!(found, expected(parse, query, reading), "{suffix}");
    }
}

/// **An `.xz` file holds its chunk pool and its parcel pool from its open**,
/// its seek table read there.
#[tokio::test]
async fn an_xz_file_holds_a_chunk_and_a_parcel_pool() {
    let _alone = ALONE.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let sized = alike(&["1 chunk 1048576x4+0", "1 parcel 4096x2+2"]);
    let expected = Bills {
        opened: alike(&[UNREAD, "1 parcel 4096x4+0"]),
        parse: (2, Some(18965920)),
        parsed: sized.clone(),
        query: (2, Some(18965920)),
        reading: sized.clone(),
        read: sized,
    };
    assert_eq!(bills_of(&compressed(dir.path(), ".xz")).await, expected);
}
