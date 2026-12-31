//! One entry of a `--format=custom` archive, read as a file of its own: its
//! chunks de-framed out of the archive's file ([`walk`]), into a plaintext
//! whose offsets count from zero (`docs/design/decisions.md`, "D304"), entered
//! at places kept among them ([`placed`]); and a
//! compressed entry, the stream its chunks ([`chunks`]) or its own file hold
//! read as a compressed dump is ([`compressed`]).

use std::future::Future;
use std::io::{Error as IoError, ErrorKind};
use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use bytes::Bytes;
use tokio_util::sync::CancellationToken;

use pgdt_core::{ChunkPlace, EntryName, Error, Result};

use crate::ledger::RunFloor;
use crate::parallelism::{RowWork, WorkerMemory};
use crate::partition::{PartitionBoundaries, Partitioning};

use self::placed::PlacedChunks;
use self::walk::{FRAMED_READ, Place};
use super::holdings::{EntryCharge, Holdings, OwnedSource};
use super::pool::BufferPool;
use super::{BlockingRead, ByteRangeSource, Extent, ParcelHold};

mod chunks;
mod compressed;
mod placed;
mod walk;

pub use self::compressed::CompressedEntry;
pub use self::walk::{entry_end, large_objects_end};

/// **The rows of one entry of an archive that are not compressed**, as its
/// plain dump writes them (`docs/design/postgres-invariants.md`, I108): the
/// source its block is read through, over the archive's own. It is told where
/// the entry is and which it is, and knows nothing of the table of contents.
///
/// **Its first read goes start to finish**: what byte of the file an offset is
/// at is found by walking the chunks before it, a chunk being as short as a value
/// and stating only its own length (I111). That read keeps the place of a chunk
/// every checkpoint's spacing, and once it has met the end, or where the
/// archive's map holds the places of an earlier one, the entry is cut at them
/// among readers and each enters at its own piece
/// (`docs/design/decisions.md`, "D335"). Until then it advises one partition,
/// one reader's, and its extent is [`Extent::Open`].
///
/// **Its rows are copied out of their chunks**, a scanner reading them
/// contiguous and a chunk being as short as a value behind its own length.
///
/// **What the archive's readers are is the archive's**: what one is recommended
/// and charged, and what a run tells it.
pub struct EntrySource {
    file: Arc<dyn ByteRangeSource>,
    chunks: Arc<PlacedChunks>,
    /// What the dump's readers hold, whose plaintext pool it reads into
    /// (`docs/design/decisions.md`, "D327").
    holdings: Holdings,
    /// What a read's plaintext is read into, its owner's plaintext pool, but
    /// an async one's over a file declining a synchronous read, which has a
    /// buffer of its own: taken at its first read. A plain file the archive is
    /// in serves the framed bytes out of the owner's stored bytes' pool,
    /// [`walk::FRAMED_READ`] at most at a time.
    pool: OnceLock<Arc<BufferPool>>,
    /// Where the last awaited read ended, which the next goes on from: they are
    /// one reader's, where each [`BlockingRead`] given out is its own.
    awaited: Ended,
}

/// Where one reader's last read ended.
type Ended = Arc<Mutex<Option<Place>>>;

/// What is kept at `ended`, a read elsewhere having failed or not.
fn kept(ended: &Mutex<Option<Place>>) -> MutexGuard<'_, Option<Place>> {
    ended.lock().unwrap_or_else(PoisonError::into_inner)
}

impl EntrySource {
    /// The entry `name` of the archive `file` reads, its data block starting
    /// `start` bytes into it and not compressed, read into what the archive's
    /// owner owns. A read enters its chunks at `places`, the archive's map's;
    /// where that holds none, they are found by the first. Reads nothing: that
    /// the block is there, and is that entry's, is checked by each walk from its
    /// start.
    pub fn new(
        file: &OwnedSource,
        start: u64,
        name: Arc<EntryName>,
        places: &Arc<[ChunkPlace]>,
    ) -> Self {
        let spacing = file.dump().windows().spacing().get();
        let chunks = Arc::new(PlacedChunks::new(start, name, places, spacing));
        let (file, holdings) = (Arc::clone(file.source()), file.holdings().clone());
        Self { file, chunks, holdings, pool: OnceLock::new(), awaited: Ended::default() }
    }

