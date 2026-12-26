//! **A custom archive's compressed entry's stored bytes, read by position**:
//! its chunks put back together ([`walk`](super::walk)), and the places a read
//! enters them at, found by its first pass and kept by the dump beside the
//! entry's index (`docs/design/decisions.md`, "D334").

use std::collections::VecDeque;
use std::io::Result as IoResult;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use bytes::Bytes;
use pgdt_core::{ChunkPlace, EntryName, Error, Result};
use tokio::runtime::Handle;

use super::walk::{Entry, Place, Walk, past, place_before};
use crate::source::holdings::{OpenedDump, OwnedSource};
use crate::source::positioned::Positioned;
use crate::source::{BlockingRead, ByteRangeSource};

/// How far behind the last read's start a parcel may begin: past a zstd block,
/// which its decode holds whole before it says one begins there.
const BEHIND: u64 = 256 * 1024;

/// The least two chunks between a pair kept may span, so that a stream cut
/// into chunks a few bytes long keeps few: a parcel in a chunk passed over is
/// entered at one starting this little ahead of it.
const SPARSE: u64 = 4 * 1024;

/// How many places reads ended at are kept, one a decode going on through the
/// stream. One dropped costs its decode a walk from the nearest kept before it.
const ENDED: usize = 64;

/// **The stream an entry's chunks hold**, over whichever source reads the
/// archive: the place a read of it begins at is the nearest kept at or before
/// its first byte — a parcel's, or where a read ended, a decode going on from
/// its own last — and what lies between is walked over, chunk length to chunk
/// length.
///
/// **It is told where each parcel begins as its first pass meets it**, and
/// keeps the place of the chunk there, out of those the pass has just read:
/// nothing is read again to find one, and what is kept of the rest is a few
/// hundred places however long the entry. Once the pass has met the end the
/// places are the dump's ([`OpenedDump::file_places`]), filed ahead of the index
/// they are read with, so whichever source reads the entry by that finds them.
pub(super) struct ChunkedStream {
    file: Arc<dyn ByteRangeSource>,
    entry: Entry,
    dump: OpenedDump,
    /// The dump's, once a pass has found them or a source of its index asks.
    places: OnceLock<Arc<[ChunkPlace]>>,
    passing: Mutex<Passing>,
    /// Where reads ended, the latest last.
    ended: Mutex<VecDeque<Place>>,
}

/// What a first pass has found.
#[derive(Default)]
struct Passing {
    /// The chunks it met last, in order.
    recent: VecDeque<ChunkPlace>,
    /// Those its parcels begin in, but the first, whose place is the entry's.
    parcels: Vec<ChunkPlace>,
}

impl Passing {
    /// A read from `offset` begins: what no parcel begun from now on lies in is
    /// dropped.
    fn read_from(&mut self, offset: u64) {
        let from = offset.saturating_sub(BEHIND);
        while self.recent.get(1).is_some_and(|next| next.offset <= from) {
            self.recent.pop_front();
        }
    }

    /// A read met `chunk`, behind those met already where a decode behind the
    /// frontier made it.
    fn met(&mut self, chunk: ChunkPlace) {
        let held = self.recent.len();
        if self.recent.back().is_some_and(|last| chunk.offset <= last.offset) {
            return;
        }
        if held > 1 && chunk.offset - self.recent[held - 2].offset < SPARSE {
            self.recent.pop_back();
        }
        self.recent.push_back(chunk);
    }

    fn parcel_begins(&mut self, at: u64) {
        let held = self.recent.partition_point(|chunk| chunk.offset <= at);
        // None is held of one a run of skippable frames leads, however long,
        // whose reads walk from the place before it.
        let Some(chunk) = held.checked_sub(1).map(|held| self.recent[held]) else { return };
        if chunk.offset > self.parcels.last().map_or(0, |last| last.offset) {
            self.parcels.push(chunk);
        }
    }
}

impl ChunkedStream {
    /// The stream of the entry `name` of the archive `archive` reads, its data
    /// block starting `start` bytes into it. Reads nothing.
    pub(super) fn new(archive: &OwnedSource, start: u64, name: Arc<EntryName>) -> Self {
        Self {
            file: Arc::clone(archive.source()),
            entry: Entry::at(start, name),
            dump: archive.dump().clone(),
            places: OnceLock::new(),
            passing: Mutex::default(),
            ended: Mutex::default(),
        }
    }

