//! **What a mapping pass keeps alive while it reads a block or a run in
//! pieces**: the parcels its bill counts and none beside them
//! (`WorkerMemory`), the leader letting go of the chunk it read the header in
//! once the split is arranged (`ChunkedScanner::let_go`).
//!
//! Every line but one test's is far shorter than a parcel, so no piece's last one
//! runs past its neighbour's first, where it would decode one beside them, drawn
//! for on the run's ledger (`docs/design/decisions.md`, "D348").
//!
//! **And what it decodes again of blocks a few parcels long**, the pieces out
//! past each one's end reading what the next is read out of
//! (`docs/design/decisions.md`, "D342"); and of a block over pallets of several
//! parcels, each piece holding the parcel it is in ("D325"), a framed entry's
//! chunks copied out of it among them ("D343").

use std::future::Future;
use std::num::NonZeroU64;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use bytes::Bytes;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheMode, Opened, colocated_path};
use pgdt_dump::internal::entry_source;
use pgdt_fixtures::{EntryMethod, WIDE_TABLE, WideRows, WideStored, wide_archive};
use pgdt_io::internal::{most_parcels_alive, parcels_decoded, zstd_indexed_in_memory};
use pgdt_io::{
    Allowance, Arrangement, ArrangementRequest, ByteRangeSource, CompressedFileSource,
    CompressionIndex, Extent, FetchedCompressedSource, LocalFileSource, Origin, OwnedSource,
    Partitioning,
};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::{ArchiveEntry, DumpIndex, EntryData, PostgresInvalidValues};
use tokio_util::sync::CancellationToken;
use tracing_subscriber::layer::{Context, SubscriberExt};

/// The rows of each text, enough for a couple of hundred parcels.
const ROWS: usize = 40_000;

/// What each read asks for: a fraction of a parcel, and past the DDL, so the
/// first read holds the block's header or the run's opening line.
const CHUNK: usize = 1 << 10;

/// The plaintext of each block of the `.xz` files, and so of each parcel.
const PARCEL: u64 = 4 << 10;