    /// **What a reader of an archive's uncompressed entries holds** beside the
    /// chunk of plaintext it reads into, the framed bytes it takes that out of:
    /// what the dump is told
    /// ([`OpenedDump::set_entry_charge`](crate::OpenedDump::set_entry_charge)).
    pub fn charge() -> EntryCharge {
        EntryCharge::default().framed(FRAMED_READ)
    }

    /// **The byte of the file just past its data block**, where the next
    /// entry's starts, once a read has met its end: what a reader of every row
    /// of it finds of an archive that states no entry's place
    /// (`docs/design/decisions.md`, "D307").
    pub fn data_end(&self) -> Option<u64> {
        self.chunks.data_end()
    }

    /// **Where a read enters its chunks**, once one has met its end: what its
    /// archive's map keeps for the next (`docs/design/decisions.md`, "D335").
    pub fn places(&self) -> Option<Arc<[ChunkPlace]>> {
        self.chunks.places().cloned()
    }

    /// Up to `len` bytes at `offset`, through a file that gives no
    /// synchronous read.
    async fn fill(&self, offset: u64, len: usize) -> Result<Bytes> {
        let mut out = vec![0; len];
        let ended = *kept(&self.awaited);
        let mut walk = self.chunks.walk(offset, ended);
        while let Some((at, want)) = walk.wants(len) {
            let framed = self.file.read_at_most(at, want).await?;
            self.chunks.take(&mut walk, &framed, &mut out)?;
        }
        let (filled, ended) = self.chunks.leave(walk);
        *kept(&self.awaited) = Some(ended);
        out.truncate(filled);
        Ok(out.into())
    }

