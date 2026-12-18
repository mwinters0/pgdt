//! One pallet decoded from its checkpoint: whole, or forward in pieces.
//!
//! A pallet is decoded with no other pallet's help: from a member start with no
//! history, or from inside a member with the window its checkpoint states —
//! inside a static block, a static block's header primed ahead of its bit.
//! Each of its parcels is checked by the CRC-32 its index recorded as the
//! decode's plaintext reaches the parcel's end, at a parcel start or the
//! pallet's, the last before the decode reports itself finished, and by the
//! trailer of every member it holds whole. A parcel start is held to its
//! plaintext and the CRC-32 of the parcel it ends alone, as an end before a
//! symbol is (below), a parcel start being as often one. The pallet must end
//! exactly where its index says, in plaintext and, at a block boundary or
//! a member's end, in the compressed file alike, or the decode is refused as
//! disagreeing with the index. One ending before a static block's symbol is
//! held to its plaintext length and its CRC-32: the inflater, stopped there by
//! its output, may have read on into the next symbol, so where it stands in
//! the compressed file says nothing.
//!
//! **A decode stops at each parcel's end and goes on**: a read produces nothing
//! past the end of the parcel it is in and returns once that parcel is checked,
//! as its plaintext reaches the parcel's end, and the next read goes on into the
//! next parcel with the same inflater
//! (`docs/design/decisions.md`, "D321").

use crate::check::Check;
use crate::engine::{Engine, Event, Member};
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
    /// `compressed`, its [`PalletTask::compressed_range`]'s bytes (more after
    /// them are left unread but where the pallet ends before a static block's
    /// symbol, the inflater then reading on into it), with `window` its
    /// checkpoint's history.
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
            Start::Member => Engine::at_member(self.framing, start.bit / 8, start.plaintext)?,
            Start::Block { .. } | Start::Symbol { .. } => {
                let member = Member::resumed(
                    self.framing,
                    self.member_offset,
                    self.member_plaintext,
                    None,
                    start.plaintext,
                );
                match start.start {
                    Start::Symbol { last, .. } => {
                        Engine::at_symbol(start.bit, last, start.plaintext, window, member)?
                    }
                    _ => Engine::at_block(start.bit, start.plaintext, window, member)?,
                }
            }
        };
        let first = self.parcel_starts()[0];
        let parcel = Parcel { plaintext: first.plaintext, check: first.check, next_start: 1 };
        let mut read = PalletRead { task: self.clone(), engine, parcel, finished: false };
        read.pass_parcel_starts()?;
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

/// The parcel a decode is in: where it began, the checks its index recorded —
/// none in a pallet of whole BGZF members — and which of the pallet's parcel starts
/// ends it.
struct Parcel {
    plaintext: u64,
    check: Option<Check>,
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
        self.engine.compressed_position()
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
    /// it returns once the parcel is checked there.
    ///
    /// # Errors
    ///
    /// [`Error::Truncated`] where `input` is empty and the decode cannot go on
    /// without more; [`Error::BufferSize`] for an empty `out` while plaintext
    /// remains; [`Error::IndexMismatch`] where the pallet runs past or stops
    /// short of where its index says it ends; [`Error::PalletCheck`] where a
    /// parcel's CRC-32 does not match, and
    /// [`Error::MemberCheck`], [`Error::MemberLength`] and
    /// [`Error::StreamCheck`] where a check does not match; and the framing's
    /// and the inflater's refusals.
    pub fn read(&mut self, input: &[u8], out: &mut [u8]) -> Result<Progress> {
        let mut progress = Progress::default();
        let parcel = self.parcel.next_start;
        while !self.finished {
            // Each parcel start is met as the plaintext reaches it, the output
            // cut there.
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
            self.pass_parcel_starts()?;
            // Held to its plaintext and CRC-32 alone, not to its compressed
            // end (`docs/design/decisions.md`, "D118").
            if self.task.ends_at_symbol && self.engine.plaintext() == self.task.end_plaintext {
                self.finish()?;
                break;
            }
            if let Some(Event::Block { bit }) = step.event
                && !self.task.ends_at_member
            {
                // The index's end is the first boundary at its plaintext, so
                // any other boundary there, or one at or past its bit, is the
                // file and the index disagreeing.
                let at_end = self.engine.plaintext() == self.task.end_plaintext;
                if at_end && bit == self.task.end_bit {
                    self.finish()?;
                    break;
                }
                if at_end || bit >= self.task.end_bit {
                    return Err(self.mismatch("a block ends where the index places none"));
                }
            }
            self.settle()?;
            if self.parcel.next_start != parcel {
                break;
            }
            if !step.progressed() {
                if progress.consumed < input.len() {
                    return Err(self.mismatch("the pallet runs on past its plaintext"));
                }
                if progress == Progress::default() {
                    return Err(Error::Truncated { offset: self.engine.compressed_position() });
                }
                break;
            }
        }
        Ok(progress)
    }

    /// Finish where the engine sits between members at the pallet's end, and
    /// refuse a decode that went past it.
    fn settle(&mut self) -> Result<()> {
        if !self.task.ends_at_member || !self.engine.is_between() {
            return Ok(());
        }
        let at = self.engine.compressed_position();
        let end = self.task.end_bit / 8;
        if at < end {
            return Ok(());
        }
        if at > end || self.engine.plaintext() != self.task.end_plaintext {
            return Err(self.mismatch("the pallet's members end elsewhere than its index says"));
        }
        self.finish()
    }

    /// Check each parcel ending at a parcel start the plaintext has reached,
    /// and begin the next.
    fn pass_parcel_starts(&mut self) -> Result<()> {
        while let Some(start) = self.task.parcel_starts().get(self.parcel.next_start).copied()
            && self.engine.plaintext() == start.plaintext
        {
            self.check(self.engine.run())?;
            self.engine.cut();
            let next_start = self.parcel.next_start + 1;
            self.parcel = Parcel { plaintext: start.plaintext, check: start.check, next_start };
        }
        Ok(())
    }

    /// Compare `run`, the checks of the parcel the decode is ending, with its
    /// index's: its CRC-32 alone, an Adler-32 being the trailer's to be
    /// compared with.
    fn check(&self, run: Check) -> Result<()> {
        if let Some(stored) = self.parcel.check.map(|check| check.crc)
            && run.crc != stored
        {
            return Err(Error::PalletCheck {
                plaintext: self.parcel.plaintext,
                stored,
                computed: run.crc,
            });
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        if self.parcel.next_start < self.task.parcel_starts().len() {
            return Err(self.mismatch("the pallet ends before a parcel start its index places"));
        }
        self.check(self.engine.run())?;
        self.finished = true;
        Ok(())
    }

    fn mismatch(&self, reason: &'static str) -> Error {
        Error::IndexMismatch { plaintext: self.engine.plaintext(), reason }
    }
}

#[cfg(test)]
mod tests;
