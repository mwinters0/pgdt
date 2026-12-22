//! The local file source: positioned reads into the buffer pool.

use std::future::Future;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use bytes::Bytes;

use pgdt_core::{Error, Result};

use crate::parallelism::WorkerMemory;
use crate::partition::Partitioning;

use super::holdings::Holdings;
use super::pool::{BufferPool, POOL_MAX_BYTES};
use super::{
    BlockingRead, ByteRangeSource, Extent, ReadingRun, Recommendation, WaitPolicy, read_within,
};

/// How many read chunks one piece of a plain file's window covers
/// ([`LocalFileSource::partitions`]) — **the cut width, never the charge**:
/// a reader holds one chunk while it scans, and is billed that
/// (`docs/design/decisions.md`, "D8").
///
/// **A piece is not one chunk, because a worker reads its piece and then
/// one chunk more**: `pgdt_mapping::interior`'s `scan_partition` reads `[start, end)` and
/// a chunk-sized tail read follows to finish the line ending at or past `end`,
/// so those bytes are the next partition's body read a second time
/// (`docs/design/decisions.md`, "D52"). The waste is `chunk / partition`, paid
/// per partition, so this multiple caps it at the multiple's reciprocal.
///
/// **The product is capped at [`POOL_MAX_BYTES`].** Nothing allocates a
/// piece-length buffer, so what the cap bounds is the **cut** alone. The
/// multiple therefore shrinks as the chunk asked about grows, reaching **one**
/// at [`POOL_MAX_BYTES`] and above.
///
/// **The shipped default sits exactly on the cap** — this multiple of
/// [`crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES`] is [`POOL_MAX_BYTES`] — and the three constants
/// are justified independently, so
/// [`a_shipped_plain_piece_is_eight_whole_chunks`] is what stops a later
/// change to either from silently capping the default configuration.
/// *Rejected:* deriving this from [`POOL_MAX_BYTES`].
pub(crate) const PLAIN_PARTITION_CHUNKS: usize = 8;

/// What [`Error::File`] says was being done to a local dump that failed to
/// open — every opener's, compressed or not.
pub(crate) const OPEN_DUMP: &str = "open the dump at";
/// What [`Error::File`] says was being done to a local dump a read or a
/// `stat` of failed.
pub(crate) const READ_DUMP: &str = "read the dump at";

/// `cause`, met doing `doing` to the dump at `path`.
pub(crate) fn dump_failure(
    doing: &'static str,
    path: &Path,
) -> impl FnOnce(std::io::Error) -> Error {
    let path = path.to_path_buf();
    move |cause| Error::file(doing, path, cause)
}

/// A local file, read by blocking positioned reads: on a `spawn_blocking`
/// task for the async read (`tokio` has no native async positioned-read), or
/// on the caller's own blocking thread through
/// [`ByteRangeSource::blocking_read`]. See `docs/design/decisions.md`, "D10".
///
/// **Its pool is its owner's stored bytes' pool** ([`Holdings`]), which every
/// plain and archive source of the dump it is part of reads a file into, and
/// which hears what it is told of the runs reading it
/// (`docs/design/decisions.md`, "D327").
pub struct LocalFileSource {
    path: Arc<Path>,
    file: Arc<std::fs::File>,
    /// What the dump's readers hold, its pool among it.
    holdings: Holdings,
    /// Its owner's stored bytes' pool.
    pub(super) pool: Arc<BufferPool>,
    /// What a reader of the archive this holds decodes an entry in, zero where
    /// it holds none or decodes nothing
    /// ([`ByteRangeSource::hint_entry_decode`]).
    entry_decode: AtomicU64,
}

