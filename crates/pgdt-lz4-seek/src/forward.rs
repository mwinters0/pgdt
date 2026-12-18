//! The forward pass: a whole lz4 file decoded in order, its index built as a
//! by-product.
//!
//! # Where a checkpoint goes is a function of the file alone
//!
//! A checkpoint is placed at the file's start and at **the first place a decode
//! can begin at or after each multiple of the spacing** in plaintext: a data
//! block's header, or a frame's start — where the skippable frames before it
//! begin, so no pallet but the last ends holding one — so the same file and
//! spacing give the same index however the caller cuts its buffers, and
//! wherever an earlier pass was interrupted (`docs/design/decisions.md`,
//! "D284"), but for a checkpoint its caller withdraws, which stays a
//! [`ParcelStart`] and after which the next place needing no window is taken
//! though short of the next multiple ([`Forward::withdraw`]). Frames shorter
//! than the spacing coalesce into one pallet, as BGZF members do. An end mark is
//! no place a decode begins, a pallet opening there holding nothing.
//!
//! # What a step hands out
//!
//! The plaintext, into the caller's buffer, and each checkpoint as it is
//! placed, with its window readable from [`Forward::window`] until the next
//! step. A step that places a checkpoint returns at it. Every check the
//! writer left is compared as it is read, but the content checksum of a frame
//! the pass resumed inside ([`Forward::resume`]), and each parcel's CRC-32
//! recorded as it closes, at the next place, kept or withdrawn.

use std::num::NonZeroU64;

use crate::engine::{Engine, Event};
use crate::error::{Error, Result};
use crate::frame::Descriptor;
use crate::index::{Checkpoint, End, Index, ParcelStart, Size, Start};
use crate::pallet::Progress;

/// What a step of the forward pass did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForwardStep {
    /// Compressed bytes taken, and plaintext bytes written.
    pub progress: Progress,
    /// The checkpoint this step placed, its window at [`Forward::window`].
    pub checkpoint: Option<Checkpoint>,
}

/// A forward pass over one lz4 file.
pub struct Forward {
    engine: Engine,
    spacing: NonZeroU64,
    /// The next multiple of the spacing a checkpoint is owed at.
    next_mark: u64,
    /// Whether a checkpoint has been withdrawn since the last one kept: one is
    /// owed still, at the first place carrying no window.
    owed: bool,
    checkpoints: Vec<Checkpoint>,
    /// The checkpoints withdrawn, each a parcel start; those past the last
    /// checkpoint are in its pallet, which the index leaves out until it closes.
    parcel_starts: Vec<ParcelStart>,
    window: Vec<u8>,
    /// Whether the pass has read inside a frame, which a file must hold one
    /// of.
    framed: bool,
    /// How many frames' magics the pass has read.
    frames: u64,
    /// How many of them lie before the last checkpoint: what its index says.
    frames_placed: u64,
    /// The largest descriptor of the frames read, by what a decode of each
    /// holds.
    largest: Option<Descriptor>,
    /// The largest of those before the last checkpoint: what its index says.
    largest_placed: Option<Descriptor>,
    /// `frames_placed` and `largest_placed` before the last checkpoint was
    /// placed, until it is past withdrawing.
    before_last: Option<(u64, Option<Descriptor>)>,
}

impl Forward {
    /// A pass from the file's first byte, placing a checkpoint at the first
    /// place a decode can begin at or after each multiple of `spacing`.
    pub fn new(spacing: NonZeroU64) -> Forward {
        Forward {
            engine: Engine::between(0, 0),
            spacing,
            next_mark: spacing.get(),
            owed: false,
            checkpoints: vec![Checkpoint::frame(0, 0)],
            parcel_starts: Vec::new(),
            window: Vec::new(),
            framed: false,
            frames: 0,
            frames_placed: 0,
            largest: None,
            largest_placed: None,
            before_last: None,
        }
    }

