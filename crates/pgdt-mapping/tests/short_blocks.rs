//! **What a mapping pass reads of a dump of short `COPY` blocks or `INSERT`
//! runs, split among several readers**: one whose end is in the chunk the leader
//! holds is read on by it, and any other is entered one piece wide and widens by
//! one (`docs/design/decisions.md`, "D341"), so a dump of either is read about
//! twice at most, or three times where each is just over a chunk, whatever the count.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bytes::Bytes;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_io::{
    Allowance, Arrangement, ArrangementRequest, ByteRangeSource, Extent, Jobs, LocalFileSource,
    OwnedSource, Partitioning,
};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;

/// What each read asks for.
const CHUNK: usize = 1 << 10;

/// The chunks a piece of a plain file holds, at a chunk this short.
const PIECE_CHUNKS: usize = 8;

/// The blocks or runs of each dump.
const BLOCKS: usize = 40;

/// A plain file whose reads' bytes are summed.
struct Counting {
    inner: Arc<dyn ByteRangeSource>,
    read: AtomicU64,
}

impl ByteRangeSource for Counting {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Bytes>> + Send + '_>> {
        self.read.fetch_add(len as u64, Ordering::Relaxed);
        self.inner.read_range(offset, len)
    }
    fn extent(&self) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Extent>> + Send + '_>> {
        self.inner.extent()
    }
    fn partitions(&self, range: std::ops::Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        self.inner.partitions(range, chunk, budget)
    }
}

/// A dump of [`BLOCKS`] blocks, each of `bytes` bytes of eight-byte rows.
fn dump(bytes: usize) -> String {
    let mut file = String::from("CREATE TABLE public.t (\n    a integer\n);\n\n");
    for _ in 0..BLOCKS {
        file.push_str("COPY public.t (a) FROM stdin;\n");
        (0..bytes / 8).for_each(|row| file.push_str(&format!("{:07}\n", 1_000_000 + row)));
        file.push_str("\\.\n\n");
    }
    file
}

/// A dump of [`BLOCKS`] runs, of two tables by turns, each of `bytes` bytes and
/// up to a statement more.
fn runs(bytes: usize) -> String {
    let mut file = String::from("SET standard_conforming_strings = on;\n\n");
    for table in ["t", "u"] {
        file.push_str(&format!("CREATE TABLE public.{table} (\n    a integer\n);\n\n"));
    }
    for table in ["t", "u"].iter().cycle().take(BLOCKS) {
        let statement = |row| format!("INSERT INTO public.{table} VALUES ({row});\n");
        let rows = bytes.div_ceil(statement(1_000_000).len());
        (0..rows).for_each(|row| file.push_str(&statement(1_000_000 + row)));
        file.push_str("\n\n");
    }
    file
}

/// How many times over its length `file` is read by a parse at `jobs`.
async fn times_read(file: &str, jobs: usize) -> f64 {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("short.sql");
    std::fs::write(&path, file).unwrap();
    let source = OwnedSource::from(LocalFileSource::open(&path).unwrap());
    let (counting, source) = source.wrapped(|inner| Counting { inner, read: AtomicU64::new(0) });
    let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
    let request = ArrangementRequest {
        jobs: Jobs::Stated(jobs),
        ..ArrangementRequest::recommended(jobs, None)
    };
    let arrangement = Arrangement::resolve(&Allowance::NoneFound, request).unwrap();
    let read = ReadOptions::default().with_chunk_size(CHUNK);
    let (invalid, cancel) = (PostgresInvalidValues::Default, CancellationToken::new());
    let request = StatisticsRequest::METADATA;
    let run = map_file(opened, read, &arrangement, invalid, &request, &cancel).await.unwrap();
    let blocks: Vec<_> = run.index.blocks().map(|block| block.record.row_count).collect();
    let bytes = file.len() as f64;
    assert_eq!(blocks.len(), BLOCKS, "{jobs} readers");
    let rows = file.matches("\n1").count() + file.matches("(1").count();
    assert_eq!(blocks.iter().sum::<u64>(), rows as u64, "{jobs} readers");
    counting.read.load(Ordering::Relaxed) as f64 / bytes
}

