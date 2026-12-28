//! **What a mapping pass keeps alive while it reads a block or a run in
//! pieces**: the parcels its bill counts and none beside them
//! (`WorkerMemory`), the leader letting go of the chunk it read the header in
//! once the split is arranged (`ChunkedScanner::let_go`).
//!
//! Every line is far shorter than a parcel, so no piece's last one runs past
//! its neighbour's first, where it would decode one no reader is billed
//! (`KD263`).
//!
//! **And what it decodes again of blocks a few parcels long**, the pieces out
//! past each one's end reading what the next is read out of
//! (`docs/design/decisions.md`, "D342"); and of a block over pallets of several
//! parcels, each piece holding the parcel it is in ("D325").

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

use bytes::Bytes;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheMode, Opened};
use pgdt_io::internal::{most_parcels_alive, parcels_decoded, zstd_indexed_in_memory};
use pgdt_io::{
    Allowance, Arrangement, ArrangementRequest, ByteRangeSource, CompressedFileSource,
    CompressionIndex, Extent, LocalFileSource, Origin, OwnedSource, Partitioning,
};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::PostgresInvalidValues;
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

/// The laps of two pieces or more a pass's probe timed, each a `debug` event
/// under `pgdt::probe`: that its split was taken.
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
    let split = Split::default();
    let subscriber = tracing_subscriber::registry().with(split.clone());
    let _default = tracing::subscriber::set_default(subscriber);
    let read = ReadOptions::default().with_chunk_size(CHUNK);
    let request = ArrangementRequest::of(opened.source.as_ref(), CHUNK, Some(jobs));
    let arrangement = Arrangement::resolve(&Allowance::Stated(1 << 30), request).unwrap();
    assert_eq!(arrangement.parallelism().jobs(), jobs, "{what}");
    let (invalid, token) = (PostgresInvalidValues::Default, CancellationToken::new());
    let request = StatisticsRequest::METADATA;
    let run = map_file(opened, read, &arrangement, invalid, &request, &token).await.unwrap();
    assert!(split.0.load(Ordering::Relaxed) > 0, "{what}: read by the serial loop");
    run.index.blocks().map(|block| block.record.row_count).collect()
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
        // count (`KD263`), where the first it reads was dropped.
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
/// first line out of while the pieces are out**: no read of theirs begins
/// beside one.
#[tokio::test]
async fn a_leader_lets_its_chunk_go_before_a_piece_reads() {
    let dir = tempfile::tempdir().unwrap();
    for (what, text) in texts() {
        let path = dir.path().join(format!("{what}.sql"));
        std::fs::write(&path, &text).unwrap();
        // Where the serial loop's chunk begins, the prologue read apart.
        let byte = text.find(if what == "block" { "COPY " } else { "INSERT " }).unwrap() as u64;
        let (first, beside) = (Mutex::default(), AtomicUsize::new(0));
        let wrap = |inner| Watched { inner, byte, first, beside };
        let file = OwnedSource::from(LocalFileSource::open(&path).unwrap());
        let (watched, source) = file.wrapped(wrap);
        let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
        mapped(opened, 2, what).await;
        assert!(watched.first.lock().unwrap().is_some(), "{what}: no read watched");
        assert_eq!(watched.beside.load(Ordering::Relaxed), 0, "{what}: reads beside its chunk");
    }
}