    /// A pass resumed at the last checkpoint of an incomplete `index`, whose
    /// window is `window`; it extends that index, and builds the one an
    /// uninterrupted pass builds.
    ///
    /// A pass resumed inside a frame cannot compare that frame's content
    /// checksum, which covers plaintext an earlier pass decoded; each pallet's
    /// CRC-32 is recorded as before.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidIndex`] for a complete index; [`Error::WindowLength`]
    /// for a window of another length.
    pub fn resume(index: &Index, window: &[u8]) -> Result<Forward> {
        if index.is_complete() {
            return Err(Error::InvalidIndex { reason: "a complete index has nothing to resume" });
        }
        let checkpoints = index.checkpoints().to_vec();
        let last = *checkpoints.last().expect("an index holds a checkpoint");
        if window.len() != last.window_len() {
            return Err(Error::WindowLength { expected: last.window_len(), given: window.len() });
        }
        let engine = match last.start {
            Start::Frame => Engine::between(last.offset, last.plaintext),
            Start::Block { descriptor, frame_plaintext, .. } => {
                Engine::in_frame(last.offset, last.plaintext, descriptor, frame_plaintext, window)
            }
        };
        Ok(Forward {
            engine,
            spacing: index.spacing(),
            next_mark: mark_after(last.plaintext, index.spacing()),
            owed: false,
            checkpoints,
            parcel_starts: index.parcel_starts().to_vec(),
            window: Vec::new(),
            framed: matches!(last.start, Start::Block { .. }),
            frames: index.frame_count(),
            frames_placed: index.frame_count(),
            largest: index.largest_descriptor(),
            largest_placed: index.largest_descriptor(),
            before_last: None,
        })
    }

    /// The plaintext offset of the next byte produced.
    pub fn position(&self) -> u64 {
        self.engine.plaintext()
    }

    /// The compressed offset of the next byte the pass takes.
    pub fn compressed_position(&self) -> u64 {
        self.engine.offset()
    }

    /// The plaintext's length so far: open until [`Forward::finish`].
    pub fn size(&self) -> Size {
        Size::Open { at_least: self.engine.plaintext() }
    }

    /// The window of the last checkpoint a step placed: empty between frames
    /// and in a frame whose blocks are not linked.
    pub fn window(&self) -> &[u8] {
        &self.window
    }

    /// **Take back the checkpoint the last step placed**, its caller keeping no
    /// window of it: it stays a [`ParcelStart`], the pallet before it running on
    /// past it, and the next is owed at the next multiple of the spacing, as
    /// though this one had been kept, or at the first place before it that
    /// carries no window. So a caller deciding by the checkpoints and their
    /// windows alone still builds one index, a resumed pass meeting this
    /// checkpoint again.
    ///
    /// # Panics
    ///
    /// Where the last call of [`Forward::read`] placed none, or it was already
    /// taken back.
    pub fn withdraw(&mut self) {
        let before = self.before_last.take().expect("the last step placed a checkpoint");
        (self.frames_placed, self.largest_placed) = before;
        let withdrawn = self.checkpoints.pop().expect("a checkpoint was placed");
        assert!(!self.checkpoints.is_empty(), "the file's start is never withdrawn");
        self.parcel_starts.push(ParcelStart {
            plaintext: withdrawn.plaintext,
            offset: withdrawn.offset,
            crc: None,
        });
        self.owed = true;
    }

    /// The index as far as the pass has got: its last checkpoint's pallet open,
    /// with no CRC-32 and no parcel start, so that [`Forward::resume`] over it
    /// begins there.
    pub fn index(&self) -> Index {
        let mut checkpoints = self.checkpoints.clone();
        let last = checkpoints.last_mut().expect("a checkpoint");
        last.crc = None;
        let closed = self.parcel_starts.partition_point(|s| s.offset < last.offset);
        let parcel_starts = self.parcel_starts[..closed].to_vec();
        Index::built(
            self.spacing,
            checkpoints,
            parcel_starts,
            self.frames_placed,
            self.largest_placed,
            None,
        )
    }

