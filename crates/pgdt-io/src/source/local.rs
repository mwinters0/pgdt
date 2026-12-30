//! The local file source: positioned reads into the buffer pool.

use std::future::Future;
use std::ops::Range;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

use bytes::Bytes;

use pgdt_core::{Error, Result};

use crate::cores;
use crate::parallelism::{RowWork, WorkerMemory};
use crate::partition::Partitioning;

use super::holdings::{Holdings, OpenedDump};
use super::pool::{BufferPool, POOL_MAX_BYTES};
use super::{BlockingRead, ByteRangeSource, Extent, ParcelHold, Recommendation, read_within};

mod file;

pub(crate) use self::file::{DumpFile, OPEN_DUMP, READ_DUMP, dump_failure};

/// How many read chunks one piece of a plain file covers
/// ([`LocalFileSource::partitions`]) — **the cut width, never the charge**:
/// a reader holds one chunk while it scans, and is billed that
/// (`docs/design/decisions.md`, "D8").
///
/// **A piece is not one chunk, because a worker reads its piece and then
/// a chunk more at least**: `pgdt_mapping::interior`'s `scan_partition` reads `[start, end)` and
/// chunk-sized tail reads follow to finish the line ending at or past `end`,
/// so those bytes are the next partition's body read a second time
/// (`docs/design/decisions.md`, "D52"). Where the line ends within a chunk the
/// waste is `chunk / partition`, paid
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
    file: DumpFile,
    /// What the dump's readers hold, its pool among it.
    holdings: Holdings,
    /// Its owner's stored bytes' pool.
    pub(super) pool: Arc<BufferPool>,
}

impl LocalFileSource {
    /// The file at `path`, the root of a dump of its own: an owner made for
    /// it alone, the dump identified by it.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let file = DumpFile::open(path.as_ref())?;
        let holdings = Holdings::of(OpenedDump::of(Arc::new(file.clone())));
        Ok(Self::over(file, &holdings))
    }

    /// The file at `path`, read into what `holdings` owns: a source of the
    /// dump it owns what that dump's readers hold for.
    pub(super) fn open_in(path: impl AsRef<Path>, holdings: &Holdings) -> Result<Self> {
        Ok(Self::over(DumpFile::open(path.as_ref())?, holdings))
    }

    /// `file`, already open, read so.
    pub(super) fn over(file: DumpFile, holdings: &Holdings) -> Self {
        Self { file, holdings: holdings.clone(), pool: holdings.stored() }
    }

    pub fn path(&self) -> &Path {
        self.file.path()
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
        PlainRead { file: self.file.clone(), pool: Arc::clone(&self.pool) }
    }
}

/// A positioned read into the buffer pool, on the calling thread: the one
/// body of this source's reads (`docs/design/decisions.md`, "D280").
struct PlainRead {
    file: DumpFile,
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
            .file()
            .read_exact_at(&mut slot.as_mut()[..len], offset)
            .map_err(dump_failure(READ_DUMP, self.file.path()))?;
        #[cfg(feature = "introspect")]
        slot.wrote(len, pgdt_core::internal::Wrote::Read);
        Ok(Bytes::from_owner(slot).slice(..len))
    }

    /// Within the file's length as it stands, as the async read's default
    /// reads within [`ByteRangeSource::extent`]'s.
    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        read_within(self, self.file.metadata()?.len(), offset, len)
    }

    /// Nothing decoded is kept to hold.
    fn holding(self: Arc<Self>, _: &Arc<ParcelHold>) -> Arc<dyn BlockingRead> {
        self
    }
}

impl super::BuiltOver for LocalFileSource {
    fn owner(&self) -> &Holdings {
        &self.holdings
    }
}

impl super::Sealed for LocalFileSource {}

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
        Box::pin(async move { Ok(Extent::Exact(self.file.stat().await?.len())) })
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
    /// at the fewest where the budget holds them (its owner's, [`Holdings`]), and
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
    ///
    /// **Of an archive with a compressed entry, a compressed dump's**, a count
    /// or a first pass's ceiling, by what the widest of its compressed streams
    /// allows (`OpenedDump::entry_workers`; `docs/design/decisions.md`, "D336").
    fn default_workers(&self, work: RowWork) -> Recommendation {
        let dump = self.holdings.dump();
        if dump.entry_charge().decodes() {
            return dump.entry_workers(work);
        }
        Recommendation::Ceiling(cores::given())
    }

    /// **What a reader holds: the one chunk it reads.**
    /// So an allowance carves a plain budget as it carves a compressed one,
    /// and a parked reader is credited the chunk its seat gives back
    /// (`docs/design/decisions.md`, "D4", "D83", "D162"); a replay's batch is
    /// carved beside it by the replay (`ArrangementRequest::span`, "D84").
    ///
    /// **Of an archive, what a reader of any of its entries holds**
    /// (`OpenedDump::entry_memory`): of compressed ones a decode, which no
    /// floor shrinks ("D288"), and what its source keeps beside, a mapping
    /// pass's being one first pass and the workers beside it ("D344").
    fn default_worker_memory(&self, chunk: usize, work: RowWork) -> Option<WorkerMemory> {
        let entries = self.holdings.dump().entry_memory(chunk, work);
        Some(entries.unwrap_or_else(|| WorkerMemory::per_worker(chunk as u64)))
    }
}

#[cfg(test)]
mod tests;