/// A dump of one `COPY` block, and one of one `INSERT` run.
fn texts() -> [(&'static str, String); 2] {
    let ddl = "SET standard_conforming_strings = on;\n\n\
               CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n";
    let mut block = format!("{ddl}COPY public.t (a, b) FROM stdin;\n");
    let mut run = ddl.to_owned();
    for i in 0..ROWS {
        block.push_str(&format!("{i}\tvalue {}\n", i * 7919 % 10_007));
        let (opens, ends) = (i % 5 == 0, i % 5 == 4);
        run.push_str(if opens { "INSERT INTO public.t VALUES\n" } else { "" });
        run.push_str(&format!("\t({i}, 'value {}')", i * 7919 % 10_007));
        run.push_str(if ends { ";\n" } else { ",\n" });
    }
    block.push_str("\\.\n\n");
    run.push_str("\n\n");
    [("block", block), ("run", run)]
}

/// `text` written to `path` by `xz`, a parcel a block, its dictionary the
/// smallest there is: a split wants more of the file left than one reader is
/// billed, its decoder's dictionary with it.
fn xz(text: &str, path: &Path) {
    let plain = path.with_extension("");
    std::fs::write(&plain, text).unwrap();
    let block = format!("--block-size={PARCEL}");
    let mut xz = std::process::Command::new("xz");
    let xz = xz.args([block.as_str(), "--lzma2=preset=0,dict=4KiB"]).arg(plain).status();
    let written =
        xz.expect("`xz` is not runnable, so this test cannot build its input; install it.");
    assert!(written.success(), "xz failed");
}

/// The laps a pass's probe timed, of however many pieces, each a `debug` event
/// under `pgdt::probe`: that its fold ran.
#[derive(Clone, Default)]
struct Split(Arc<AtomicUsize>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Split {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        self.0
            .fetch_add(usize::from(event.metadata().target() == "pgdt::probe"), Ordering::Relaxed);
    }
}

/// `opened` mapped by `jobs` readers of what its source bills them, under an
/// allowance affording them all, its one block or run read in pieces and
/// holding every row.
async fn mapped(opened: Opened, jobs: usize, what: &str) {
    assert_eq!(mapped_rows(opened, jobs, what).await, [ROWS as u64], "{what}");
}

/// [`mapped`], answering the rows of each block or run.
async fn mapped_rows(opened: Opened, jobs: usize, what: &str) -> Vec<u64> {
    let index = read_in_pieces(opened, (jobs, CHUNK), &StatisticsRequest::METADATA, what).await;
    index.blocks().map(|block| block.record.row_count).collect()
}

/// [`mapped`] at `request`'s level, answering the map.
async fn read_in_pieces(
    opened: Opened,
    (jobs, chunk): (usize, usize),
    request: &StatisticsRequest,
    what: &str,
) -> DumpIndex {
    let arrangement = afforded(&opened, (jobs, chunk), 0);
    read_under(opened, (&arrangement, chunk), request, what).await
}

/// `jobs` readers of what `opened`'s source bills them, under an allowance
/// affording them all, other scans having `drawn` some of it.
fn afforded(opened: &Opened, (jobs, chunk): (usize, usize), drawn: u64) -> Arrangement {
    let recorded = pgdt_io::RowWork::Recorded;
    let asked = ArrangementRequest::of(opened.source.as_ref(), chunk, recorded, Some(jobs));
    let asked = ArrangementRequest { drawn, ..asked };
    let arrangement = Arrangement::resolve(&Allowance::Stated(1 << 30), asked).unwrap();
    assert_eq!(arrangement.parallelism().jobs(), jobs);
    arrangement
}

/// [`read_in_pieces`] under `arrangement`.
async fn read_under(
    opened: Opened,
    (arrangement, chunk): (&Arrangement, usize),
    request: &StatisticsRequest,
    what: &str,
) -> DumpIndex {
    let split = Split::default();
    let subscriber = tracing_subscriber::registry().with(split.clone());
    let _default = tracing::subscriber::set_default(subscriber);
    let read = ReadOptions::default().with_chunk_size(chunk);
    let (invalid, token) = (PostgresInvalidValues::Default, CancellationToken::new());
    let run = map_file(opened, read, arrangement, invalid, request, &token).await.unwrap();
    assert!(split.0.load(Ordering::Relaxed) > 0, "{what}: read by the serial loop");
    run.index
}

/// Held by each test reading a parcel pool, whose census is the process's: two
/// at once under libtest would read each other's.
static CENSUS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// **The parcels alive at once are those `WorkerMemory` bills**, one a reader
/// and the pool's retained ones, those dropped from the retained list and
/// still viewed among them, over a split block and a split run
/// (`docs/design/decisions.md`, "D4").
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_split_keeps_alive_the_parcels_its_readers_are_billed() {
    let _census = CENSUS.lock().await;
    let dir = tempfile::tempdir().unwrap();
    for (what, text) in texts() {
        let path = dir.path().join(format!("{what}.sql.xz"));
        xz(&text, &path);
        for jobs in [2, 3, 4, 6] {
            let at = format!("{what}, {jobs} readers");
            let opened = CacheMode::DISABLED.open(&Origin::local(&path)).await.unwrap();
            // Kept past the pass, whose pool is read once it is over.
            let source = opened.source.clone();
            let memory = source.partitions(0..text.len() as u64, CHUNK, u64::MAX).worker_memory();
            let billed = memory.pool_bytes(jobs) / PARCEL + jobs as u64;
            mapped(opened, jobs, &at).await;
            // The plain dump's of the test beside this one never holds any.
            let alive = most_parcels_alive().into_iter().max().unwrap();
            assert!(alive as u64 <= billed, "{at}: {alive} parcels alive, {billed} billed");
        }
    }
}

/// **Blocks a few parcels long are not each decoded twice**: a block's end finds
/// more parcels decoded past it than are kept, and those kept are the next
/// block's first, so what is decoded again is the rest of them
/// (`docs/design/decisions.md`, "D342"). Dropped by use alone, each kept one
/// goes just before it is read, and four readers decode about twice the file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn short_blocks_are_not_decoded_twice_over() {
    let _census = CENSUS.lock().await;
    let (dir, mut text) = (tempfile::tempdir().unwrap(), String::new());
    let (blocks, rows) = (40, 11 * PARCEL / 2 / 8);
    for _ in 0..blocks {
        text.push_str("COPY public.t (a) FROM stdin;\n");
        (0..rows).for_each(|row| text.push_str(&format!("{:07}\n", 1_000_000 + row)));
        text.push_str("\\.\n\n");
    }
    let path = dir.path().join("short.sql.xz");
    xz(&text, &path);
    let parcels = text.len().div_ceil(PARCEL as usize);
    let opened = CacheMode::DISABLED.open(&Origin::local(&path)).await.unwrap();
    // Kept past the pass, whose pool is read once it is over.
    let _source = opened.source.clone();
    assert_eq!(mapped_rows(opened, 4, "four readers").await, vec![rows; blocks]);
    let decoded = parcels_decoded().into_iter().max().unwrap();
    assert!(decoded < parcels * 8 / 5, "{decoded} decodes of {parcels} parcels");
}

