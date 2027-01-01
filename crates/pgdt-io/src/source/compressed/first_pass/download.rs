//! The one download a fetched first pass reads: the object's compressed bytes
//! fetched a piece at a time, each piece once, and held for the frontier and
//! the tasks ahead of it until the frontier has passed it.
//!
//! **Each piece is fetched once.** Tasks ahead may read one reach more than
//! once — gzip's speculation reads it, the engine's decode of the reach, a task
//! after it, reads it again (`pgdt_gzip_seek::ReachTask::wants`) — and the frontier reads
//! every byte no decode it took covers; over a transport each of those reads
//! would be a ranged GET of its own. Here each is a slice of
//! the piece the first of them fetched, a second reader of a piece in flight
//! waiting for that fetch rather than making its own.
//!
//! **What is fetched is bounded by a room, in pieces, from the frontier's
//! on**, a narrowed room keeping what it holds until the frontier passes it.
//! A piece the frontier has passed is dropped, every task reading it being of
//! no further use, and a task asking for one past the room is refused, so it
//! hands back nothing and the frontier meets those bytes itself; the frontier
//! is never refused. Speculations are handed out no further than the room
//! goes ([`Download::last_reach`]), so short of the hand-over a task is
//! refused only where the frontier has passed its piece, where its reach's
//! speculation runs past the piece after it, or after the room has narrowed:
//! by a `complete_reads` (`KD138`), by a read made under a lower parallelism than the
//! task was handed out under, as the pass comes to decode ahead of its readers, one of
//! them no task then, or as another pass begins over the same owner.

use std::collections::BTreeMap;
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use tokio::sync::OnceCell;

use pgdt_core::Result;

use crate::source::ByteRangeSource;

/// The fetched object's pieces, fetched once each through the transport.
pub(crate) struct Download {
    raw: Arc<dyn ByteRangeSource>,
    /// A piece's length: the reach length where a pass has reaches, so each is
    /// one piece, and the input chunk for a frame's pass, the file its one.
    piece: u64,
    stored_size: u64,
    held: Mutex<Held>,
}

/// The pieces held, and where they may lie.
struct Held {
    /// The first piece that may be held: the one the frontier stands in.
    base: u64,
    /// How many pieces from `base` on may be held.
    room: u64,
    /// Each piece fetched or being fetched, by its index.
    pieces: BTreeMap<u64, Arc<OnceCell<Bytes>>>,
}

impl Download {
    /// The download of `raw`, `stored_size` bytes long, in pieces of `piece`
    /// bytes, with room for the frontier's two.
    pub(crate) fn new(raw: Arc<dyn ByteRangeSource>, piece: NonZeroU64, stored_size: u64) -> Self {
        let held = Held { base: 0, room: 2, pieces: BTreeMap::new() };
        Download { raw, piece: piece.get(), stored_size, held: Mutex::new(held) }
    }

    /// The object's length.
    pub(crate) fn stored_size(&self) -> u64 {
        self.stored_size
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Hold up to `pieces` from the frontier's on, at least its own two —
    /// the piece it stands in and the one its next read may begin.
    pub(crate) fn set_room(&self, pieces: u64) {
        self.lock().room = pieces.max(2);
    }

    /// The last reach a speculation may be handed out on: one whose next
    /// reach's piece, where its search stops, is still inside the room.
    pub(crate) fn last_reach(&self) -> u64 {
        let held = self.lock();
        held.base.saturating_add(held.room).saturating_sub(2)
    }

    /// The frontier stands at compressed offset `offset`: drop every piece
    /// before the one it stands in.
    pub(crate) fn release_before(&self, offset: u64) {
        let mut held = self.lock();
        let base = held.base.max(offset / self.piece);
        held.base = base;
        held.pieces = held.pieces.split_off(&base);
    }

    /// Drop every piece and hold none again, so every task's read is refused:
    /// the pass has handed over.
    pub(crate) fn clear(&self) {
        let mut held = self.lock();
        held.pieces.clear();
        held.base = u64::MAX;
        held.room = 0;
    }

    /// A task's read: the bytes from `at` to its piece's end, empty at the
    /// object's end, or `None` where that piece lies outside the room.
    pub(crate) async fn read(&self, at: u64) -> Result<Option<Bytes>> {
        let index = at / self.piece;
        let cell = {
            let mut held = self.lock();
            if index < held.base || index - held.base >= held.room {
                return Ok(None);
            }
            Arc::clone(held.pieces.entry(index).or_default())
        };
        self.sliced(&cell, index, at).await.map(Some)
    }

    /// The frontier's read: [`Download::read`] from the piece it stands in,
    /// which is never refused — a read behind what is held being fetched
    /// without holding it.
    pub(crate) async fn read_frontier(&self, at: u64) -> Result<Bytes> {
        self.release_before(at);
        match self.read(at).await? {
            Some(bytes) => Ok(bytes),
            None => {
                let index = at / self.piece;
                self.sliced(&OnceCell::new(), index, at).await
            }
        }
    }

    /// The bytes from `at` to the end of piece `index`, fetching it into
    /// `cell` where nothing has.
    async fn sliced(&self, cell: &OnceCell<Bytes>, index: u64, at: u64) -> Result<Bytes> {
        let from = index * self.piece;
        if from >= self.stored_size {
            return Ok(Bytes::new());
        }
        let len = self.piece.min(self.stored_size - from);
        let piece = cell
            .get_or_try_init(|| self.raw.read_range(from, usize::try_from(len).unwrap_or(0)))
            .await?;
        Ok(piece.slice(usize::try_from(at - from).unwrap_or(piece.len()).min(piece.len())..))
    }

    /// How many pieces are held, fetched or being fetched.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.lock().pieces.len()
    }
}

#[cfg(test)]
mod tests;
