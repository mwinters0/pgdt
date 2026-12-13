//! One entry of a `--format=custom` archive, read as a file of its own: its
//! chunks de-framed out of the archive's file into a plaintext whose offsets
//! count from zero (`docs/design/decisions.md`, "D304").

use std::collections::VecDeque;
use std::future::Future;
use std::io::{Error as IoError, ErrorKind};
use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use bytes::Bytes;
use tokio_util::sync::CancellationToken;

use pgdt_core::{ArchiveRefusal, Error, Result};

use crate::ledger::RunFloor;
use crate::parallelism::{Parallelism, WorkerMemory};
use crate::partition::Partitioning;

use super::pool::{BufferPool, Seats, budget_bytes};
use super::{
    BlockingRead, ByteRangeSource, Extent, RemoteIdentity, SCAN_CHUNK_DEFAULT_SIZE_BYTES,
    WaitPolicy,
};

/// **The rows of one uncompressed entry of an archive**, as its plain dump
/// writes them (`docs/design/postgres-invariants.md`, I108): the source its
/// block is read through, over the archive's own. It is told where the entry
/// is and which it is, and knows nothing of the table of contents.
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
    /// What its plaintext is read into. The archive's own pool serves the
    /// framed bytes, [`FRAMED_READ`] at most at a time.
    pool: Arc<BufferPool>,
    seats: Seats,
}

