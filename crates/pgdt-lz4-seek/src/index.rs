//! The index: an lz4 file's checkpoints, and the pallets between them.
//!
//! **One layout for every shape an lz4 file takes**, as a gzip file's is
//! (`docs/design/decisions.md`, "D128"). A checkpoint is a place a decode can
//! begin: a plaintext offset, the compressed byte the decode resumes at, and
//! what it needs there — nothing between frames, and inside one the frame's
//! descriptor, where its plaintext began and, where its blocks are linked, the window of plaintext
//! before the block, up to 64 KiB. A legacy frame's blocks and an
//! independent-block frame's need no window. The span from one checkpoint to
//! the next is a **pallet**, the thing a caller decodes independently.
//!
//! **A pallet is a run of parcels, each with its own [`ParcelStart`]**: its
//! offsets and its CRC-32, a pallet's first parcel's at its checkpoint. A place
//! the spacing owed whose window its caller kept none of is a parcel start alone:
//! no decode begins there, but a pallet's decode passes it, comparing the CRC-32
//! of the parcel it ends, so each parcel is checked as it ends
//! (`docs/design/decisions.md`, "D320"). A pallet no window was left out of is
//! one parcel.
//!
//! **No window is held here.** A checkpoint states its window's length; the
//! window itself is the forward pass's output, kept wherever the caller keeps
//! it and handed back to a decode that needs it, so the index stays the size
//! of its offsets.
//!
//! **An index is a shareable handle**: [`Index`] is a reference-counted value,
//! so a clone is a count and never a copy, and a [`PalletTask`] carries what one
//! decode needs by value, holding no index at all.

use std::num::NonZeroU64;
use std::ops::Range;
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::frame::{Descriptor, WINDOW_SIZE};

/// Where a checkpoint's decode begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Start {
    /// Between frames, with no history: at a frame's magic, or at the
    /// skippable frames before it.
    Frame,
    /// At a data block's header inside a frame.
    Block {
        /// What the frame's header states.
        descriptor: Descriptor,
        /// The plaintext offset the frame began at, what its stated size is
        /// counted from.
        frame_plaintext: u64,
        /// The window's length: the frame's last plaintext, up to 64 KiB,
        /// where its blocks are linked, and zero where they are not.
        window: u32,
    },
}

/// A place a decode can begin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Checkpoint {
    /// Plaintext offset of the first byte a decode from here produces.
    pub plaintext: u64,
    /// Compressed offset the decode begins at.
    pub offset: u64,
    /// Whether the decode begins between frames or inside one.
    pub start: Start,
}

/// Where a parcel begins, and its check: at a checkpoint, a pallet's first, or
/// at a place the spacing owed whose window was not kept, inside a pallet, where
/// a decode of it checks the parcel before and goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParcelStart {
    /// Plaintext offset of the first byte of the parcel it begins.
    pub plaintext: u64,
    /// Compressed offset a decode begins at, or could have: a frame's, or
    /// where the skippable frames before it begin, or a data block's header.
    pub offset: u64,
    /// The CRC-32 of the parcel it begins, up to the next parcel start or the
    /// file's end: every parcel start an index holds has one, its pallet having
    /// closed, and only a forward pass holds one open.
    pub crc: Option<u32>,
}

impl Checkpoint {
    /// The window a decode from here needs, in bytes.
    pub fn window_len(&self) -> usize {
        match self.start {
            Start::Frame => 0,
            Start::Block { window, .. } => window as usize,
        }
    }

    pub(crate) fn frame(plaintext: u64, offset: u64) -> Checkpoint {
        Checkpoint { plaintext, offset, start: Start::Frame }
    }
}

/// Where a complete file ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct End {
    /// The whole plaintext's length.
    pub plaintext: u64,
    /// The compressed length the frames occupy: the file's.
    pub compressed: u64,
}

/// The plaintext's length as far as it is known: exact once a pass has read
/// to the end, open until then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    /// The whole plaintext's length.
    Exact(u64),
    /// At least this long; the rest is not yet decoded.
    Open {
        /// The plaintext decoded so far.
        at_least: u64,
    },
}

/// An lz4 file's checkpoints, complete or as far as a pass has got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    inner: Arc<Inner>,
}