/// **A block over pallets of several parcels is decoded once**, but for the few
/// below, and holds the parcels it is billed: a piece reads its own rows a parcel
/// at a time, so no parcel it is in the middle of is dropped, and each pallet's
/// first, which the piece before ends its last line in, is kept past those a
/// piece has gone by (`docs/design/decisions.md`, "D325", "D342"). Dropped by
/// nearness to the fold, that first is decoded again at nearly every pallet.
///
/// **What the order leaves is two things.** The parcel the block ends in, where
/// its last piece is through it before the fold is near, and what follows the
/// block is then read on out of it. And from four readers up, where as many
/// firsts are wanted as are kept, one more while a piece out past the width has
/// its last line unread or its fold untold: a drain just then drops the furthest
/// first. That is a line's scan against a parcel's decode, so a few are allowed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_parcel_in_the_middle_of_a_pallet_is_not_decoded_again() {
    let _census = CENSUS.lock().await;
    let (dir, rows) = (tempfile::tempdir().unwrap(), 3_200_000);
    let mut text = String::from("COPY public.t (a) FROM stdin;\n");
    (0..rows).for_each(|row| text.push_str(&format!("{:07}\n", 1_000_000 + row)));
    text.push_str("\\.\n\n");
    let file = pgdt_fixtures::compressed_as(text.as_bytes(), ".zst");
    let path = dir.path().join("wide.sql.zst");
    std::fs::write(&path, &file).unwrap();
    // A parcel a block of the frame, 128 KiB of it, and a pallet two mebibytes.
    let index = CompressionIndex::Zstd(zstd_indexed_in_memory(&file, 1, 2 << 20));
    let (pallets, parcels) = (index.pallet_count(), index.parcel_count());
    let parcel = index.largest_parcel();
    assert!(pallets > 8 && parcels > 14 * pallets, "{parcels} parcels in {pallets} pallets");
    assert!(parcel > 8 * CHUNK as u64, "a parcel of {parcel} bytes is several chunks");
    for jobs in [2, 4, 6] {
        let source = CompressedFileSource::with_index(&path, index.clone()).unwrap();
        let source = OwnedSource::built(Arc::new(source));
        let opened = CacheMode::DISABLED.open_source(source.clone()).await.unwrap();
        let memory = source.partitions(0..text.len() as u64, CHUNK, u64::MAX).worker_memory();
        // From four readers up, and the one a last line's piece decodes past the
        // count, drawn for on the ledger, where the first it reads was dropped.
        let past = u64::from(jobs > 2);
        let most = memory.pool_bytes(jobs) / parcel + jobs as u64 + past;
        let at = format!("{jobs} readers");
        assert_eq!(mapped_rows(opened, jobs, &at).await, [rows], "{at}");
        let alive = most_parcels_alive().into_iter().max().unwrap();
        assert!(alive as u64 <= most, "{at}: {alive} parcels alive, {most} at most");
        let decoded = parcels_decoded().into_iter().max().unwrap();
        // The parcel the block ends in, and four firsts.
        let most = parcels + 5;
        assert!(decoded <= most, "{at}: {decoded} decodes of {parcels} parcels, {most} at most");
    }
}

