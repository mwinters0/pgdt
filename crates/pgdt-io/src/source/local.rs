//! The local file source: positioned reads into the buffer pool.

use std::future::Future;
use std::ops::Range;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::SystemTime;

use bytes::Bytes;

use pgdt_core::{Error, Result};

use crate::parallelism::Parallelism;
use crate::partition::Partitioning;

use super::pool::{BufferPool, POOL_MAX_BYTES, PooledBuffer, Seats, budget_bytes};
use super::{ByteRangeSource, Extent, WaitPolicy};

/// How many read chunks one piece of a plain file's window covers
/// ([`LocalFileSource::partitions`]) — **the cut width, never the charge**:
/// a reader holds one chunk while it scans, and is billed that
/// (`docs/design/decisions.md`, "D8").
///
/// **A piece is not one chunk, because a worker reads its piece and then
/// one chunk more**: `pgdt_mapping::interior::scan_region` reads `[start, end)` and
/// a chunk-sized tail read follows to finish the line ending at or past `end`,
/// so those bytes are the next partition's body read a second time
/// (`docs/design/decisions.md`, "D52"). The waste is `chunk / partition`, paid
/// per partition, so this multiple caps it at the multiple's reciprocal.
///
/// **The product is capped at [`POOL_MAX_BYTES`].** Nothing allocates a
/// piece-length buffer, so what the cap bounds is the **cut** alone. The
/// multiple therefore shrinks as the announced chunk grows, reaching **one**
/// at [`POOL_MAX_BYTES`] and above.
///
/// **The shipped default sits exactly on the cap** — this multiple of
/// [`crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES`] is [`POOL_MAX_BYTES`] — and the two constants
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

/// A local file, read via blocking positioned reads on a `spawn_blocking`
/// task (`tokio` has no native async positioned-read). See
/// `docs/design/decisions.md`, "D10".
pub struct LocalFileSource {
    path: PathBuf,
    file: Arc<std::fs::File>,
    pool: Arc<BufferPool>,
    /// The readers the pool's depth seats
    /// ([`LocalFileSource::hint_parallelism`]).
    seats: Seats,
}

impl LocalFileSource {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let file = std::fs::File::open(&path).map_err(dump_failure(OPEN_DUMP, &path))?;
        Ok(Self {
            path,
            file: Arc::new(file),
            pool: Arc::new(BufferPool::default()),
            seats: Seats::default(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl ByteRangeSource for LocalFileSource {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            let file = Arc::clone(&self.file);
            let pool = Arc::clone(&self.pool);
            let failed = dump_failure(READ_DUMP, &self.path);
            // A read that fails drops its buffer, whose `Drop` releases it to
            // the pool as any holder's does.
            //
            // **The slot is taken inside the blocking task, not before it.**
            // `obtain` blocks for a loop that granted the wait, and blocking the
            // runtime thread that is meant to be driving the sibling reads which
            // would free a slot is the one way to turn that wait into a
            // deadlock.
            let slot = tokio::task::spawn_blocking(move || -> std::io::Result<PooledBuffer> {
                let mut slot = pool.obtain(len);
                file.read_exact_at(&mut slot.as_mut()[..len], offset)?;
                Ok(slot)
            })
            .await
            .map_err(Error::join)?
            .map_err(failed)?;
            Ok(Bytes::from_owner(slot).slice(..len))
        })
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
        self.pool.hint(len);
    }

    /// **Anywhere, pieces `PLAIN_PARTITION_CHUNKS` read chunks wide, one
    /// chunk a reader.** A positioned read costs the same at every offset, so
    /// nothing about this source prefers one split point to another.
    ///
    /// The unit both are stated in is the pool's own slot size — the length a
    /// read loop announced, or the ceiling where none has
    /// (`BufferPool::slot_bytes`) — so a chunk already at or past
    /// `POOL_MAX_BYTES` is a piece on its own.
    ///
    /// **The charge is what a reader holds, and the cut is sized apart from
    /// it** (`docs/design/decisions.md`, "D8").
    /// `pgdt_mapping::interior::scan_region` reads a [`PartitionRead::Chunked`](crate::PartitionRead::Chunked)
    /// piece one announced chunk at a time, waiting for a slot where it
    /// granted the wait, so this source holds a chunk a reader, `POOL_DEPTH`
    /// at the fewest ([`LocalFileSource::hint_parallelism`]), and
    /// [`Partitioning::partition_bytes`] bills that chunk
    /// (`docs/design/decisions.md`, "D4").
    // Deficiency register: `deficiency: KD25` — this source recommends no
    // per-reader memory (`ByteRangeSource::default_worker_memory`), so a
    // plain budget is `DEFAULT_MEMORY_BUDGET` whatever allowance is stated or
    // discovered, a stated `--memory` carving none of it, and a park is
    // credited nothing (`Terms`). **(b) owned by P8**: 8.19.1 recommends what
    // a reader costs, which parks plain readers by that cost; this source
    // gives its seat back as one parks (`hint_parked`), so the ledger lends
    // only bytes no longer resident (`docs/design/decisions.md`, "D162",
    // "D163"). A replay's carve would see that cost and not the span its
    // sub-streams pin beside it (`plan_partitions`).
    fn partitions(&self, _range: Range<u64>) -> Partitioning {
        let chunk = self.pool.slot_bytes();
        let piece = chunk.saturating_mul(PLAIN_PARTITION_CHUNKS).min(POOL_MAX_BYTES).max(chunk);
        Partitioning::anywhere(piece as u64, chunk as u64)
    }

    /// **The pool seats the readers announced, `POOL_DEPTH` its floor, where
    /// the budget affords them** (`Seats::depth`). This source has one read
    /// unit, and a mapping pass's reader holds one chunk while it scans it,
    /// so a `parse` at `--jobs n` runs `n` fused workers against `n` chunk
    /// slots, and a worker blocks for a slot only where the budget affords
    /// fewer. Below `POOL_DEPTH` readers the depth is the *replay* path's,
    /// which retains chunks past the read that produced them.
    fn hint_parallelism(&self, parallelism: Parallelism) {
        self.seats.announce(parallelism);
        self.pool.set_limits(budget_bytes(parallelism), self.seats.depth());
    }

    /// **A parked reader's seat comes off the depth**, and the free chunks
    /// over it are dropped at once; resuming puts it back
    /// (`docs/design/decisions.md`, "D162"). The budget stands.
    fn hint_parked(&self, parked: bool) {
        self.seats.park(parked);
        self.pool.set_depth(self.seats.depth());
    }

    /// **One read unit, so one policy to state.** A loop that permits a wait
    /// gets one: its reads block for a free chunk buffer rather than
    /// allocating past the stated budget. A loop that does not permit one
    /// allocates, because the buffers it is holding may be the only ones that
    /// could free a slot.
    fn hint_wait_policy(&self, policy: WaitPolicy) {
        self.pool.set_policy(policy);
    }
}

#[cfg(test)]
mod tests;