#[derive(Debug, PartialEq, Eq)]
struct Inner {
    spacing: NonZeroU64,
    checkpoints: Vec<Checkpoint>,
    parcel_starts: Arc<[ParcelStart]>,
    frames: u64,
    largest: Option<Descriptor>,
    end: Option<End>,
}

impl Index {
    /// Rebuild an index from what [`Index::spacing`], [`Index::checkpoints`],
    /// [`Index::parcel_starts`], [`Index::frame_count`],
    /// [`Index::largest_descriptor`] and [`Index::end`] answered, as a caller
    /// that persisted it hands it back.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidIndex`] where the parts break an invariant every index
    /// this crate builds holds: no checkpoint between frames at the file's
    /// start, offsets not running forward, a descriptor no header states, a
    /// frame beginning after its checkpoint, a window other than its frame's
    /// last 64 KiB where its blocks are linked and empty where they are not, a
    /// fewer frames than its checkpoints show, or an end before the last
    /// checkpoint; a decodable pallet with no parcel start at its checkpoint, or
    /// a parcel start out of file order, at a checkpoint's offset elsewhere in
    /// plaintext, past the last decodable pallet or with no CRC-32; a
    /// largest descriptor where it counts no frame, none where it counts one,
    /// or one smaller than a block checkpoint's.
    pub fn from_parts(
        spacing: NonZeroU64,
        checkpoints: Vec<Checkpoint>,
        parcel_starts: Vec<ParcelStart>,
        frames: u64,
        largest: Option<Descriptor>,
        end: Option<End>,
    ) -> Result<Index> {
        let invalid = |reason| Error::InvalidIndex { reason };
        let first = checkpoints.first().ok_or(invalid("no checkpoint"))?;
        if (first.plaintext, first.offset, first.start) != (0, 0, Start::Frame) {
            return Err(invalid("the first checkpoint is not between frames at the file's start"));
        }
        for (i, c) in checkpoints.iter().enumerate() {
            if i > 0 {
                let before = &checkpoints[i - 1];
                if c.offset <= before.offset || c.plaintext < before.plaintext {
                    return Err(invalid("checkpoints are not in file order"));
                }
            }
            if let Start::Block { descriptor, frame_plaintext, window } = c.start {
                if !descriptor.is_valid() {
                    return Err(invalid("a descriptor no frame header states"));
                }
                if frame_plaintext > c.plaintext {
                    return Err(invalid("a frame beginning after its checkpoint"));
                }
                let history = if descriptor.linked {
                    (c.plaintext - frame_plaintext).min(WINDOW_SIZE as u64)
                } else {
                    0
                };
                if u64::from(window) != history {
                    return Err(invalid("a window that is not its frame's last 64 KiB"));
                }
            }
        }
        let last = checkpoints.last().expect("not empty");
        if let Some(end) = end
            && (end.plaintext < last.plaintext || end.compressed <= last.offset)
        {
            return Err(invalid("the end is before the last checkpoint"));
        }
        parcel_starts_hold(&checkpoints, &parcel_starts, end).map_err(invalid)?;
        if frames < frames_shown(&checkpoints, end.is_some()) {
            return Err(invalid("fewer frames than its checkpoints show"));
        }
        match largest {
            None if frames > 0 => {
                return Err(invalid("no largest descriptor of the frames counted"));
            }
            Some(_) if frames == 0 => return Err(invalid("a largest descriptor of no frame")),
            Some(largest) if !largest.is_valid() => {
                return Err(invalid("a descriptor no frame header states"));
            }
            Some(largest) => {
                let larger = checkpoints.iter().any(|c| match c.start {
                    Start::Block { descriptor, .. } => {
                        descriptor.decoder_bytes() > largest.decoder_bytes()
                    }
                    Start::Frame => false,
                });
                if larger {
                    return Err(invalid("a block's descriptor larger than the largest"));
                }
            }
            None => {}
        }
        let parcel_starts = parcel_starts.into();
        Ok(Index {
            inner: Arc::new(Inner { spacing, checkpoints, parcel_starts, frames, largest, end }),
        })
    }