/// **Lines longer than a parcel, read by readers whose ledger has no room, map as
/// one reader maps them**: a piece's last line runs through parcels its neighbour
/// has dropped or not come to, and it waits for the decode it makes of one, gives it
/// up to an earlier line and parks later readers for it, none of them for good
/// (`docs/design/decisions.md`, "D348").
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn last_lines_longer_than_a_parcel_wait_for_no_one_for_good() {
    let _census = CENSUS.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let ddl = "SET standard_conforming_strings = on;\n\n\
               CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n";
    let row = |i: usize| "z".repeat([20, 11_000, 300, 5_000, 18_000][i % 5] + i);
    let rows = 0..400;
    let copy: String = rows.clone().map(|i| format!("{i}\t{}\n", row(i))).collect();
    let inserts = |i| format!("INSERT INTO public.t VALUES ({i}, '{}');\n", row(i));
    let run: String = rows.clone().map(inserts).collect();
    let block = format!("{ddl}COPY public.t (a, b) FROM stdin;\n{copy}\\.\n\n");
    for (what, text) in [("block", block), ("run", format!("{ddl}{run}\n\n"))] {
        let path = dir.path().join(format!("{what}.sql.xz"));
        xz(&text, &path);
        let opened = async || CacheMode::DISABLED.open(&Origin::local(&path)).await.unwrap();
        for request in [StatisticsRequest::METADATA, StatisticsRequest::DATA] {
            let mut maps = Vec::new();
            for jobs in [2, 4, 6] {
                let at = format!("{what}, {jobs} readers");
                let opened = opened().await;
                let room = afforded(&opened, (jobs, CHUNK), 0).ledger().capacity().unwrap();
                let tight = afforded(&opened, (jobs, CHUNK), room);
                assert_eq!(tight.ledger().capacity(), Some(0), "{at}");
                let read = read_under(opened, (&tight, CHUNK), &request, &at);
                let read = tokio::time::timeout(Duration::from_secs(60), read).await;
                let index = read.unwrap_or_else(|_| panic!("{at}: a reader waits for good"));
                assert_eq!((tight.ledger().drawn(), tight.ledger().parked()), (0, 0), "{at}");
                let of = |block: &pgdt_model::Block| {
                    let record = &block.record;
                    (record.row_count, record.longest_line, record.census.clone())
                };
                maps.push(index.blocks().map(of).collect::<Vec<_>>());
                assert_eq!(maps[0][0].0, rows.len() as u64, "{at}");
            }
            assert!(maps.iter().all(|map| *map == maps[0]), "{what}");
        }
    }
}

/// A source declining the read on a reader's own thread and holding no parcel in
/// its other, all else its inner's, counting the places it is told.
struct Declining(Arc<dyn ByteRangeSource>, AtomicUsize);

impl ByteRangeSource for Declining {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Bytes>> + Send + '_>> {
        self.0.read_range(offset, len)
    }
    fn extent(&self) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Extent>> + Send + '_>> {
        self.0.extent()
    }
    fn partitions(&self, range: std::ops::Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        self.0.partitions(range, chunk, budget)
    }
    fn hint_folded(&self, through: Option<u64>) {
        self.1.fetch_add(1, Ordering::Relaxed);
        self.0.hint_folded(through);
    }
}