    /// The read of a reader whose last ended at `ended`, where the file gives a
    /// synchronous one.
    fn deframed(&self, ended: Ended) -> Option<DeframedRead> {
        let file = self.file.blocking_read()?;
        let pool = Arc::clone(self.pool.get_or_init(|| self.holdings.plaintext()));
        Some(DeframedRead { file, chunks: Arc::clone(&self.chunks), pool, ended, holds: false })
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
///
/// **It is one reader's, and goes on from where its last read ended**, so a
/// reader inside a piece walks nothing twice however many read beside it.
struct DeframedRead {
    file: Arc<dyn BlockingRead>,
    chunks: Arc<PlacedChunks>,
    pool: Arc<BufferPool>,
    ended: Ended,
    /// Whether `file` holds the parcel it is in between its reads.
    holds: bool,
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
        if self.chunks.end().is_some_and(|end| offset >= end) {
            return Ok(Bytes::new());
        }
        let mut slot = self.pool.obtain(len);
        let ended = *kept(&self.ended);
        let mut walk = self.chunks.walk(offset, ended);
        if self.holds {
            walk = walk.of_a_held_parcel();
        }
        while let Some((at, want)) = walk.wants(len) {
            let framed = self.file.read_at_most(at, want)?;
            self.chunks.take(&mut walk, &framed, &mut slot.as_mut()[..len])?;
        }
        let (filled, ended) = self.chunks.leave(walk);
        *kept(&self.ended) = Some(ended);
        #[cfg(feature = "introspect")]
        slot.wrote(filled, pgdt_core::internal::Wrote::Copy);
        Ok(Bytes::from_owner(slot).slice(..filled))
    }

    /// Its file's, whose parcel each chunk is copied out of, no framed byte asked
    /// for past those the chunk needs or a data block's head ([`Walk::of_a_held_parcel`]).
    fn holding(self: Arc<Self>, hold: &Arc<ParcelHold>) -> Arc<dyn BlockingRead> {
        let file = Arc::clone(&self.file).holding(hold);
        let (chunks, pool) = (Arc::clone(&self.chunks), Arc::clone(&self.pool));
        Arc::new(Self { file, chunks, pool, ended: Arc::clone(&self.ended), holds: true })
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
            let Some(read) = self.deframed(Arc::clone(&self.awaited)) else {
                return self.fill(offset, len).await;
            };
            tokio::task::spawn_blocking(move || read.read_at_most(offset, len))
                .await
                .map_err(Error::join)?
        })
    }

    /// None: no archive is fetched, so its reader reads on its own thread.
    fn read_holding<'a>(
        &'a self,
        _offset: u64,
        _len: usize,
        _strict: bool,
        _hold: &'a ParcelHold,
    ) -> Option<Pin<Box<dyn Future<Output = Result<Bytes>> + Send + 'a>>> {
        None
    }

    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        Some(Arc::new(self.deframed(Ended::default())?))
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move {
            Ok(match self.chunks.end() {
                Some(end) => Extent::Exact(end),
                None => Extent::Open { at_least: 0 },
            })
        })
    }

    /// **At the places kept**, once they are known: each where the file may be
    /// cut anywhere, and otherwise the first past each start its advice names, a
    /// compressed file's pallets', which are then cut no finer than its decodes.
    /// A piece is read a chunk at a time, each a copy of its own, out of a parcel it
    /// holds until it is through it where the file is decoded by them
    /// ([`PartitionRead::Holding`](crate::PartitionRead::Holding)).
    ///
    /// **One, and one reader's, before that**, each more walking from the start,
    /// and over a file that gives no synchronous read, whose readers have one
    /// place between them. One where the file's own advice is.
    fn partitions(&self, range: Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        let within = self.chunks.within(&range).filter(|_| self.file.blocking_read().is_some());
        let Some((places, held)) = within else {
            let memory = self.file.default_worker_memory(chunk, RowWork::Replayed);
            return Partitioning::single(0).costing(memory.unwrap_or_default()).by_one_reader();
        };
        let advice = self.file.partitions(held, chunk, budget);
        let (cuts, framed) = match advice.boundaries() {
            PartitionBoundaries::Anywhere => (places.iter().collect(), FRAMED_READ as u64),
            // A framed read is a slice of a parcel its reader is charged, the
            // chunk beside it the plaintext's.
            PartitionBoundaries::At(starts) => {
                let past = |start: &u64| places.get(places.partition_point(|p| p.at < *start));
                (starts.iter().filter_map(past).collect::<Vec<_>>(), 0)
            }
        };
        let cuts = cuts.into_iter().map(|place| place.offset).collect();
        advice.copied_out(cuts, framed)
    }

    fn parcel_decode_bytes(&self, chunk: usize) -> Option<u64> {
        self.file.parcel_decode_bytes(chunk)
    }

    fn default_workers(&self, work: RowWork) -> super::Recommendation {
        self.file.default_workers(work)
    }

    fn default_worker_memory(&self, chunk: usize, work: RowWork) -> Option<WorkerMemory> {
        self.file.default_worker_memory(chunk, work)
    }

    fn hint_floor(&self, floor: Option<RunFloor>) {
        self.file.hint_floor(floor);
    }

    fn hint_cancellation(&self, cancel: CancellationToken) {
        self.file.hint_cancellation(cancel);
    }

    /// The file's, at the place a read from there enters its chunks at, and
    /// nothing before its places are known, one reader's until then.
    fn hint_folded(&self, through: Option<u64>) {
        let held = |through| Some(self.chunks.within(&(through..through))?.1.start);
        self.file.hint_folded(through.and_then(held));
    }

    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        self.file.complete_reads()
    }
}

#[cfg(test)]
mod tests;