impl LocalFileSource {
    /// The file at `path`, the root of a dump of its own: an owner made for
    /// it alone.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_in(path, &Holdings::new())
    }

    /// The file at `path`, read into what `holdings` owns: a source of the
    /// dump it owns what that dump's readers hold for.
    pub fn open_in(path: impl AsRef<Path>, holdings: &Holdings) -> Result<Self> {
        let path = path.as_ref();
        let file = std::fs::File::open(path).map_err(dump_failure(OPEN_DUMP, path))?;
        Ok(Self {
            path: Arc::from(path),
            file: Arc::new(file),
            holdings: holdings.clone(),
            pool: holdings.stored(),
            entry_decode: AtomicU64::new(0),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What the readers of the dump it is part of hold, its pool among it.
    pub fn holdings(&self) -> &Holdings {
        &self.holdings
    }

    /// The readers still reading it.
    #[cfg(test)]
    pub(crate) fn seated(&self) -> usize {
        self.holdings.seated()
    }

    /// The read both [`ByteRangeSource::read_range`] and
    /// [`ByteRangeSource::blocking_read`] make.
    fn plain_read(&self) -> PlainRead {
        PlainRead {
            path: Arc::clone(&self.path),
            file: Arc::clone(&self.file),
            pool: Arc::clone(&self.pool),
        }
    }
}

/// A positioned read into the buffer pool, on the calling thread: the one
/// body of this source's reads (`docs/design/decisions.md`, "D280").
struct PlainRead {
    path: Arc<Path>,
    file: Arc<std::fs::File>,
    pool: Arc<BufferPool>,
}

impl BlockingRead for PlainRead {
    /// **The slot is taken here, on the blocking thread**: `obtain` blocks for
    /// a loop that granted the wait, and blocking the runtime thread that is
    /// meant to be driving the sibling reads which would free a slot is the
    /// one way to turn that wait into a deadlock. A read that fails drops its
    /// buffer, whose `Drop` releases it to the pool as any holder's does.
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        let mut slot = self.pool.obtain(len);
        self.file
            .read_exact_at(&mut slot.as_mut()[..len], offset)
            .map_err(dump_failure(READ_DUMP, &self.path))?;
        #[cfg(feature = "introspect")]
        slot.wrote(len, pgdt_core::internal::Wrote::Read);
        Ok(Bytes::from_owner(slot).slice(..len))
    }

    /// Within the file's length as it stands, as the async read's default
    /// reads within [`ByteRangeSource::extent`]'s.
    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        let end = self.file.metadata().map_err(dump_failure(READ_DUMP, &self.path))?.len();
        read_within(self, end, offset, len)
    }
}