/// **A run over pallets of several parcels is decoded once**, but for the few the
/// block above has, and holds the parcels it is billed: its pieces read by chunks
/// from their start, so each holds the parcel it is in from one to the next
/// (`docs/design/decisions.md`, "D343"). Held by none between two, the fold's
/// place has it dropped as one nobody wants. A fetched file's are held in the read
/// made on the runtime (`ByteRangeSource::read_holding`).
///
/// **Over a source that holds none nothing is told either**, and a parcel is
/// dropped by its use: how many are decoded again is then the threads' scheduling,
/// and is not held to a count.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_s_piece_decodes_the_parcel_it_is_in_once() {
    let _census = CENSUS.lock().await;
    let (dir, rows) = (tempfile::tempdir().unwrap(), 800_000);
    let mut text = String::from("SET standard_conforming_strings = on;\n\n");
    text.push_str("CREATE TABLE public.t (\n    a integer\n);\n\n");
    (0..rows).for_each(|row| {
        text.push_str(&format!("INSERT INTO public.t VALUES ({});\n", 1_000_000 + row))
    });
    text.push_str("\n\n--\n-- end\n--\n\n");
    let file = pgdt_fixtures::compressed_as(text.as_bytes(), ".zst");
    let path = dir.path().join("run.sql.zst");
    std::fs::write(&path, &file).unwrap();
    // As the block's above: a parcel 128 KiB, and a pallet two mebibytes.
    let index = CompressionIndex::Zstd(zstd_indexed_in_memory(&file, 1, 2 << 20));
    let (pallets, parcels) = (index.pallet_count(), index.parcel_count());
    let (parcel, chunk) = (index.largest_parcel(), 16 << 10);
    assert!(pallets > 8 && parcels > 14 * pallets, "{parcels} parcels in {pallets} pallets");
    assert!(parcel > 7 * chunk as u64, "a parcel of {parcel} bytes is several chunks");
    enum Reads {
        Here,
        Fetched,
        Declining,
    }
    let legs = [2, 4, 6].map(|jobs| [(jobs, Reads::Here), (jobs, Reads::Fetched)]);
    for (jobs, reads) in legs.into_iter().flatten().chain([2, 4].map(|n| (n, Reads::Declining))) {
        let mut source = if matches!(reads, Reads::Fetched) {
            let stored = OwnedSource::from(LocalFileSource::open(&path).unwrap());
            let fetched =
                FetchedCompressedSource::with_index(&stored, file.len() as u64, index.clone());
            let fetched = OwnedSource::built(Arc::new(fetched.unwrap()));
            assert!(fetched.blocking_read().is_none(), "it reads on the runtime");
            fetched
        } else {
            let here = CompressedFileSource::with_index(&path, index.clone()).unwrap();
            OwnedSource::built(Arc::new(here))
        };
        let mut told = None;
        let declining = matches!(reads, Reads::Declining);
        if declining {
            let (outer, wrapped) = source.wrapped(|inner| Declining(inner, AtomicUsize::new(0)));
            (told, source) = (Some(outer), wrapped);
        }
        let opened = CacheMode::DISABLED.open_source(source.clone()).await.unwrap();
        let how = match reads {
            Reads::Here => "here",
            Reads::Fetched => "fetched",
            Reads::Declining => "declining",
        };
        let at = format!("{jobs} readers, {how}");
        let index = read_in_pieces(opened, (jobs, chunk), &StatisticsRequest::METADATA, &at).await;
        let read: Vec<u64> = index.blocks().map(|block| block.record.row_count).collect();
        assert_eq!(read, [rows], "{at}");
        let memory = source.partitions(0..text.len() as u64, chunk, u64::MAX).worker_memory();
        let most =
            memory.pool_bytes(jobs) / parcel + jobs as u64 + u64::from(declining || jobs > 2);
        let alive = most_parcels_alive().into_iter().max().unwrap();
        let decoded = parcels_decoded().into_iter().max().unwrap();
        assert!(alive as u64 <= most, "{at}: {alive} parcels alive, {most} at most");
        if let Some(told) = told {
            assert_eq!(told.1.load(Ordering::Relaxed), 0, "{at}: a place told");
        } else {
            let most = parcels + 5;
            assert!(
                decoded <= most,
                "{at}: {decoded} decodes of {parcels} parcels, {most} at most"
            );
        }
    }
}