    /// Built by this crate, so every invariant [`Index::from_parts`] checks
    /// holds; checked anyway under `debug_assertions`.
    pub(crate) fn built(
        spacing: NonZeroU64,
        checkpoints: Vec<Checkpoint>,
        parcel_starts: Vec<ParcelStart>,
        frames: u64,
        largest: Option<Descriptor>,
        end: Option<End>,
    ) -> Index {
        if cfg!(debug_assertions) {
            return Index::from_parts(spacing, checkpoints, parcel_starts, frames, largest, end)
                .expect("an index this crate built");
        }
        let parcel_starts = parcel_starts.into();
        Index {
            inner: Arc::new(Inner { spacing, checkpoints, parcel_starts, frames, largest, end }),
        }
    }

    /// The plaintext spacing checkpoints were placed at.
    pub fn spacing(&self) -> NonZeroU64 {
        self.inner.spacing
    }

    /// Every checkpoint, in file order.
    pub fn checkpoints(&self) -> &[Checkpoint] {
        &self.inner.checkpoints
    }

    /// Every parcel start, in file order: one for each parcel of the decodable
    /// pallets, a pallet's first at its checkpoint.
    pub fn parcel_starts(&self) -> &[ParcelStart] {
        &self.inner.parcel_starts
    }

    /// How many frames the file holds, as far as the index reaches: every
    /// one, a legacy frame included, once complete, and before, each whose
    /// magic lies before the last checkpoint — so a pass resumed there counts
    /// the rest as an uninterrupted pass does. Skippable frames are not
    /// counted.
    pub fn frame_count(&self) -> u64 {
        self.inner.frames
    }

    /// The largest descriptor of the frames [`Index::frame_count`] counts, by
    /// [`Descriptor::decoder_bytes`] — the first read where several tie — so
    /// what any pallet decode of a complete index's file holds at most; `None`
    /// where the index counts no frame. A complete index counts every frame,
    /// so it always states one.
    pub fn largest_descriptor(&self) -> Option<Descriptor> {
        self.inner.largest
    }

    /// Where the file ends, once a pass has reached it.
    pub fn end(&self) -> Option<End> {
        self.inner.end
    }

    /// Whether the index covers the whole file.
    pub fn is_complete(&self) -> bool {
        self.inner.end.is_some()
    }

    /// The plaintext's length: exact once complete, otherwise at least to the
    /// last checkpoint.
    pub fn size(&self) -> Size {
        match self.inner.end {
            Some(end) => Size::Exact(end.plaintext),
            None => {
                Size::Open { at_least: self.inner.checkpoints.last().map_or(0, |c| c.plaintext) }
            }
        }
    }

    /// How many pallets can be decoded: every checkpoint's, but the last's
    /// while the index is incomplete, whose end is not yet known.
    pub fn pallet_count(&self) -> usize {
        let n = self.inner.checkpoints.len();
        if self.is_complete() { n } else { n - 1 }
    }

    /// The pallet whose plaintext holds offset `plaintext`, `None` past the
    /// decodable pallets.
    pub fn pallet_at(&self, plaintext: u64) -> Option<usize> {
        let checkpoints = &self.inner.checkpoints;
        let pallet = checkpoints.partition_point(|c| c.plaintext <= plaintext).checked_sub(1)?;
        let task = self.pallet(pallet)?;
        (plaintext < task.plaintext_range().end).then_some(pallet)
    }

    /// Pallet `pallet`, as a task one decode can take; `None` past the decodable
    /// pallets.
    pub fn pallet(&self, pallet: usize) -> Option<PalletTask> {
        if pallet >= self.pallet_count() {
            return None;
        }
        let checkpoints = &self.inner.checkpoints;
        let (end_plaintext, end_offset, last) = match checkpoints.get(pallet + 1) {
            Some(next) => (next.plaintext, next.offset, false),
            None => {
                let end = self.inner.end.expect("the last pallet of a complete index");
                (end.plaintext, end.compressed, true)
            }
        };
        let start = checkpoints[pallet];
        let parcel_starts = &self.inner.parcel_starts;
        let first = parcel_starts.partition_point(|s| s.offset < start.offset);
        let parcel_starts_in =
            first..first + parcel_starts[first..].partition_point(|s| s.offset < end_offset);
        let parcel_starts = Arc::clone(parcel_starts);
        Some(PalletTask {
            pallet,
            start,
            parcel_starts,
            parcel_starts_in,
            end_plaintext,
            end_offset,
            last,
        })
    }
}