    /// Take compressed bytes from `input`, which begins at
    /// [`Forward::compressed_position`], and produce plaintext into `out`. A
    /// step that makes no progress with room in `out` and places no
    /// checkpoint needs more input: the caller supplies it or, having none,
    /// calls [`Forward::finish`].
    ///
    /// # Errors
    ///
    /// The framing's and the block decoder's refusals, a frame naming a
    /// dictionary, and a check the writer left that does not match.
    pub fn read(&mut self, input: &[u8], out: &mut [u8]) -> Result<ForwardStep> {
        self.before_last = None;
        let mut progress = Progress::default();
        loop {
            let stepped =
                self.engine.step(&input[progress.consumed..], &mut out[progress.produced..])?;
            progress.consumed += stepped.consumed;
            progress.produced += stepped.produced;
            let checkpoint = match stepped.event {
                Some(event) => self.place(event),
                None => None,
            };
            if checkpoint.is_some() || !stepped.moved || progress.produced == out.len() {
                return Ok(ForwardStep { progress, checkpoint });
            }
        }
    }

    /// Place a checkpoint at `event` where the spacing owes one.
    fn place(&mut self, event: Event) -> Option<Checkpoint> {
        let plaintext = self.engine.plaintext();
        self.framed = true;
        let before = self.largest;
        if matches!(event, Event::Frame { .. }) {
            self.frames += 1;
            let (descriptor, _) = self.engine.frame().expect("a frame's header was read");
            self.largest = Some(larger(self.largest, descriptor));
        }
        let windowless = matches!(event, Event::Frame { .. }) || self.engine.window().is_empty();
        if plaintext < self.next_mark && !(self.owed && windowless) {
            return None;
        }
        self.before_last = Some((self.frames_placed, self.largest_placed));
        let checkpoint = match event {
            Event::Frame { since } => {
                self.window.clear();
                self.frames_placed = self.frames - 1;
                self.largest_placed = before;
                Checkpoint::frame(plaintext, since)
            }
            Event::Block { at } => {
                let (descriptor, frame_plaintext) = self.engine.frame().expect("in a frame");
                self.window.clear();
                self.window.extend_from_slice(self.engine.window());
                let window = u32::try_from(self.window.len()).expect("at most 64 KiB");
                let start = Start::Block { descriptor, frame_plaintext, window };
                self.frames_placed = self.frames;
                self.largest_placed = self.largest;
                Checkpoint { plaintext, offset: at, start, crc: None }
            }
        };
        self.close();
        self.checkpoints.push(checkpoint);
        self.next_mark = mark_after(plaintext, self.spacing);
        self.owed = false;
        Some(checkpoint)
    }

    /// Record the open parcel's CRC-32 on the place beginning it: the last
    /// parcel start, where one lies past the last checkpoint, or that
    /// checkpoint.
    fn close(&mut self) {
        let crc = Some(self.engine.cut());
        let checkpoint = self.checkpoints.last_mut().expect("a checkpoint");
        match self.parcel_starts.last_mut() {
            Some(start) if start.offset > checkpoint.offset => start.crc = crc,
            _ => checkpoint.crc = crc,
        }
    }

    /// The input has ended: the complete index, its end the input's, after
    /// any skippable frames the last frame is followed by.
    ///
    /// # Errors
    ///
    /// [`Error::Truncated`] where the input ended inside a frame, or held
    /// none.
    pub fn finish(mut self) -> Result<Index> {
        if !self.framed || !self.engine.may_end() {
            return Err(Error::Truncated { offset: self.engine.offset() });
        }
        self.close();
        let end = End { plaintext: self.engine.plaintext(), compressed: self.engine.offset() };
        let (checkpoints, parcel_starts) = (self.checkpoints, self.parcel_starts);
        Ok(Index::built(
            self.spacing,
            checkpoints,
            parcel_starts,
            self.frames,
            self.largest,
            Some(end),
        ))
    }
}

/// The larger of `largest` and `descriptor` by what a decode of each holds,
/// `largest` where they tie, so a resumed pass keeps the one an
/// uninterrupted pass keeps.
fn larger(largest: Option<Descriptor>, descriptor: Descriptor) -> Descriptor {
    match largest {
        Some(largest) if largest.decoder_bytes() >= descriptor.decoder_bytes() => largest,
        _ => descriptor,
    }
}

/// The first multiple of `spacing` past `plaintext`.
fn mark_after(plaintext: u64, spacing: NonZeroU64) -> u64 {
    (plaintext / spacing.get() + 1) * spacing.get()
}