/// **So is a run in an archive's compressed entry indexed already**, which its
/// pieces read by that index: one a stopped parse left unmapped past its entry's
/// first pass, here the pass of a reader of its bytes alone
/// (`docs/design/decisions.md`, "D343"). Over pallets of several parcels.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_indexed_zstd_entry_s_run_is_decoded_once() {
    // Fewer are decoded again than over pallets of one: a longer run shows them.
    an_indexed_entry_s_run_is_decoded_once(EntryMethod::Zstd, 1_600_000).await;
}

/// The same over pallets of one parcel each, where a piece through the one it
/// reads has the fold behind it drop it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_indexed_gzip_entry_s_run_is_decoded_once() {
    an_indexed_entry_s_run_is_decoded_once(EntryMethod::Gzip, 800_000).await;
}

/// A custom archive's entry of `rows` rows, compressed by `method`, indexed and then
/// its run read in pieces at several counts: what the pieces decode is its parcels.
async fn an_indexed_entry_s_run_is_decoded_once(method: EntryMethod, rows: u64) {
    let _census = CENSUS.lock().await;
    let (dir, chunk) = (tempfile::tempdir().unwrap(), 16 << 10);
    let stored = WideStored::Custom(method);
    let path = wide_archive(dir.path(), stored, (WideRows::Inserts, rows), |text| text).await;
    for jobs in [2, 4, 6] {
        let at = format!("{method:?}, {jobs} readers");
        let opened = CacheMode::DISABLED.open(&Origin::local(&path)).await.unwrap();
        let source = opened.source.clone();
        source.dump().space_entries(NonZeroU64::new(2 << 20).unwrap());
        let archive = opened.contents.as_ref().unwrap().index.archive.clone().unwrap();
        let wide = |entry: &&ArchiveEntry| entry.name.table.as_deref() == Some(WIDE_TABLE);
        let entry = archive.entries.iter().find(wide).unwrap();
        let EntryData::At(start) = entry.data else { panic!("{at}: its place is stated") };
        let bytes = entry_source(&source, &archive, &entry.name, start).unwrap().source();
        let mut through = 0;
        loop {
            let read = bytes.read_at_most(through, 1 << 20).await.unwrap();
            if read.is_empty() {
                break;
            }
            through += read.len() as u64;
        }
        let indexes = source.dump().compression_indexes();
        let [(_, index)] = &indexes[..] else { panic!("{at}: {} indexed", indexes.len()) };
        let parcels = index.parcel_count();
        assert!(parcels > 20, "{at}: {parcels} parcels");
        let before = parcels_decoded().into_iter().max().unwrap();
        let request = StatisticsRequest::METADATA;
        let map = read_in_pieces(opened, (jobs, chunk), &request, &at).await;
        let read = map.blocks().map(|block| block.record.row_count).max();
        assert_eq!(read, Some(rows), "{at}");
        let decoded = parcels_decoded().into_iter().max().unwrap() - before;
        // The parcel its first statement is found in, which the pieces begin in.
        let most = parcels + 1;
        assert!(decoded <= most, "{at}: {decoded} decodes of {parcels} parcels, {most} at most");
    }
}