impl ByteRangeSource for LocalFileSource {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        let read = self.plain_read();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || read.read_range(offset, len))
                .await
                .map_err(Error::join)?
        })
    }

    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        Some(Arc::new(self.plain_read()))
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move {
            let file = Arc::clone(&self.file);
            let len = tokio::task::spawn_blocking(move || file.metadata().map(|m| m.len()))
                .await
                .map_err(Error::join)?
                .map_err(dump_failure(READ_DUMP, &self.path))?;
            Ok(Extent::Exact(len))
        })
    }

    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        Box::pin(async move {
            let file = Arc::clone(&self.file);
            let mtime =
                tokio::task::spawn_blocking(move || file.metadata().and_then(|m| m.modified()))
                    .await
                    .map_err(Error::join)?
                    .map_err(dump_failure(READ_DUMP, &self.path))?;
            Ok(Some(mtime))
        })
    }

    /// **The pool's one non-size rule.** A read loop announcing its chunk size
    /// is what lets a buffer of that length be kept above `POOL_MAX_BYTES`,
    /// so a raised `ReadOptions::chunk_size_bytes` keeps its pooling instead of
    /// paying a fresh `calloc` per chunk. The cost is bounded and is the
    /// caller's own number: `BufferPool::slots` buffers of the size it asked
    /// for.
    fn hint_read_size(&self, len: usize) {
        self.holdings.hint_read_size(len);
    }

    /// **Anywhere, pieces `PLAIN_PARTITION_CHUNKS` read chunks wide, one
    /// chunk a reader.** A positioned read costs the same at every offset, so
    /// nothing about this source prefers one split point to another.
    ///
    /// The unit both are stated in is the `chunk` asked of, so one already at
    /// or past `POOL_MAX_BYTES` is a piece on its own. The budget moves
    /// neither.
    ///
    /// **The charge is what a reader holds, and the cut is sized apart from
    /// it** (`docs/design/decisions.md`, "D8").
    /// `pgdt_mapping::interior`'s `scan_partition` reads a [`PartitionRead::Chunked`](crate::PartitionRead::Chunked)
    /// piece one announced chunk at a time, waiting for a slot where it
    /// granted the wait, so this source holds a chunk a reader, `POOL_DEPTH`
    /// at the fewest where the budget holds them ([`LocalFileSource::hint_run`]), and
    /// [`Partitioning::partition_bytes`] bills that chunk
    /// (`docs/design/decisions.md`, "D4").
    fn partitions(&self, _range: Range<u64>, chunk: usize, _budget: u64) -> Partitioning {
        let piece = chunk.saturating_mul(PLAIN_PARTITION_CHUNKS).min(POOL_MAX_BYTES).max(chunk);
        Partitioning::anywhere(piece as u64, chunk as u64)
    }

    /// **A ceiling at the CPUs this process was given**, which a mapping
    /// pass probes up to from one and a query's replay reads at its floor,
    /// one: whether a second reader pays is the device's and the dump's,
    /// never this file's to know (`docs/design/decisions.md`, "D2", "D201").
    /// A failure to read the count answers a ceiling of one.
    ///
    /// **One, of an archive whose entries are compressed**: a mapping pass
    /// reads them one after another, each by one reader, so a second would be
    /// charged its decode and read nothing (`docs/design/decisions.md`,
    /// "D306").
    fn default_workers(&self) -> Recommendation {
        if self.entry_decode.load(Ordering::Relaxed) > 0 {
            return Recommendation::Workers(1);
        }
        let cpus = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
        Recommendation::Ceiling(cpus)
    }

    /// **What a reader holds: the one chunk it reads.**
    /// So an allowance carves a plain budget as it carves a compressed one,
    /// and a parked reader is credited the chunk its seat gives back
    /// (`docs/design/decisions.md`, "D4", "D83", "D162"); a replay's batch is
    /// carved beside it by the replay (`ArrangementRequest::span`, "D84").
    ///
    /// **Of an archive whose entries are compressed, what a reader of one
    /// holds**: its decode, which no floor shrinks ("D288"), and the last
    /// chunk it kept beside the one it reads ([`EntrySource`](crate::EntrySource)).
    fn default_worker_memory(&self, chunk: usize) -> Option<WorkerMemory> {
        let chunk = chunk as u64;
        Some(match self.entry_decode.load(Ordering::Relaxed) {
            0 => WorkerMemory::per_worker(chunk),
            decoder => WorkerMemory::per_worker(2 * chunk + decoder).decoding(decoder),
        })
    }

    fn hint_entry_decode(&self, decoder: u64) {
        self.entry_decode.store(decoder, Ordering::Relaxed);
    }

    /// **Its owner's to hear: the pool seats the readers of every run
    /// reading, `POOL_DEPTH` its floor, where their budgets afford them**
    /// (`Seats::depth`). A mapping pass's reader holds one chunk while it
    /// scans it, so a `parse` at `--jobs n` runs `n` fused workers against `n`
    /// chunk slots, and a worker blocks for a slot only where the budget
    /// affords fewer. Below `POOL_DEPTH` readers the depth is the *replay*
    /// path's, which retains chunks past the read that produced them.
    fn hint_run(&self, run: ReadingRun, reading: bool) {
        self.holdings.hear(run, reading);
    }

    /// **A parked reader's seat comes off its owner's depth**, and the free
    /// chunks over it are dropped at once; resuming puts it back
    /// (`docs/design/decisions.md`, "D162"). The budget stands.
    // Deficiency register: `deficiency: KD203` — the depth is floored at
    // `POOL_DEPTH` for the replay's retained chunks (`Seats::depth`), and the
    // budget a mapping pass is carved holds a chunk a reader, so while fewer
    // than `POOL_DEPTH` readers read the slots stay at the lesser of the
    // readers carved and `POOL_DEPTH`, and
    // the chunk a parked reader dropped stays on the free list: the ledger
    // lends what `Terms` credits it, up to `POOL_DEPTH` chunks still
    // resident. **(c) unowned**; promoted by a chunk large beside a ledger's
    // room, or a phase reworking the pool's depth, the fix a floor the
    // replay's retention alone states.
    fn hint_parked(&self, parked: bool) {
        self.holdings.park(parked);
    }

    /// **Its owner's to state**, to each of its pools. A loop that permits
    /// a wait gets one: its reads block for a free chunk buffer rather than
    /// allocating past the stated budget. A loop that does not permit one
    /// allocates, because the buffers it is holding may be the only ones that
    /// could free a slot.
    fn hint_wait_policy(&self, policy: WaitPolicy) {
        self.holdings.set_policy(policy);
    }
}

#[cfg(test)]
mod tests;
