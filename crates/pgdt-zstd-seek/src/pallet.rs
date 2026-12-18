//! One pallet decoded from its checkpoint: whole, or forward in pieces.
//!
//! A pallet is decoded with no other pallet's help: from between frames with no
//! history, or from a block boundary inside a frame with the state its
//! checkpoint's window carries. Each of its parcels is checked by the CRC-32
//! its index recorded as the decode reaches the parcel's end, at a parcel start
//! or the pallet's, the last before the decode reports itself finished — or, read
//! from a seek table, each frame by its entry — besides every check its writer
//! left that libzstd reads whole; and the pallet must meet each parcel start and
//! end exactly where its index says, in plaintext and in the compressed file
//! alike, and hold no frame wider than its index's largest window, or the
//! decode is refused as disagreeing with the index.
//!
//! **A decode stops at each parcel's end and goes on**: a read produces nothing
//! past the end of the parcel it is in and returns once that parcel is checked,
//! the decode resting where the next parcel's compressed bytes begin, and the
//! next read goes on into that parcel with the same decode
//! (`docs/design/decisions.md`, "D321").

use crate::engine::{Engine, Event};
use crate::error::{Error, Result};
use crate::forward;
use crate::index::PalletTask;
use crate::resume::Progress;

impl PalletTask {
    /// Decode the whole pallet into `out`, exactly its plaintext long, from
    /// `compressed`, its [`PalletTask::compressed_range`]'s bytes, with `window`
    /// its checkpoint's.
    ///
    /// # Errors
    ///
    /// [`Error::BufferSize`] for an `out` of another length; then what
    /// [`PalletTask::begin`] and [`PalletRead::read`] refuse.
    pub fn decode(&self, window: &[u8], compressed: &[u8], out: &mut [u8]) -> Result<()> {
        let len = self.plaintext_range().end - self.plaintext_range().start;
        if out.len() as u64 != len {
            return Err(Error::BufferSize { expected: len as usize, given: out.len() });
        }
        let mut read = self.begin(window)?;
        let (mut taken, mut written) = (0, 0);
        while !read.is_finished() {
            let step = read.read(&compressed[taken..], &mut out[written..])?;
            taken += step.consumed;
            written += step.produced;
        }
        Ok(())
    }

    /// A forward-only decode of the pallet, which the caller feeds.
    ///
    /// # Errors
    ///
    /// [`Error::WindowLength`] where `window` is not the length the
    /// checkpoint states; [`Error::InvalidIndex`] where its entropy does not
    /// decode as a checkpoint's; what a resume refuses.
    pub fn begin(&self, window: &[u8]) -> Result<PalletRead> {
        let mut engine = forward::begin(&self.start, window, false)?;
        // The window it is charged (`docs/design/decisions.md`, "D287").
        engine.limit_window(self.largest);
        let first = self.parcel_starts()[0];
        let parcel = Parcel { plaintext: first.plaintext, crc: first.crc, next_start: 1 };
        let mut read = PalletRead { task: self.clone(), engine, parcel, finished: false };
        read.settle()?;
        Ok(read)
    }
}

/// One pallet, decoded forward by a caller that feeds it.
///
/// Begun by [`PalletTask::begin`]. Each [`PalletRead::read`] takes the pallet's
/// compressed bytes from [`PalletRead::compressed_position`] on — as many as
/// the caller has, a short supply meaning only that more will follow — and
/// space for plaintext. It holds no borrow and is `Send`, so a handle begun on
/// one thread can be fed on another.
pub struct PalletRead {
    task: PalletTask,
    engine: Engine,
    parcel: Parcel,
    finished: bool,
}

/// The parcel a decode is in: where it began, the CRC-32 its index recorded —
/// none in a seek table's pallet — and which of the pallet's parcel starts ends it.
struct Parcel {
    plaintext: u64,
    crc: Option<u32>,
    next_start: usize,
}

impl PalletRead {
    /// The task this decode was begun from.
    pub fn task(&self) -> &PalletTask {
        &self.task
    }

    /// The plaintext offset of the next byte this decode produces.
    pub fn position(&self) -> u64 {
        self.engine.plaintext()
    }

    /// The compressed offset of the next byte the decode takes.
    pub fn compressed_position(&self) -> u64 {
        self.engine.offset()
    }

    /// Whether the pallet has been decoded to its end and checked.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Which of the pallet's parcels the decode is in, counted from its first;
    /// once it is finished, how many it holds.
    pub fn parcel(&self) -> usize {
        if self.finished { self.task.parcel_starts().len() } else { self.parcel.next_start - 1 }
    }

    /// The plaintext offset before which every byte this decode produced has
    /// been checked: the start of the parcel it is in, or the pallet's end once
    /// it is finished.
    pub fn checked(&self) -> u64 {
        if self.finished { self.task.end_plaintext } else { self.parcel.plaintext }
    }

    /// The plaintext offset the parcel the decode is in ends at, where its
    /// reads stop.
    pub fn parcel_end(&self) -> u64 {
        self.task
            .parcel_starts()
            .get(self.parcel.next_start)
            .map_or(self.task.end_plaintext, |start| start.plaintext)
    }

