//! **An uncompressed entry's chunks and the places a read enters them at**, a
//! checkpoint's spacing apart: kept by the read that first goes through them, or
//! handed over by the archive's map (`docs/design/decisions.md`, "D335").

use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use pgdt_core::{ChunkPlace, EntryName, Result};

use super::walk::{Entry, Place, Walk, past, place_before};

/// **The chunks of one entry**, shared by the readers of it.
///
/// **A read begins at the nearest place at or before its first byte** — where
/// its own reader's last ended, which that reader keeps, one of the places, or
/// the last chunk any read has met — and what lies between is walked over, chunk
/// length to chunk length.
pub(super) struct PlacedChunks {
    entry: Entry,
    /// The map's, or this entry's own once a read has met its end: a chunk every
    /// spacing, and last the length of 0 ending them.
    places: OnceLock<Arc<[ChunkPlace]>>,
    met: Mutex<Met>,
    spacing: u64,
}

/// The chunks reads have met, from the entry's first on with none passed over
/// until its places are known.
#[derive(Default)]
struct Met {
    /// The first chunk at least a spacing past the one before it here, or past
    /// the entry's start.
    spaced: Vec<ChunkPlace>,
    /// The furthest: the one the entry's last bytes are in, once a read has met
    /// its end, so what reads on past its rows for them walks to nothing
    /// (`pgdt_dump`'s `read_out`).
    last: Option<ChunkPlace>,
}

impl Met {
    /// A read met `chunk`. Whether it is further than every one before.
    fn furthest(&mut self, chunk: ChunkPlace) -> bool {
        let further = self.last.is_none_or(|last| chunk.offset > last.offset);
        if further {
            self.last = Some(chunk);
        }
        further
    }

    /// It met `chunk` with the places still to be found, `spacing` apart.
    fn placing(&mut self, chunk: ChunkPlace, spacing: u64) {
        let from = self.spaced.last().map_or(0, |place| place.offset);
        if self.furthest(chunk) && chunk.offset - from >= spacing {
            self.spaced.push(chunk);
        }
    }
}

impl PlacedChunks {
    /// The entry `name`, its data block starting `start` bytes into the file,
    /// entered at `places`, empty where no read has found them: this one's reads
    /// then do, `spacing` apart.
    pub(super) fn new(
        start: u64,
        name: Arc<EntryName>,
        places: &Arc<[ChunkPlace]>,
        spacing: u64,
    ) -> Self {
        let known = Some(places).filter(|places| !places.is_empty()).cloned();
        Self {
            entry: Entry::at(start, name),
            places: known.map_or_else(OnceLock::new, OnceLock::from),
            met: Mutex::default(),
            spacing,
        }
    }

    /// Where a read enters them, and last where they end, once known.
    pub(super) fn places(&self) -> Option<&Arc<[ChunkPlace]>> {
        self.places.get()
    }

    fn ending(&self) -> Option<ChunkPlace> {
        self.places()?.last().copied()
    }

    /// How long what they hold is, once known.
    pub(super) fn end(&self) -> Option<u64> {
        self.ending().map(|end| end.offset)
    }

    /// The byte of the file just past the entry's data block, once known.
    pub(super) fn data_end(&self) -> Option<u64> {
        self.ending().map(past)
    }

    /// A walk filling a read from `offset`, its reader's last read having ended
    /// at `from`.
    pub(super) fn walk(&self, offset: u64, from: Option<Place>) -> Walk {
        let walk = self.entry.walk(offset, from);
        let placed = self.places().and_then(|places| place_before(places, offset));
        let met = self.met();
        walk.or_from(placed.or_else(|| place_before(&met.spaced, offset))).or_from(met.last)
    }

    /// `walk` takes `framed` ([`Walk::take`]), the chunks it meets kept.
    pub(super) fn take(&self, walk: &mut Walk, framed: &[u8], out: &mut [u8]) -> Result<()> {
        if self.places().is_none() {
            let mut met = self.met();
            return walk.take_telling(&self.entry, framed, out, |chunk| {
                met.placing(chunk, self.spacing);
            });
        }
        // Several readers', each taking its bytes beside the others.
        let mut last = None;
        walk.take_telling(&self.entry, framed, out, |chunk| last = Some(chunk))?;
        if let Some(chunk) = last {
            self.met().furthest(chunk);
        }
        Ok(())
    }

    /// `walk` is over: how many bytes it filled, and where its reader goes on.
    /// Where it met the entry's end, the places found are the entry's.
    pub(super) fn leave(&self, walk: Walk) -> (usize, Place) {
        let left = self.entry.leave(walk);
        if self.places().is_none()
            && let Some(end) = self.entry.ending()
        {
            let mut met = self.met();
            // Under the lock, so what one read takes no other finds gone.
            self.places.get_or_init(|| {
                let mut places = std::mem::take(&mut met.spaced);
                places.push(end);
                places.into()
            });
        }
        left
    }

    /// **The places strictly inside `range` of the entry's bytes, and the
    /// stretch of the file holding that range**, or `None` until they are known.
    pub(super) fn within(&self, range: &Range<u64>) -> Option<(&[ChunkPlace], Range<u64>)> {
        let places = self.places()?;
        let from = places.partition_point(|place| place.offset <= range.start);
        let to = places.partition_point(|place| place.offset < range.end).max(from);
        let start = from.checked_sub(1).map_or(self.entry.start(), |from| places[from].at);
        let end = places.get(to).or(places.last()).map_or(start, |place| place.at);
        Some((&places[from..to], start..end))
    }

    fn met(&self) -> MutexGuard<'_, Met> {
        self.met.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
