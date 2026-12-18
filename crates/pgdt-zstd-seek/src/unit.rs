//! One unit decoded from its checkpoint: whole, or forward in pieces.
//!
//! A unit is decoded with no other unit's help: from between frames with no
//! history, or from a block boundary inside a frame with the state its
//! checkpoint's window carries. Each of its parcels is checked by the CRC-32
//! its index recorded as the decode passes the parcel's end, at a parcel start
//! or the unit's, the last before the decode reports itself finished — or, read
//! from a seek table, each frame by its entry — besides every check its writer
//! left that libzstd reads whole; and the unit must meet each parcel start and
//! end exactly where its index says, in plaintext and in the compressed file
//! alike, and hold no frame wider than its index's largest window, or the
//! decode is refused as disagreeing with the index.

use crate::engine::{Engine, Event};
use crate::error::{Error, Result};
use crate::forward;
use crate::index::UnitTask;
use crate::resume::Progress;

impl UnitTask {
    /// Decode the whole unit into `out`, exactly its plaintext long, from
    /// `compressed`, its [`UnitTask::compressed_range`]'s bytes, with `window`
    /// its checkpoint's.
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
    /// checkpoint states; [`Error::InvalidIndex`] where its entropy does not
    /// decode as a checkpoint's; what a resume refuses.
    pub fn begin(&self, window: &[u8]) -> Result<UnitRead> {
        let mut engine = forward::begin(&self.start, window, false)?;
        // The window it is charged (`docs/design/decisions.md`, "D287").
        engine.limit_window(self.largest);
        let parcel = Parcel { plaintext: self.start.plaintext, crc: self.start.crc, next_start: 0 };
        let mut read = UnitRead { task: self.clone(), engine, parcel, finished: false };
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
    parcel: Parcel,
    finished: bool,
}

/// The parcel a decode is in: where it began, the CRC-32 its index recorded —
/// none in a seek table's unit — and which of the unit's parcel starts ends it.
struct Parcel {
    plaintext: u64,
    crc: Option<u32>,
    next_start: usize,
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
    /// short of where its index says it ends, or reaches a frame declaring a
    /// window wider than its index's largest, at that frame's header, before a
    /// decoder or history is built for it, or passes a parcel start it does not
    /// meet; [`Error::UnitCheck`] where a parcel's CRC-32 does not match; and
    /// the framing's, libzstd's and the writer's checks' refusals.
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
            if let Some(Event::Block { walked, .. }) = step.event
                && walked.plaintext > self.task.end_plaintext - self.engine.plaintext()
            {
                return Err(self.mismatch("a block runs past the unit's end"));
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
        // The file's last unit ends where the input does, after any skippable
        // frames past its last frame: only between frames.
        if self.task.last && !self.engine.may_end() {
            return Ok(());
        }
        if self.engine.offset() > self.task.end_offset
            || self.engine.plaintext() != self.task.end_plaintext
        {
            return Err(self.mismatch("the unit ends elsewhere than its index says"));
        }
        if !self.engine.is_listed_done() {
            return Err(self.mismatch("the unit ends before every frame its seek table lists"));
        }
        if self.parcel.next_start < self.task.parcel_starts().len() {
            return Err(self.mismatch("the unit ends before a parcel start its index places"));
        }
        self.check()?;
        self.finished = true;
        Ok(())
    }

    /// A place a decode could begin at `offset` was read: where it is the next
    /// parcel start, the parcel before it is checked and the next begun, and
    /// where it lies past that parcel start, the parcel start was never met.
    fn pass(&mut self, offset: u64) -> Result<()> {
        let Some(start) = self.task.parcel_starts().get(self.parcel.next_start).copied() else {
            return Ok(());
        };
        if offset > start.offset
            || (offset == start.offset && self.engine.plaintext() != start.plaintext)
        {
            return Err(
                self.mismatch("the decode does not meet a parcel start where its index places it")
            );
        }
        if offset == start.offset {
            self.check()?;
            let next_start = self.parcel.next_start + 1;
            self.parcel = Parcel { plaintext: start.plaintext, crc: start.crc, next_start };
        }
        Ok(())
    }

    /// Compare the CRC-32 of the parcel the decode is ending: a seek table's
    /// unit carries none, its frames checked by their entries.
    fn check(&mut self) -> Result<()> {
        let computed = self.engine.cut();
        if let Some(stored) = self.parcel.crc
            && computed != stored
        {
            return Err(Error::UnitCheck { plaintext: self.parcel.plaintext, stored, computed });
        }
        Ok(())
    }

    fn mismatch(&self, reason: &'static str) -> Error {
        Error::IndexMismatch { plaintext: self.engine.plaintext(), reason }
    }
}