    /// Take compressed bytes from `input` and produce the pallet's plaintext
    /// into `out`, no further than [`PalletRead::parcel_end`]: a read reaching
    /// it returns once the parcel is checked there, at the next parcel start's
    /// compressed offset, possibly having produced nothing.
    ///
    /// # Errors
    ///
    /// [`Error::Truncated`] where `input` is empty and the decode cannot go on
    /// without more; [`Error::BufferSize`] for an empty `out` while plaintext
    /// remains; [`Error::IndexMismatch`] where the pallet runs past or stops
    /// short of where its index says it ends, or reaches a frame declaring a
    /// window wider than its index's largest, at that frame's header, before a
    /// decoder or history is built for it, or does not meet a parcel start
    /// where its index places it; [`Error::PalletCheck`] where a parcel's
    /// CRC-32 does not match; and the framing's, libzstd's and the writer's
    /// checks' refusals.
    pub fn read(&mut self, input: &[u8], out: &mut [u8]) -> Result<Progress> {
        let mut progress = Progress::default();
        let parcel = self.parcel.next_start;
        while !self.finished {
            let left = self.parcel_end() - self.engine.plaintext();
            if out.len() == progress.produced && left > 0 {
                if progress.produced == 0 {
                    return Err(Error::BufferSize { expected: 1, given: 0 });
                }
                break;
            }
            let room =
                (out.len() - progress.produced).min(usize::try_from(left).unwrap_or(usize::MAX));
            let step =
                self.engine
                    .step(
                        &input[progress.consumed..],
                        &mut out[progress.produced..progress.produced + room],
                    )
                    .map_err(|e| match e {
                        Error::WindowCeiling { .. } => self
                            .mismatch("a frame declares a window wider than the index's largest"),
                        e => e,
                    })?;
            progress.consumed += step.consumed;
            progress.produced += step.produced;
            if let Some(event) = step.event {
                self.pass(event.offset())?;
            }
            if let Some(Event::Block { walked, .. }) = step.event
                && walked.plaintext > self.parcel_end() - self.engine.plaintext()
            {
                return Err(self.mismatch("a block runs past its parcel's end"));
            }
            self.meet()?;
            self.settle()?;
            if self.parcel.next_start != parcel {
                break;
            }
            if !step.moved {
                if progress == Progress::default() {
                    return Err(Error::Truncated { offset: self.engine.offset() });
                }
                break;
            }
        }
        Ok(progress)
    }

    /// Finish where the decode rests at the pallet's end, and refuse one that
    /// rests past it.
    fn settle(&mut self) -> Result<()> {
        if !self.engine.is_resting() || self.engine.offset() < self.task.end_offset {
            return Ok(());
        }
        // The file's last pallet ends where the input does, after any skippable
        // frames past its last frame: only between frames.
        if self.task.last && !self.engine.may_end() {
            return Ok(());
        }
        if self.engine.offset() > self.task.end_offset
            || self.engine.plaintext() != self.task.end_plaintext
        {
            return Err(self.mismatch("the pallet ends elsewhere than its index says"));
        }
        if !self.engine.is_listed_done() {
            return Err(self.mismatch("the pallet ends before every frame its seek table lists"));
        }
        if self.parcel.next_start < self.task.parcel_starts().len() {
            return Err(self.mismatch("the pallet ends before a parcel start its index places"));
        }
        self.check()?;
        self.finished = true;
        Ok(())
    }

    /// A place a decode could begin at `offset` was read: where it lies past
    /// the next parcel start, or at it at another plaintext, the parcel start
    /// was never met. A decode rests at each place before reading it, so
    /// [`PalletRead::meet`] has met every parcel start a pass reaches.
    fn pass(&self, offset: u64) -> Result<()> {
        let Some(start) = self.task.parcel_starts().get(self.parcel.next_start) else {
            return Ok(());
        };
        if offset > start.offset
            || (offset == start.offset && self.engine.plaintext() != start.plaintext)
        {
            return Err(self.unmet());
        }
        Ok(())
    }

    /// Where the decode rests at the next parcel start's compressed offset,
    /// the parcel before it is checked and the next begun, the place there
    /// not yet read; one resting past it, or at it at another plaintext, never
    /// met it.
    fn meet(&mut self) -> Result<()> {
        let Some(start) = self.task.parcel_starts().get(self.parcel.next_start).copied() else {
            return Ok(());
        };
        if !self.engine.is_resting() || self.engine.offset() < start.offset {
            return Ok(());
        }
        if self.engine.offset() > start.offset || self.engine.plaintext() != start.plaintext {
            return Err(self.unmet());
        }
        self.check()?;
        let next_start = self.parcel.next_start + 1;
        self.parcel = Parcel { plaintext: start.plaintext, crc: start.crc, next_start };
        Ok(())
    }

    fn unmet(&self) -> Error {
        self.mismatch("the decode does not meet a parcel start where its index places it")
    }

    /// Compare the CRC-32 of the parcel the decode is ending: a seek table's
    /// pallet carries none, its frames checked by their entries.
    fn check(&mut self) -> Result<()> {
        let computed = self.engine.cut();
        if let Some(stored) = self.parcel.crc
            && computed != stored
        {
            return Err(Error::PalletCheck { plaintext: self.parcel.plaintext, stored, computed });
        }
        Ok(())
    }

    fn mismatch(&self, reason: &'static str) -> Error {
        Error::IndexMismatch { plaintext: self.engine.plaintext(), reason }
    }
}