impl EntrySource {
    /// The uncompressed entry `dump_id` of the archive `file` reads, its data
    /// block starting `start` bytes into it. Reads nothing: that the block is
    /// there, and is that entry's, is checked by each walk from its start.
    pub fn new(file: Arc<dyn ByteRangeSource>, start: u64, dump_id: u32) -> Self {
        let entry = Entry { start, dump_id, end: OnceLock::new(), places: Mutex::default() };
        let (pool, seats) = (Arc::new(BufferPool::default()), Seats::default());
        Self { file, entry: Arc::new(entry), pool, seats }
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

/// The most framed bytes one read of the archive asks for: what a reader
/// holds of them beside the chunk of plaintext it fills, whatever that
/// chunk's length.
const FRAMED_READ: usize = 64 * 1024;

/// The fewest, so that the last bytes of a chunk cut into values a few bytes
/// long are not a read each.
const FRAMED_READ_LEAST: usize = 4 * 1024;

/// The places kept in an entry, one a reader going on through it: more than
/// the sub-streams a plan cuts one block into, its pruned runs apart, on any
/// machine this reads on. A place dropped costs its reader one walk from the
/// entry's start.
const PLACES: usize = 64;

/// `BLK_DATA` (I109).
const ROWS: u8 = 1;
/// `WriteInt`'s: a sign and four bytes of magnitude (I106).
const INTEGER: usize = 5;
/// A data block's type byte and its entry's dump ID.
const HEAD: usize = 1 + INTEGER;

/// Which entry, and what reads of it have found.
struct Entry {
    start: u64,
    dump_id: u32,
    /// Its plaintext's length, once a read has met its end.
    end: OnceLock<u64>,
    /// Where reads ended, the latest last.
    places: Mutex<VecDeque<Place>>,
}

/// An offset of an entry's plaintext, and the byte of the file a walk reads
/// on from there.
#[derive(Debug, Clone, Copy)]
struct Place {
    offset: u64,
    at: u64,
    next: Next,
}

/// What a walk meets at a [`Place`].
#[derive(Debug, Clone, Copy)]
enum Next {
    /// The data block's head.
    Head,
    /// A chunk's length.
    Length,
    /// This many bytes of a chunk, never none.
    Chunk(u64),
    /// The entry's end.
    End,
}

impl Entry {
    /// A walk filling a read from `offset`: from the place kept nearest
    /// before it, which that walk's end replaces where the read goes on from
    /// there, or from the entry's start.
    fn walk(&self, offset: u64) -> Walk {
        let mut places = self.places.lock().unwrap_or_else(|e| e.into_inner());
        let before = places.iter().enumerate().filter(|(_, place)| place.offset <= offset);
        let nearest = before.max_by_key(|(_, place)| place.offset).map(|(i, place)| (i, *place));
        let place = match nearest {
            Some((i, place)) => {
                if place.offset == offset {
                    places.remove(i);
                }
                place
            }
            None => Place { offset: 0, at: self.start, next: Next::Head },
        };
        Walk { place, from: offset, filled: 0 }
    }

    /// Keep where `walk` ended, and answer how many bytes it filled.
    fn leave(&self, walk: Walk) -> usize {
        let mut places = self.places.lock().unwrap_or_else(|e| e.into_inner());
        if places.len() == PLACES {
            places.pop_front();
        }
        places.push_back(walk.place);
        walk.filled
    }

    fn damaged(&self, offset: u64, found: String) -> Error {
        let dump_id = self.dump_id;
        Error::ArchiveRefused(ArchiveRefusal::EntryDamaged { dump_id, offset, found })
    }
}

/// `WriteInt`'s integer at the front of `framed`: its sign and magnitude.
fn integer(framed: &[u8]) -> (u8, u32) {
    (framed[0], u32::from_le_bytes([framed[1], framed[2], framed[3], framed[4]]))
}

/// **One read of an entry's plaintext**, handed the file's bytes as it asks
/// for them: the whole of the de-framing, whichever way the file is read.
struct Walk {
    place: Place,
    /// The first byte wanted; those before it are walked over.
    from: u64,
    filled: usize,
}

impl Walk {
    /// The next of the file's bytes it needs to fill `len`, and at most how
    /// many, or `None` once it has filled them or met the entry's end.
    fn wants(&mut self, len: usize) -> Option<(u64, usize)> {
        // What is walked over inside a chunk is passed unread.
        if let Next::Chunk(left) = self.place.next {
            self.pass(left.min(self.from.saturating_sub(self.place.offset)));
        }
        let left = self.from.saturating_sub(self.place.offset) + (len - self.filled) as u64;
        if left == 0 || matches!(self.place.next, Next::End) {
            return None;
        }
        let want = usize::try_from(left).unwrap_or(FRAMED_READ);
        Some((self.place.at, want.clamp(FRAMED_READ_LEAST, FRAMED_READ)))
    }

    /// Take `framed`, the file's bytes from where it asked and fewer than it
    /// asked for only where the file ends, filling `out` as far as they go.
    fn take(&mut self, entry: &Entry, framed: &[u8], out: &mut [u8]) -> Result<()> {
        let began = self.place.at;
        loop {
            let framed =
                usize::try_from(self.place.at - began).ok().and_then(|at| framed.get(at..));
            let framed = framed.unwrap_or_default();
            match self.place.next {
                Next::Head if framed.len() >= HEAD => {
                    let (kind, (sign, id)) = (framed[0], integer(&framed[1..]));
                    if (kind, sign, id) != (ROWS, 0, entry.dump_id) {
                        let sign = if sign == 0 { "" } else { "-" };
                        let found = format!("a data block of type {kind}, entry {sign}{id}'s");
                        return Err(entry.damaged(self.place.at, found));
                    }
                    self.place.at += HEAD as u64;
                    self.place.next = Next::Length;
                }
                Next::Length if framed.len() >= INTEGER => {
                    self.place.next = match integer(framed) {
                        (0, 0) => {
                            // The one value every walk to it finds.
                            entry.end.get_or_init(|| self.place.offset);
                            Next::End
                        }
                        (0, length) => Next::Chunk(length.into()),
                        (sign, _) => {
                            let found = format!("a chunk's length whose sign is the byte {sign}");
                            return Err(entry.damaged(self.place.at, found));
                        }
                    };
                    self.place.at += INTEGER as u64;
                }
                Next::Chunk(left) if !framed.is_empty() => {
                    let over = self.from.saturating_sub(self.place.offset);
                    if over > 0 {
                        self.pass(left.min(over));
                        continue;
                    }
                    let room = &mut out[self.filled..];
                    let held = framed.len().min(room.len());
                    let held = usize::try_from(left).map_or(held, |left| left.min(held));
                    if held == 0 {
                        return Ok(());
                    }
                    room[..held].copy_from_slice(&framed[..held]);
                    self.filled += held;
                    self.pass(held as u64);
                }
                Next::End => return Ok(()),
                Next::Head | Next::Length | Next::Chunk(_) if self.place.at == began => {
                    let found = "the file's end".to_string();
                    return Err(entry.damaged(began + framed.len() as u64, found));
                }
                Next::Head | Next::Length | Next::Chunk(_) => return Ok(()),
            }
        }
    }

    /// Go on `bytes` of the chunk it is in.
    fn pass(&mut self, bytes: u64) {
        let Next::Chunk(left) = self.place.next else { return };
        self.place.offset += bytes;
        self.place.at += bytes;
        self.place.next = match left - bytes {
            0 => Next::Length,
            left => Next::Chunk(left),
        };
    }
}

/// [`EntrySource`]'s read on the thread that calls it, through its file's.
struct EntryRead {
    file: Arc<dyn BlockingRead>,
    entry: Arc<Entry>,
    pool: Arc<BufferPool>,
}

impl BlockingRead for EntryRead {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        exactly(self.read_at_most(offset, len)?, offset, len)
    }

    /// The slot it fills is its own pool's, and each the archive's pool lends
    /// is given back before the next is asked for, so a loop that granted a
    /// wait holds one of either.
    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        if self.entry.end.get().is_some_and(|end| offset >= *end) {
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

/// **Every method is answered here, none left to the trait's default**, which
/// a test holds it to: what the file is — its identity, its stored bytes, a
/// caller's ask that reading stop — is the file's to answer, and how the
/// entry's plaintext is read, its own.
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
        let (entry, pool) = (Arc::clone(&self.entry), Arc::clone(&self.pool));
        Some(Arc::new(EntryRead { file: self.file.blocking_read()?, entry, pool }))
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move {
            Ok(match self.entry.end.get() {
                Some(end) => Extent::Exact(*end),
                None => Extent::Open { at_least: 0 },
            })
        })
    }

    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        self.file.modified()
    }

    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        self.file.stored_size()
    }

    fn hint_read_size(&self, len: usize) {
        self.pool.hint(len);
    }

    /// None: an entry of another method is not read through this.
    fn compression_index(&self) -> Option<super::CompressionIndex> {
        None
    }

    /// One, a reader starting further on walking everything before it.
    fn partitions(&self, _range: Range<u64>) -> Partitioning {
        Partitioning::single(self.pool.slot_bytes() as u64)
    }

    fn block_decode_bytes(&self) -> Option<u64> {
        None
    }

    fn default_workers(&self) -> super::Recommendation {
        super::Recommendation::Workers(1)
    }

    /// A chunk, as a plain file's reader holds.
    fn default_worker_memory(&self) -> Option<WorkerMemory> {
        let chunk = self.pool.announced_bytes().unwrap_or(SCAN_CHUNK_DEFAULT_SIZE_BYTES);
        Some(WorkerMemory::per_worker(chunk as u64))
    }

    fn hint_parallelism(&self, parallelism: Parallelism) {
        self.seats.announce(parallelism);
        self.pool.set_limits(budget_bytes(parallelism), self.seats.depth());
    }

    fn hint_floor(&self, floor: Option<RunFloor>) {
        self.file.hint_floor(floor);
    }

    fn hint_wait_policy(&self, policy: WaitPolicy) {
        self.pool.set_policy(policy);
    }

    fn hint_parked(&self, parked: bool) {
        self.seats.park(parked);
        self.pool.set_depth(self.seats.depth());
    }

    fn hint_cancellation(&self, cancel: CancellationToken) {
        self.file.hint_cancellation(cancel);
    }

    fn remote_identity(&self) -> Option<RemoteIdentity> {
        self.file.remote_identity()
    }

    fn hint_in_flight_identity(&self, binds: bool) {
        self.file.hint_in_flight_identity(binds);
    }

    fn in_flight_unchecked(&self) -> Option<String> {
        self.file.in_flight_unchecked()
    }

    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        self.file.complete_reads()
    }
}

#[cfg(test)]
mod tests;