/// **A dump of blocks from a sixteenth of a chunk to half a piece is read about
/// twice at most, at any count**: one whose end is in the chunk the leader holds
/// is read on by it, and any other by one piece, up to a chunk past its end, and
/// the leader a chunk from that end. **But for one just over a chunk, read about
/// three times**, its piece reading two chunks of it.
#[tokio::test]
async fn blocks_far_smaller_than_a_piece_are_read_about_twice_at_most() {
    let half_piece = PIECE_CHUNKS / 2 * CHUNK;
    for (bytes, most) in [
        (CHUNK / 16, 2.1),
        (CHUNK / 4, 2.1),
        (CHUNK / 2, 2.1),
        (3 * CHUNK / 4, 2.1),
        (CHUNK - 64, 2.1),
        (CHUNK + 16, 3.1),
        (3 * CHUNK / 2, 2.1),
        (2 * CHUNK, 2.1),
        (3 * CHUNK, 2.1),
        (half_piece, 2.1),
    ] {
        let file = dump(bytes);
        for jobs in [2, 4, 24] {
            let times = times_read(&file, jobs).await;
            let read = format!("blocks of {bytes} bytes, {jobs} readers: read {times} times");
            assert!((1.0..=most).contains(&times), "{read}");
        }
    }
}

/// **A dump of runs from a sixteenth of a chunk to two chunks is read so too**: a
/// run the chunk in hand holds whole is found by lexing that chunk, and read on
/// out of it, and one just past a chunk is read as a block is. The shortest
/// make a file of a few chunks, whose prologue is one of them.
#[tokio::test]
async fn runs_far_smaller_than_a_piece_are_read_about_twice_at_most() {
    for (bytes, most) in [
        (CHUNK / 16, 2.2),
        (CHUNK / 4, 2.1),
        (CHUNK / 2, 2.1),
        (3 * CHUNK / 4, 2.1),
        (CHUNK - 128, 2.1),
        (CHUNK + 16, 3.1),
        (3 * CHUNK / 2, 2.1),
        (2 * CHUNK, 2.1),
    ] {
        let file = runs(bytes);
        for jobs in [2, 4, 24] {
            let times = times_read(&file, jobs).await;
            let read = format!("runs of {bytes} bytes, {jobs} readers: read {times} times");
            assert!((1.0..=most).contains(&times), "{read}");
        }
    }
}

/// **What a block ending in its first piece is read does not grow with the
/// readers**, whether the leader reads it or that piece does.
#[tokio::test]
async fn a_block_of_one_piece_is_read_alike_at_every_count() {
    for bytes in [CHUNK / 16, CHUNK / 2, 3 * CHUNK, (PIECE_CHUNKS - 1) * CHUNK] {
        let file = dump(bytes);
        let two = times_read(&file, 2).await;
        for jobs in [4, 24] {
            let times = times_read(&file, jobs).await;
            assert_eq!(times, two, "blocks of {bytes} bytes, {jobs} readers");
        }
    }
}

/// **A block of several pieces is read past its end by no more pieces than it
/// has folded** (`docs/design/decisions.md`, "D341"), so about twice at most
/// however many the readers, each of those pieces reading a chunk past its own
/// end too.
#[tokio::test]
async fn a_block_of_several_pieces_is_read_about_twice_at_most() {
    for pieces in [2, 5] {
        let file = dump(pieces * PIECE_CHUNKS * CHUNK + PIECE_CHUNKS / 2 * CHUNK);
        for jobs in [4, 24] {
            let times = times_read(&file, jobs).await;
            let read = format!("blocks of {pieces} pieces and a half, {jobs} readers: {times}");
            assert!((1.0..=2.2).contains(&times), "{read}");
        }
    }
}
