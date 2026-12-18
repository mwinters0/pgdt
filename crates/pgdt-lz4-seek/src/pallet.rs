//! One pallet decoded from its checkpoint: whole, or forward in pieces.
//!
//! A pallet is decoded with no other pallet's help: from between frames with no
//! history, or from a block header inside a frame with the descriptor its
//! checkpoint states and the window it was handed. Each of its parcels is
//! checked by the CRC-32 its index recorded as the decode reaches the parcel's
//! end, at a parcel start or the pallet's, the last before the decode reports
//! itself finished, besides every check its writer left that the decode reads
//! whole; and the pallet must meet each parcel start and end exactly where its
//! index says, in plaintext and in the compressed file alike, or the decode is
//! refused as disagreeing with the index.
//!
//! **A decode stops at each parcel's end and goes on**: a read produces nothing
//! past the end of the parcel it is in and returns once that parcel is checked,
//! the decode resting where the next parcel's compressed bytes begin, and the
//! next read goes on into that parcel with the same decode
//! (`docs/design/decisions.md`, "D321").

use crate::engine::Engine;
use crate::error::{Error, Result};
use crate::index::{PalletTask, Start};

/// What a step of a decode did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Progress {
    /// Compressed bytes taken from the input.
    pub consumed: usize,
    /// Plaintext bytes written to the output.
    pub produced: usize,
}

impl PalletTask {
    /// Decode the whole pallet into `out`, exactly its plaintext long, from
    /// `compressed`, its [`PalletTask::compressed_range`]'s bytes, with `window`
    /// its checkpoint's history.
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
    /// checkpoint states.
    pub fn begin(&self, window: &[u8]) -> Result<PalletRead> {
        let start = self.start;
        if window.len() != start.window_len() {
            return Err(Error::WindowLength { expected: start.window_len(), given: window.len() });
        }
        let engine = match start.start {
            Start::Frame => Engine::between(start.offset, start.plaintext),
            Start::Block { descriptor, frame_plaintext, .. } => {
                Engine::in_frame(start.offset, start.plaintext, descriptor, frame_plaintext, window)
            }
        };
        let first = self.parcel_starts()[0];
        let crc = first.crc.expect("an index's parcel start carries its CRC-32");
        let parcel = Parcel { plaintext: first.plaintext, crc, next_start: 1 };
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

/// The parcel a decode is in: where it began, the CRC-32 its index recorded,
/// and which of the pallet's parcel starts ends it.
struct Parcel {
    plaintext: u64,
    crc: u32,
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
    /// short of where its index says it ends, or does not meet a parcel start
    /// where its index places it; [`Error::PalletCheck`] where a parcel's CRC-32 does not match;
    /// and the framing's, the block decoder's and the writer's checks'
    /// refusals.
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
            let step = self.engine.step(
                &input[progress.consumed..],
                &mut out[progress.produced..progress.produced + room],
            )?;
            progress.consumed += step.consumed;
            progress.produced += step.produced;
            if self.engine.pending() as u64 > self.parcel_end() - self.engine.plaintext() {
                return Err(self.mismatch("a block runs past its parcel's end"));
            }
            // The index's end is the first place a decode begins at its
            // plaintext, so a pallet holding another there is the file and the
            // index disagreeing — but at the file's end, where an empty frame
            // may follow the last checkpoint's.
            if step.event.is_some()
                && !self.task.last
                && self.engine.plaintext() == self.task.end_plaintext
            {
                return Err(self.mismatch("a frame or block begins where the index places none"));
            }
            if let Some(event) = step.event {
                self.pass(event.offset())?;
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
        if self.engine.offset() > self.task.end_offset
            || self.engine.plaintext() != self.task.end_plaintext
        {
            return Err(self.mismatch("the pallet ends elsewhere than its index says"));
        }
        self.finish()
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
        let crc = start.crc.expect("an index's parcel start carries its CRC-32");
        self.parcel =
            Parcel { plaintext: start.plaintext, crc, next_start: self.parcel.next_start + 1 };
        Ok(())
    }

    fn unmet(&self) -> Error {
        self.mismatch("the decode does not meet a parcel start where its index places it")
    }

    /// Compare the CRC-32 of the parcel the decode is ending.
    fn check(&mut self) -> Result<()> {
        let computed = self.engine.cut();
        if computed != self.parcel.crc {
            return Err(Error::PalletCheck {
                plaintext: self.parcel.plaintext,
                stored: self.parcel.crc,
                computed,
            });
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        if self.parcel.next_start < self.task.parcel_starts().len() {
            return Err(self.mismatch("the pallet ends before a parcel start its index places"));
        }
        self.check()?;
        self.finished = true;
        Ok(())
    }

    fn mismatch(&self, reason: &'static str) -> Error {
        Error::IndexMismatch { plaintext: self.engine.plaintext(), reason }
    }
}