    /// Hear that a first pass over it is about to begin, forgetting the chunks
    /// and parcels an earlier one met.
    pub(super) fn pass_begins(&self) {
        *self.passing() = Passing::default();
    }

    /// Where its parcels begin and it ends, once the dump holds them.
    pub(super) fn places(&self) -> Option<&Arc<[ChunkPlace]>> {
        if self.places.get().is_none()
            && let Some(places) = self.dump.entry_places(self.entry.name())
        {
            let _ = self.places.set(places);
        }
        self.places.get()
    }

    /// The byte of the file just past its data block, once those are held.
    pub(super) fn data_end(&self) -> Option<u64> {
        self.places()?.last().copied().map(past)
    }

    /// The place kept nearest before `offset`, whose chunk's first byte it is
    /// or follows.
    fn nearest(&self, offset: u64) -> Option<ChunkPlace> {
        match self.places.get() {
            Some(places) => place_before(places, offset),
            None => place_before(&self.passing().parcels, offset),
        }
    }

    /// A walk filling a read from `offset`, from where the read before it ended,
    /// which this one's end replaces, or from the nearest place before it.
    fn walk(&self, offset: u64) -> Walk {
        let mut ended = self.ended();
        let before = ended.iter().enumerate().filter(|(_, place)| place.offset() <= offset);
        let nearest = before.max_by_key(|(_, place)| place.offset()).map(|(i, place)| (i, *place));
        if let Some((i, place)) = nearest
            && place.offset() == offset
        {
            ended.remove(i);
        }
        drop(ended);
        let from = nearest.map(|(_, place)| place);
        self.entry.walk(offset, from).or_from(self.nearest(offset))
    }

    /// Keep where `walk` ended, and answer how many bytes it filled.
    fn leave(&self, walk: Walk) -> usize {
        let (filled, place) = self.entry.leave(walk);
        let mut ended = self.ended();
        if ended.len() == ENDED {
            ended.pop_front();
        }
        ended.push_back(place);
        filled
    }

    /// The archive's bytes at `at`, at most `len`: through its synchronous read
    /// where it gives one, and otherwise awaited where this stands, a thread
    /// the runtime has for work that blocks.
    fn framed(&self, read: Option<&dyn BlockingRead>, at: u64, len: usize) -> Result<Bytes> {
        match read {
            Some(read) => read.read_at_most(at, len),
            None => Handle::try_current()
                .map_err(|cause| Error::Io(std::io::Error::other(cause)))?
                .block_on(self.file.read_at_most(at, len)),
        }
    }

    fn read(&self, offset: u64, out: &mut [u8]) -> Result<usize> {
        if self.size()?.is_some_and(|end| offset >= end) {
            return Ok(0);
        }
        let passing = self.places.get().is_none();
        if passing {
            self.passing().read_from(offset);
        }
        let file = self.file.blocking_read();
        let mut walk = self.walk(offset);
        while let Some((at, want)) = walk.wants(out.len()) {
            let framed = self.framed(file.as_deref(), at, want)?;
            match passing {
                true => {
                    let mut passing = self.passing();
                    walk.take_telling(&self.entry, &framed, out, |chunk| passing.met(chunk))?;
                }
                false => walk.take(&self.entry, &framed, out)?,
            }
        }
        Ok(self.leave(walk))
    }

    fn passing(&self) -> MutexGuard<'_, Passing> {
        self.passing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ended(&self) -> MutexGuard<'_, VecDeque<Place>> {
        self.ended.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Positioned for ChunkedStream {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> IoResult<usize> {
        self.read(offset, buf).map_err(Error::into_io)
    }

    fn size(&self) -> IoResult<Option<u64>> {
        let placed = self.places.get().and_then(|places| places.last());
        Ok(placed.copied().or_else(|| self.entry.ending()).map(|end| end.offset))
    }

    fn parcel_begins(&self, at: u64) {
        self.passing().parcel_begins(at);
    }

    fn passed(&self) {
        let Some(end) = self.entry.ending() else { return };
        let mut places = std::mem::take(&mut *self.passing()).parcels;
        places.push(end);
        let places: Arc<[ChunkPlace]> = places.into();
        self.dump.file_places(self.entry.name(), Arc::clone(&places));
        let _ = self.places.set(places);
    }
}

#[cfg(test)]
mod tests;