/// Why `parcel_starts` break an invariant every index this crate builds holds,
/// if they do: in file order, one at each decodable pallet's checkpoint and the
/// rest inside a decodable pallet, each carrying its parcel's CRC-32.
fn parcel_starts_hold(
    checkpoints: &[Checkpoint],
    parcel_starts: &[ParcelStart],
    end: Option<End>,
) -> std::result::Result<(), &'static str> {
    let decodable = checkpoints.len() - usize::from(end.is_none());
    let mut opening = 0;
    for (i, start) in parcel_starts.iter().enumerate() {
        if i > 0
            && (start.offset <= parcel_starts[i - 1].offset
                || start.plaintext < parcel_starts[i - 1].plaintext)
        {
            return Err("parcel starts are not in file order");
        }
        let pallet = checkpoints.partition_point(|c| c.offset <= start.offset);
        let before = &checkpoints[pallet - 1];
        if before.offset == start.offset {
            if before.plaintext != start.plaintext {
                return Err("a parcel start at a checkpoint's offset elsewhere in plaintext");
            }
            opening += 1;
        } else if start.plaintext < before.plaintext {
            return Err("a parcel start before its pallet's checkpoint");
        }
        let past = match (checkpoints.get(pallet), end) {
            _ if pallet > decodable => true,
            (Some(next), _) => start.plaintext > next.plaintext,
            (None, Some(end)) => start.offset >= end.compressed || start.plaintext > end.plaintext,
            (None, None) => true,
        };
        if past {
            return Err("a parcel start past its pallet's end");
        }
        if start.crc.is_none() {
            return Err("a parcel start carries no CRC-32");
        }
    }
    if opening != decodable {
        return Err("a decodable pallet with no parcel start at its checkpoint");
    }
    Ok(())
}

/// The fewest frames `checkpoints` show: one beginning at each checkpoint
/// between frames, but an incomplete index's last, whose magic may not have
/// been read, and the frame a block checkpoint sits inside where no such
/// checkpoint precedes it.
fn frames_shown(checkpoints: &[Checkpoint], complete: bool) -> u64 {
    let counted = if complete { checkpoints } else { &checkpoints[..checkpoints.len() - 1] };
    let between = counted.iter().filter(|c| c.start == Start::Frame).count() as u64;
    let inside = checkpoints.iter().any(|c| matches!(c.start, Start::Block { .. }));
    between.max(u64::from(inside))
}

/// One pallet, as one decode takes it: `Send`, holding no index, and cloned
/// for the count of the parcel starts it shares with its index.
///
/// **Its equality compares that whole shared list**, so a pallet of a partial
/// index and the same pallet of the complete one are unequal: key a pallet by
/// its index and number, never by this value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PalletTask {
    pub(crate) pallet: usize,
    pub(crate) start: Checkpoint,
    parcel_starts: Arc<[ParcelStart]>,
    parcel_starts_in: Range<usize>,
    pub(crate) end_plaintext: u64,
    pub(crate) end_offset: u64,
    /// The pallet ends where the file does.
    pub(crate) last: bool,
}

impl PalletTask {
    /// Which pallet of its index this is.
    pub fn pallet(&self) -> usize {
        self.pallet
    }

    /// The checkpoint the pallet begins at.
    pub fn checkpoint(&self) -> Checkpoint {
        self.start
    }

    /// The pallet's parcel starts, in file order: its first at its checkpoint,
    /// so one for each of its parcels.
    pub fn parcel_starts(&self) -> &[ParcelStart] {
        &self.parcel_starts[self.parcel_starts_in.clone()]
    }

    /// The plaintext the pallet decodes to.
    pub fn plaintext_range(&self) -> Range<u64> {
        self.start.plaintext..self.end_plaintext
    }

    /// The compressed bytes a decode of the whole pallet reads: from its
    /// checkpoint to the next, or to the file's end.
    pub fn compressed_range(&self) -> Range<u64> {
        self.start.offset..self.end_offset
    }

    /// The window a decode of it needs, in bytes.
    pub fn window_len(&self) -> usize {
        self.start.window_len()
    }
}

#[cfg(test)]
mod tests;