/// An uncompressed custom archive whose widest entry is `rows` rows of a table of
/// `edge_cases`, a chunk of the archive every 4 KiB.
async fn framed(dir: &Path, rows: u64) -> Vec<u8> {
    let (fixture, _) = pgdt_fixtures::archive_fixture(16, "edge_cases", "custom-uncompressed");
    let path = dir.join("bare.dump");
    std::fs::copy(fixture, &path).unwrap();
    let opened = CacheMode::DISABLED.open(&Origin::local(&path)).await.unwrap();
    let archive = opened.contents.unwrap().index.archive.unwrap();
    let place = |entry: &ArchiveEntry| match entry.data {
        EntryData::At(at) => Some(at),
        EntryData::None | EntryData::Unplaced | EntryData::Cut => None,
    };
    let places: Vec<u64> = archive.entries.iter().filter_map(place).collect();
    let wide = archive.entries.iter().find(|entry| entry.name.table.as_deref() == Some(WIDE));
    let row = |n: u64| format!("{n:07}\t{:016x}\n", n.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let mut stream: String = (0..rows).map(row).collect();
    stream.push_str("\\.\n\n\n");
    let bytes = std::fs::read(&path).unwrap();
    let at = place(wide.unwrap()).unwrap();
    pgdt_fixtures::with_stream(&bytes, &places, at, stream.as_bytes(), 4 << 10)
}

/// The table [`framed`]'s widest entry holds the rows of.
const WIDE: &str = "public.escapes";

/// **An uncompressed custom archive inside a whole-file codec, over pallets of
/// several parcels, is back-filled decoding each once**, but for the few the block
/// above has, and holds the parcels it is billed: each chunk of a piece is a copy
/// out of a parcel, which the piece holds from one to the next
/// (`docs/design/decisions.md`, "D343"). Held by no one between them, the parcel
/// is one its reader has gone by, dropped and decoded again in the middle; and a
/// chunk asking for framed bytes past its own lets the parcel go at each end that
/// falls just inside it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_framed_piece_decodes_the_parcel_it_is_in_once() {
    let _census = CENSUS.lock().await;
    let (dir, rows) = (tempfile::tempdir().unwrap(), 1_000_000);
    let file = pgdt_fixtures::compressed_as(&framed(dir.path(), rows).await, ".zst");
    let path = dir.path().join("wide.dump.zst");
    std::fs::write(&path, &file).unwrap();
    // As the block's above: a parcel 128 KiB, and a pallet two mebibytes.
    let index = CompressionIndex::Zstd(zstd_indexed_in_memory(&file, 1, 2 << 20));
    let (pallets, parcels) = (index.pallet_count(), index.parcel_count());
    let (parcel, chunk) = (index.largest_parcel(), 16 << 10);
    assert!(pallets > 8 && parcels > 14 * pallets, "{parcels} parcels in {pallets} pallets");
    assert!(parcel > 7 * chunk as u64, "a parcel of {parcel} bytes is several chunks");
    let opened = async || {
        let source = CompressedFileSource::with_index(&path, index.clone()).unwrap();
        let source = OwnedSource::built(Arc::new(source));
        let mode = CacheMode::enabled(colocated_path(&path));
        let opened = mode.open_source(source.clone()).await.unwrap();
        // One place at least in each parcel.
        source.dump().space_entries(NonZeroU64::new(parcel).unwrap());
        (opened, source)
    };
    // The parse that keeps the entry's places, which it is cut at from then on.
    let (first, _) = opened().await;
    let (read, one) = (ReadOptions::default(), pgdt_fixtures::arranged(1));
    let (invalid, token) = (PostgresInvalidValues::Default, CancellationToken::new());
    map_file(first, read, &one, invalid, &StatisticsRequest::METADATA, &token).await.unwrap();
    let saved = std::fs::read(colocated_path(&path)).unwrap();
    for jobs in [2, 4, 6] {
        std::fs::write(colocated_path(&path), &saved).unwrap();
        let (again, source) = opened().await;
        let at = format!("{jobs} readers");
        let index = read_in_pieces(again, (jobs, chunk), &StatisticsRequest::DATA, &at).await;
        let widest = index.blocks().max_by_key(|block| block.record.row_count).unwrap();
        assert_eq!(widest.record.row_count, rows, "{at}");
        assert!(widest.record.statistics.is_some(), "{at}");
        let memory = source.partitions(0..file.len() as u64, chunk, u64::MAX).worker_memory();
        let most = memory.pool_bytes(jobs) / parcel + jobs as u64 + u64::from(jobs > 2);
        let alive = most_parcels_alive().into_iter().max().unwrap();
        let decoded = parcels_decoded().into_iter().max().unwrap();
        assert!(alive as u64 <= most, "{at}: {alive} parcels alive, {most} at most");
        let most = parcels + 5;
        assert!(decoded <= most, "{at}: {decoded} decodes of {parcels} parcels, {most} at most");
    }
}

