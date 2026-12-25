//! One entry of a `--format=custom` archive, read as a file of its own: its
//! chunks de-framed out of the archive's file ([`walk`]), into a plaintext
//! whose offsets count from zero (`docs/design/decisions.md`, "D304"); and a
//! compressed entry, the stream its chunks ([`chunks`]) or its own file hold
//! read as a compressed dump is ([`compressed`]).

use std::future::Future;
use std::io::{Error as IoError, ErrorKind};
use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use bytes::Bytes;
use tokio_util::sync::CancellationToken;

use pgdt_core::{EntryName, Error, Result};

use crate::ledger::RunFloor;
use crate::parallelism::WorkerMemory;
use crate::partition::Partitioning;

use self::walk::Entry;
use super::holdings::{Holdings, OwnedSource};
use super::pool::BufferPool;
use super::{BlockingRead, ByteRangeSource, Extent};

mod chunks;
mod compressed;
mod walk;

pub use self::compressed::CompressedEntry;
pub use self::walk::{entry_end, large_objects_end};

/// **The rows of one entry of an archive that are not compressed**, as its
/// plain dump writes them (`docs/design/postgres-invariants.md`, I108): the
/// source its block is read through, over the archive's own. It is told where
/// the entry is and which it is, and knows nothing of the table of contents.
///
/// **It is read start to finish**: what byte of the file an offset is at is
/// found by walking the chunks before it, a chunk being as short as a value
/// and stating only its own length (I111). A read going on from where
/// one ended walks nothing, one past that walks from there, and one behind
/// every place kept walks from the entry's start. So it advises one
/// partition, and its extent is [`Extent::Open`] until a read meets the end.
pub struct EntrySource {
    file: Arc<dyn ByteRangeSource>,
    entry: Arc<Entry>,
    /// What the dump's readers hold, whose plaintext pool it reads into
    /// (`docs/design/decisions.md`, "D327").
    holdings: Holdings,
    /// What a read's plaintext is read into, its owner's plaintext pool, but
    /// an async one's over a file declining a synchronous read, which has a
    /// buffer of its own: taken at its first read. A plain file the archive is in serves the
    /// framed bytes out of the owner's stored bytes' pool,
    /// [`walk::FRAMED_READ`] at most at a time.
    pool: OnceLock<Arc<BufferPool>>,
}

impl EntrySource {
    /// The entry `name` of the archive `file` reads, its data block starting
    /// `start` bytes into it and not compressed, read into what the archive's
    /// owner owns. Reads nothing: that the block is there, and is that entry's,
    /// is checked by each walk from its start.
    pub fn new(file: &OwnedSource, start: u64, name: Arc<EntryName>) -> Self {
        let entry = Arc::new(Entry::at(start, name));
        let (file, holdings) = (Arc::clone(file.source()), file.holdings().clone());
        Self { file, entry, holdings, pool: OnceLock::new() }
    }

    /// **The byte of the file just past its data block**, where the next
    /// entry's starts, once a read has met its end: what a reader of every row
    /// of it finds of an archive that states no entry's place
    /// (`docs/design/decisions.md`, "D307").
    pub fn data_end(&self) -> Option<u64> {
        self.entry.data_end()
    }

    /// Up to `len` bytes at `offset`, through a file that gives no
    /// synchronous read.
    async fn fill(&self, offset: u64, len: usize) -> Result<Bytes> {
        let mut out = vec![0; len];
        let mut walk = self.entry.walk(offset);
        while let Some((at, want)) = walk.wants(len) {
            let framed = self.file.read_at_most(at, want).await?;
            walk.take(&self.entry, &framed, &mut out)?;
        }
        out.truncate(self.entry.leave(walk));
        Ok(out.into())
    }
}

/// `read`, `len` bytes at `offset` wanted of it, or that the entry ends short
/// of them.
fn exactly(read: Bytes, offset: u64, len: usize) -> Result<Bytes> {
    match read.len() == len {
        true => Ok(read),
        false => Err(Error::Io(IoError::new(
            ErrorKind::UnexpectedEof,
            format!(
                "an archive's entry ends {} bytes into the {len} read at offset {offset}",
                read.len()
            ),
        ))),
    }
}

/// [`EntrySource`]'s read on the thread that calls it, through its file's.
struct DeframedRead {
    file: Arc<dyn BlockingRead>,
    entry: Arc<Entry>,
    pool: Arc<BufferPool>,
}

impl BlockingRead for DeframedRead {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        exactly(self.read_at_most(offset, len)?, offset, len)
    }

    /// **The slot it fills is its owner's plaintext pool's, and each read of
    /// a plain file it reads through the stored bytes' pool's**, given back
    /// before the next is asked for: under a wait granted to a file cut beside
    /// it a reader holds one of either, and waits on none holding its own
    /// (`docs/design/decisions.md`, "D5", "D327").
    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        if self.entry.end().is_some_and(|end| offset >= end) {
            return Ok(Bytes::new());
        }
        let mut slot = self.pool.obtain(len);
        let mut walk = self.entry.walk(offset);
        while let Some((at, want)) = walk.wants(len) {
            let framed = self.file.read_at_most(at, want)?;
            walk.take(&self.entry, &framed, &mut slot.as_mut()[..len])?;
        }
        let filled = self.entry.leave(walk);
        #[cfg(feature = "introspect")]
        slot.wrote(filled, pgdt_core::internal::Wrote::Copy);
        Ok(Bytes::from_owner(slot).slice(..filled))
    }
}

impl super::BuiltOver for EntrySource {
    fn owner(&self) -> &Holdings {
        &self.holdings
    }
}

impl super::Sealed for EntrySource {}

/// **Every method is answered here, none left to the trait's default**, which
/// a test holds it to: what a run tells the file — a caller's ask that reading
/// stop, its floor — is passed on to it, and how the entry's plaintext is read,
/// its own.
impl ByteRangeSource for EntrySource {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move { exactly(self.read_at_most(offset, len).await?, offset, len) })
    }

    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            let Some(read) = self.blocking_read() else { return self.fill(offset, len).await };
            tokio::task::spawn_blocking(move || read.read_at_most(offset, len))
                .await
                .map_err(Error::join)?
        })
    }

    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        let file = self.file.blocking_read()?;
        let pool = Arc::clone(self.pool.get_or_init(|| self.holdings.plaintext()));
        let entry = Arc::clone(&self.entry);
        Some(Arc::new(DeframedRead { file, entry, pool }))
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move {
            Ok(match self.entry.end() {
                Some(end) => Extent::Exact(end),
                None => Extent::Open { at_least: 0 },
            })
        })
    }

    /// One, a reader starting further on walking everything before it.
    fn partitions(&self, _range: Range<u64>, chunk: usize, _budget: u64) -> Partitioning {
        Partitioning::single(chunk as u64)
    }

    fn parcel_decode_bytes(&self, _chunk: usize) -> Option<u64> {
        None
    }

    fn default_workers(&self) -> super::Recommendation {
        super::Recommendation::Workers(1)
    }

    /// A chunk, as a plain file's reader holds.
    fn default_worker_memory(&self, chunk: usize) -> Option<WorkerMemory> {
        Some(WorkerMemory::per_worker(chunk as u64))
    }

    fn hint_floor(&self, floor: Option<RunFloor>) {
        self.file.hint_floor(floor);
    }

    fn hint_cancellation(&self, cancel: CancellationToken) {
        self.file.hint_cancellation(cancel);
    }

    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        self.file.complete_reads()
    }
}

#[cfg(test)]
mod tests;
