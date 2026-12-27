//! **What a mapping pass reads of a dump of short `COPY` blocks, split among
//! several readers**: a block is entered one piece wide and doubles
//! (`docs/design/decisions.md`, "D341"), so one ending in its first piece is
//! read once, whatever the count.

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

/// The blocks of each dump.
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
    assert_eq!(blocks.iter().sum::<u64>(), file.matches("\n1").count() as u64, "{jobs} readers");
    counting.read.load(Ordering::Relaxed) as f64 / bytes
}

/// **A dump of blocks far smaller than a piece is read about twice at most, by
/// four readers**, down to blocks of two chunks: a block's one piece reads it
/// and up to a chunk past its end, and the leader a chunk from that end.
#[tokio::test]
async fn blocks_far_smaller_than_a_piece_are_read_about_twice_at_most() {
    for chunks in [2, 3, PIECE_CHUNKS / 2] {
        let times = times_read(&dump(chunks * CHUNK), 4).await;
        assert!((1.0..=2.1).contains(&times), "blocks of {chunks} chunks: read {times} times");
    }
}

/// **What a block ending in its first piece is read does not grow with the
/// readers**, one far shorter than a chunk among them, which is read two chunks
/// at any count (`KD22`).
#[tokio::test]
async fn a_block_of_one_piece_is_read_alike_at_every_count() {
    for bytes in [CHUNK / 16, CHUNK / 2, 3 * CHUNK, (PIECE_CHUNKS - 1) * CHUNK] {
        let file = dump(bytes);
        let two = times_read(&file, 2).await;
        for jobs in [4, 24] {
            assert_eq!(
                times_read(&file, jobs).await,
                two,
                "blocks of {bytes} bytes, {jobs} readers"
            );
        }
    }
}