/// A plain file whose first read beginning at one byte is watched: how many
/// others began while a view of it lived.
struct Watched {
    inner: Arc<dyn ByteRangeSource>,
    byte: u64,
    /// The watched read, live while a view of it is.
    first: Mutex<Option<Weak<()>>>,
    beside: AtomicUsize,
}

/// A read's bytes, and what lives as long as a view of them.
struct View(Bytes, #[expect(dead_code, reason = "held for its count")] Arc<()>);

impl AsRef<[u8]> for View {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl ByteRangeSource for Watched {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            let alive = Arc::new(());
            {
                let mut first = self.first.lock().unwrap();
                let beside = first.as_ref().is_some_and(|read| read.strong_count() > 0);
                self.beside.fetch_add(usize::from(beside), Ordering::Relaxed);
                if offset == self.byte {
                    first.get_or_insert_with(|| Arc::downgrade(&alive));
                }
            }
            let bytes = self.inner.read_range(offset, len).await?;
            Ok(Bytes::from_owner(View(bytes, alive)))
        })
    }
    fn extent(&self) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Extent>> + Send + '_>> {
        self.inner.extent()
    }
    fn partitions(&self, range: std::ops::Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        self.inner.partitions(range, chunk, budget)
    }
}

/// **The leader holds no view of what it read a block's header or a run's
/// first line out of while the pieces are out**, a run an archive lists among
/// them: no read of theirs begins beside one.
#[tokio::test]
async fn a_leader_lets_its_chunk_go_before_a_piece_reads() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    for (what, text) in texts() {
        let path = dir.path().join(format!("{what}.sql"));
        std::fs::write(&path, &text).unwrap();
        // Where the serial loop's chunk begins, the prologue read apart.
        let byte = text.find(if what == "block" { "COPY " } else { "INSERT " }).unwrap();
        files.push((what, path, byte, ROWS as u64));
    }
    let (rows, stored) = (WideRows::Inserts, WideStored::Tar);
    let path = wide_archive(dir.path(), stored, (rows, 4000), |text| text).await;
    let (bytes, text) = (std::fs::read(&path).unwrap(), rows.text(1));
    let first = text.lines().next().unwrap().as_bytes();
    let byte = bytes.windows(first.len()).position(|held| held == first).unwrap();
    files.push(("listed run", path, byte, 4000));
    for (what, path, byte, rows) in files {
        let byte = byte as u64;
        let (first, beside) = (Mutex::default(), AtomicUsize::new(0));
        let wrap = |inner| Watched { inner, byte, first, beside };
        let file = OwnedSource::from(LocalFileSource::open(&path).unwrap());
        let (watched, source) = file.wrapped(wrap);
        let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
        // An archive's open reads how each entry's rows are written.
        *watched.first.lock().unwrap() = None;
        assert!(mapped_rows(opened, 2, what).await.contains(&rows), "{what}");
        assert!(watched.first.lock().unwrap().is_some(), "{what}: no read watched");
        assert_eq!(watched.beside.load(Ordering::Relaxed), 0, "{what}: reads beside its chunk");
    }
}
