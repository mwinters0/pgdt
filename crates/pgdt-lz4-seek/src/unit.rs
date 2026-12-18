//! One unit decoded from its checkpoint: whole, or forward in pieces.
//!
//! A unit is decoded with no other unit's help: from between frames with no
//! history, or from a block header inside a frame with the descriptor its
//! checkpoint states and the window it was handed. Each of its blocks is
//! checked by the CRC-32 its index recorded as the decode passes the block's
//! end, at a stop or the unit's, the last before the decode reports itself
//! finished, besides every check its writer left that the decode reads whole;
//! and the unit must meet each stop and end exactly where its index says, in
//! plaintext and in the compressed file alike, or the decode is refused as
//! disagreeing with the index.

use crate::engine::Engine;
use crate::error::{Error, Result};
use crate::index::{Start, UnitTask};

/// What a step of a decode did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Progress {
    /// Compressed bytes taken from the input.
    pub consumed: usize,
    /// Plaintext bytes written to the output.
    pub produced: usize,
}

impl UnitTask {
    /// Decode the whole unit into `out`, exactly its plaintext long, from
    /// `compressed`, its [`UnitTask::compressed_range`]'s bytes, with `window`
    /// its checkpoint's history.
    ///
    /// # Errors
    ///
    /// [`Error::BufferSize`] for an `out` of another length; then what
    /// [`UnitTask::begin`] and [`UnitRead::read`] refuse.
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

    /// A forward-only decode of the unit, which the caller feeds.
    ///
    /// # Errors
    ///
    /// [`Error::WindowLength`] where `window` is not the length the
    /// checkpoint states.
    pub fn begin(&self, window: &[u8]) -> Result<UnitRead> {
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
        let crc = start.crc.expect("a decodable unit carries its CRC-32");
        let block = Block { plaintext: start.plaintext, crc, next_stop: 0 };
        let mut read = UnitRead { task: self.clone(), engine, block, finished: false };
        read.settle()?;
        Ok(read)
    }
}

/// One unit, decoded forward by a caller that feeds it.
///
/// Begun by [`UnitTask::begin`]. Each [`UnitRead::read`] takes the unit's
/// compressed bytes from [`UnitRead::compressed_position`] on — as many as
/// the caller has, a short supply meaning only that more will follow — and
/// space for plaintext. It holds no borrow and is `Send`, so a handle begun on
/// one thread can be fed on another.
pub struct UnitRead {
    task: UnitTask,
    engine: Engine,
    block: Block,
    finished: bool,
}

/// The block a decode is in: where it began, the CRC-32 its index recorded,
/// and which of the unit's stops ends it.
struct Block {
    plaintext: u64,
    crc: u32,
    next_stop: usize,
}

impl UnitRead {
    /// The task this decode was begun from.
    pub fn task(&self) -> &UnitTask {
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

    /// Whether the unit has been decoded to its end and checked.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Take compressed bytes from `input` and produce the unit's plaintext
    /// into `out`.
    ///
    /// # Errors
    ///
    /// [`Error::Truncated`] where `input` is empty and the decode cannot go on
    /// without more; [`Error::BufferSize`] for an empty `out` while plaintext
    /// remains; [`Error::IndexMismatch`] where the unit runs past or stops
    /// short of where its index says it ends, or passes a stop it does not
    /// meet; [`Error::UnitCheck`] where a block's CRC-32 does not match; and
    /// the framing's, the block decoder's and the
    /// writer's checks' refusals.
    pub fn read(&mut self, input: &[u8], out: &mut [u8]) -> Result<Progress> {
        let mut progress = Progress::default();
        while !self.finished {
            let left = self.task.end_plaintext - self.engine.plaintext();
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
            if self.engine.pending() as u64 > self.task.end_plaintext - self.engine.plaintext() {
                return Err(self.mismatch("a block runs past the unit's end"));
            }
            // The index's end is the first place a decode begins at its
            // plaintext, so a unit holding another there is the file and the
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
            self.settle()?;
            if !step.moved {
                if progress == Progress::default() {
                    return Err(Error::Truncated { offset: self.engine.offset() });
                }
                break;
            }
        }
        Ok(progress)
    }

    /// Finish where the decode rests at the unit's end, and refuse one that
    /// rests past it.
    fn settle(&mut self) -> Result<()> {
        if !self.engine.is_resting() || self.engine.offset() < self.task.end_offset {
            return Ok(());
        }
        if self.engine.offset() > self.task.end_offset
            || self.engine.plaintext() != self.task.end_plaintext
        {
            return Err(self.mismatch("the unit ends elsewhere than its index says"));
        }
        self.finish()
    }

    /// A place a decode could begin at `offset` was read: where it is the
    /// next stop, the block before it is checked and the next begun, and
    /// where it lies past that stop, the stop was never met.
    fn pass(&mut self, offset: u64) -> Result<()> {
        let Some(stop) = self.task.stops().get(self.block.next_stop).copied() else {
            return Ok(());
        };
        if offset > stop.offset
            || (offset == stop.offset && self.engine.plaintext() != stop.plaintext)
        {
            return Err(self.mismatch("the decode does not meet a stop where its index places it"));
        }
        if offset == stop.offset {
            self.check()?;
            let crc = stop.crc.expect("an index's stop carries its CRC-32");
            self.block =
                Block { plaintext: stop.plaintext, crc, next_stop: self.block.next_stop + 1 };
        }
        Ok(())
    }

    /// Compare the CRC-32 of the block the decode is ending.
    fn check(&mut self) -> Result<()> {
        let computed = self.engine.cut();
        if computed != self.block.crc {
            return Err(Error::UnitCheck {
                plaintext: self.block.plaintext,
                stored: self.block.crc,
                computed,
            });
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        if self.block.next_stop < self.task.stops().len() {
            return Err(self.mismatch("the unit ends before a stop its index places"));
        }
        self.check()?;
        self.finished = true;
        Ok(())
    }

    fn mismatch(&self, reason: &'static str) -> Error {
        Error::IndexMismatch { plaintext: self.engine.plaintext(), reason }
    }
}
