//! The forward pass: a whole zstd file decoded in order, its index built as a
//! by-product.
//!
//! # Where a checkpoint goes is a function of the file alone
//!
//! A checkpoint is placed at the file's start and at **the first place a decode
//! can begin at or after each multiple of the checkpoint spacing** in
//! plaintext, **whose restated RLE table fits** (below): a frame's start —
//! where the skippable frames before it begin — or a block boundary inside one;
//! and a [`ParcelStart`] alone at the first such place at or after each
//! multiple of the parcel spacing where no checkpoint is owed ([`Spacing`]). So
//! the same file and spacings give the same index however the caller cuts its
//! buffers, and wherever an earlier pass was interrupted
//! (`docs/design/decisions.md`, "D286"), but for a checkpoint its caller
//! withdraws, which stays a [`ParcelStart`] and after which the next frame's
//! start is taken though short of the next multiple ([`Forward::withdraw`]).
//! Frames shorter than the checkpoint spacing coalesce into one pallet.
//!
//! A resume is refused only where the state at its boundary holds a repeat
//! offset past the window it declares (the frame's, or 1 KiB at least), which a frame matching past it leaves
//! (`KD232`), or holds a table as RLE and the first block after it to carry sequences repeats that table and
//! outgrows its frame's largest block once restated (`Error::Restated`). So a
//! boundary whose state holds one is accepted only where the block after it
//! settles the question: one carrying sequences that fits restated, or its
//! frame's last. Each boundary is decided by its own state and the block
//! after it, so a pass resumed anywhere decides it as the whole pass did. A
//! block carrying no sequences leaves the tables as they were, so every
//! boundary of a run of them shares one verdict, the block ending the run's;
//! passing them over moves the checkpoint to the run's end (D286).
//!
//! # What a step hands out
//!
//! The plaintext, into the caller's buffer, and each checkpoint as it is
//! placed, with its window — the state it carries — readable from
//! [`Forward::window`] until the next step. A step that places a checkpoint
//! returns at it. A frame read from its header has its checksum compared by
//! libzstd and its stated content size as it ends, and each parcel's CRC-32 is recorded as it closes, at
//! the next place, kept or withdrawn.

use crate::carried;
use crate::engine::{Engine, Event};
use crate::entropy::{Entropy, Table};
use crate::error::{Error, Result};
use crate::frame::{self, Spacing, mark_after};
use crate::index::{Checkpoint, End, Index, ParcelStart, Size, Start};
use crate::resume::Progress;
use crate::seekable::SeekTable;

/// What a step of the forward pass did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForwardStep {
    /// Compressed bytes taken, and plaintext bytes written.
    pub progress: Progress,
    /// The checkpoint this step placed, its window at [`Forward::window`].
    pub checkpoint: Option<Checkpoint>,
    /// The compressed offset of the parcel start this step opened: a
    /// checkpoint's, or one the parcel spacing alone owed.
    pub parcel_start: Option<u64>,
}

/// A forward pass over one zstd file.
pub struct Forward {
    engine: Engine,
    spacing: Spacing,
    /// The next multiple of the checkpoint spacing a checkpoint is owed at.
    next_mark: u64,
    /// The next multiple of the parcel spacing a parcel start is owed at.
    next_parcel: u64,
    /// Whether a checkpoint has been withdrawn since the last one kept: one is
    /// owed still, at the first place carrying no window.
    owed: bool,
    checkpoints: Vec<Checkpoint>,
    /// Every place's parcel start, kept or withdrawn, the last the open
    /// parcel's, with no CRC-32 yet; those from the last checkpoint on are in its
    /// pallet, which the index leaves out until it closes.
    parcel_starts: Vec<ParcelStart>,
    window: Vec<u8>,
    /// Whether the pass has read a frame's header, which a file must hold.
    framed: bool,
    /// How many frames' headers the pass has read.
    frames: u64,
    /// How many of them lie before the last checkpoint: what its index says.
    frames_placed: u64,
    /// The largest window of the frames read.
    largest: Option<u64>,
    /// The largest of those before the last checkpoint: what its index says.
    largest_placed: Option<u64>,
    /// `frames_placed` and `largest_placed` before the last checkpoint was
    /// placed, until it is past withdrawing.
    before_last: Option<(u64, Option<u64>)>,
}

impl Forward {
    /// A pass from the file's first byte, placing a checkpoint at the first
    /// place a decode can begin at or after each multiple of `spacing`'s
    /// checkpoint spacing, and a parcel start alone at each multiple of its
    /// parcel spacing short of that ([`crate::spacing`]).
    pub fn new(spacing: Spacing) -> Forward {
        Forward {
            engine: Engine::between(0, 0, true),
            spacing,
            next_mark: spacing.checkpoint.get(),
            next_parcel: spacing.parcel.get(),
            owed: false,
            checkpoints: vec![Checkpoint::frame(0, 0)],
            parcel_starts: vec![ParcelStart { plaintext: 0, offset: 0, crc: None }],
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
    /// checksum, which covers plaintext an earlier pass decoded; each parcel's
    /// CRC-32 is recorded as before.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidIndex`] for a complete index, or a window whose
    /// entropy does not decode as a checkpoint's; [`Error::WindowLength`] for
    /// a window of another length; what a resume refuses.
    pub fn resume(index: &Index, window: &[u8]) -> Result<Forward> {
        if index.is_complete() {
            return Err(Error::InvalidIndex { reason: "a complete index has nothing to resume" });
        }
        let checkpoints = index.checkpoints().to_vec();
        let last = *checkpoints.last().expect("an index holds a checkpoint");
        let engine = begin(&last, window, true)?;
        let mut parcel_starts = index.parcel_starts().to_vec();
        parcel_starts.push(ParcelStart {
            plaintext: last.plaintext,
            offset: last.offset,
            crc: None,
        });
        Ok(Forward {
            engine,
            spacing: index.spacing(),
            next_mark: mark_after(last.plaintext, index.spacing().checkpoint),
            next_parcel: mark_after(last.plaintext, index.spacing().parcel),
            owed: false,
            checkpoints,
            parcel_starts,
            window: Vec::new(),
            framed: matches!(last.start, Start::Block { .. }),
            frames: index.frame_count(),
            frames_placed: index.frame_count(),
            largest: index.largest_window(),
            largest_placed: index.largest_window(),
            before_last: None,
        })
    }

    /// **Refuse every frame the pass reads from here on whose header declares
    /// a window past `ceiling`**, at that header, before a decoder or the
    /// history it keeps is built: what a caller charged for narrower frames
    /// sets where a wider one stops the pass ([`Error::WindowCeiling`]).
    /// `None` admits every window a frame can declare.
    pub fn limit_window(&mut self, ceiling: Option<u64>) {
        self.engine.limit_window(ceiling.unwrap_or(frame::WINDOW_MAX));
    }

    /// **Hold each frame the pass reads from here on to `table`, its file's
    /// seek table**, as a pallet read from the table is: where it begins, its
    /// lengths, and its plaintext's checksum where the table lists one, the
    /// frame failing that checksum refused ([`Error::FrameCheck`]) as its
    /// pass reaches its end. A place or a length the pass contradicts sets
    /// the table aside instead ([`Forward::set_aside`]), the pass reading on
    /// unchecked, since nothing it builds rests on the table
    /// (`docs/design/decisions.md`, "D292"). A frame a resumed pass begins
    /// inside is not held, its plaintext before the checkpoint an earlier
    /// pass's.
    pub fn check_against(&mut self, table: &SeekTable) {
        let (at, entries, checksums) = table.entries_from(self.engine.offset());
        self.engine.hold_to(at, entries, checksums);
    }

    /// Why the table [`Forward::check_against`] held the pass to was set
    /// aside, the pass contradicting an entry's place or lengths: `None`
    /// while it holds, or where the pass was held to none.
    pub fn set_aside(&self) -> Option<&Error> {
        self.engine.set_aside()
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

    /// The window of the last checkpoint a step placed: empty between
    /// frames, and inside one the state the frame carries there.
    pub fn window(&self) -> &[u8] {
        &self.window
    }

    /// **Take back the checkpoint the last step placed**, its caller keeping no
    /// window of it: its [`ParcelStart`] stays, the pallet before it running on
    /// past it, and the next is owed at the next multiple of the checkpoint
    /// spacing, as though this one had been kept, or at the first place before
    /// it that carries no window. So a caller deciding by the checkpoints and their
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
        self.checkpoints.pop().expect("a checkpoint was placed");
        assert!(!self.checkpoints.is_empty(), "the file's start is never withdrawn");
        self.owed = true;
    }

    /// The index as far as the pass has got: its last checkpoint's pallet open,
    /// with no parcel start, so that [`Forward::resume`] over it begins there.
    pub fn index(&self) -> Index {
        let last = self.checkpoints.last().expect("a checkpoint");
        let closed = self.parcel_starts.partition_point(|s| s.offset < last.offset);
        let parcel_starts = self.parcel_starts[..closed].to_vec();
        Index::built(
            self.spacing,
            self.checkpoints.clone(),
            parcel_starts,
            self.frames_placed,
            self.largest_placed,
            None,
        )
    }

    /// Take compressed bytes from `input`, which begins at
    /// [`Forward::compressed_position`], and produce plaintext into `out`. A
    /// step that makes no progress with room in `out` and opens no parcel
    /// needs more input: the caller supplies it or, having none, calls
    /// [`Forward::finish`].
    ///
    /// # Errors
    ///
    /// The framing's refusals, libzstd's, a block decoding to other than its
    /// walk read, a frame naming a dictionary or declaring a window past the
    /// pass's ceiling ([`Forward::limit_window`]), and a check the writer left
    /// that does not match.
    pub fn read(&mut self, input: &[u8], out: &mut [u8]) -> Result<ForwardStep> {
        self.before_last = None;
        let mut progress = Progress::default();
        loop {
            let stepped =
                self.engine.step(&input[progress.consumed..], &mut out[progress.produced..])?;
            progress.consumed += stepped.consumed;
            progress.produced += stepped.produced;
            let opened = self.parcel_starts.len();
            let checkpoint = match stepped.event {
                Some(event) => self.consider(event)?,
                None => None,
            };
            let parcel_start = self.parcel_starts.get(opened).map(|start| start.offset);
            if parcel_start.is_some() || !stepped.moved || progress.produced == out.len() {
                return Ok(ForwardStep { progress, checkpoint, parcel_start });
            }
        }
    }

    /// Place a checkpoint at `event` where the checkpoint spacing owes one, or a
    /// parcel start alone where only the parcel spacing does, its resume accepted
    /// but for a repeat offset past the window (`KD232`). Where the tables hold an RLE one
    /// ([`holds_rle`]) neither falls until a block settles its resume, so a
    /// parcel can run past its spacing.
    fn consider(&mut self, event: Event) -> Result<Option<Checkpoint>> {
        let (at, walked, last) = match event {
            Event::Frame { since } => return Ok(self.frame_start(since)),
            Event::Block { at, walked, last } => (at, walked, last),
        };
        let plaintext = self.engine.plaintext();
        if plaintext < self.next_parcel && plaintext < self.next_mark {
            return Ok(None);
        }
        let entropy = self.engine.entropy().expect("a block is inside a frame");
        let (descriptor, frame_plaintext) = self.engine.frame().expect("in a frame");
        if holds_rle(entropy) {
            let block_max = frame::Header::declaring(descriptor.resume_window())?.block_max();
            let settled = if walked.sequences { walked.restated <= block_max } else { last };
            if !settled {
                return Ok(None);
            }
        }
        if plaintext < self.next_mark {
            self.parcel_start(plaintext, at);
            return Ok(None);
        }
        self.window.clear();
        let entropy_len = carried::encode(entropy, &mut self.window);
        self.engine.history_to(&mut self.window);
        let start = Start::Block {
            descriptor,
            frame_plaintext,
            entropy: u16::try_from(entropy_len).expect("an encoding under 64 KiB"),
            history: u32::try_from(self.engine.history_len()).expect("a window under 4 GiB"),
        };
        self.before_last = Some((self.frames_placed, self.largest_placed));
        self.frames_placed = self.frames;
        self.largest_placed = self.largest;
        let crc = self.engine.cut();
        Ok(Some(self.push(Checkpoint { plaintext, offset: at, start }, crc)))
    }

    /// A frame's header was read, the frame beginning at `since`.
    fn frame_start(&mut self, since: u64) -> Option<Checkpoint> {
        let (descriptor, _) = self.engine.frame().expect("a frame's header was read");
        let before = self.largest;
        self.framed = true;
        self.frames += 1;
        self.largest = Some(before.map_or(descriptor.window, |w| w.max(descriptor.window)));
        let plaintext = self.engine.plaintext();
        if plaintext < self.next_mark && !self.owed {
            if plaintext >= self.next_parcel {
                self.parcel_start(plaintext, since);
            }
            return None;
        }
        self.window.clear();
        self.before_last = Some((self.frames_placed, self.largest_placed));
        self.frames_placed = self.frames - 1;
        self.largest_placed = before;
        let crc = self.engine.cut();
        Some(self.push(Checkpoint::frame(plaintext, since), crc))
    }

    /// Record `crc` on the open parcel's start and open `checkpoint`'s.
    fn push(&mut self, checkpoint: Checkpoint, crc: u32) -> Checkpoint {
        self.close(crc);
        self.checkpoints.push(checkpoint);
        let (plaintext, offset) = (checkpoint.plaintext, checkpoint.offset);
        self.parcel_starts.push(ParcelStart { plaintext, offset, crc: None });
        self.next_mark = mark_after(plaintext, self.spacing.checkpoint);
        self.next_parcel = mark_after(plaintext, self.spacing.parcel);
        self.owed = false;
        checkpoint
    }

    /// Close the open parcel and open one at `plaintext` and `offset`, a place
    /// the parcel spacing owes and the checkpoint spacing does not.
    fn parcel_start(&mut self, plaintext: u64, offset: u64) {
        let crc = self.engine.cut();
        self.close(crc);
        self.parcel_starts.push(ParcelStart { plaintext, offset, crc: None });
        self.next_parcel = mark_after(plaintext, self.spacing.parcel);
    }

    /// The input has ended: the complete index, its end where the last frame
    /// did.
    ///
    /// # Errors
    ///
    /// [`Error::Truncated`] where the input ended inside a frame, or held
    /// none.
    pub fn finish(mut self) -> Result<Index> {
        if !self.framed || !self.engine.may_end() {
            return Err(Error::Truncated { offset: self.engine.offset() });
        }
        let crc = self.engine.cut();
        self.close(crc);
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

    /// Record the open parcel's CRC-32, `crc`, on its parcel start, the last.
    fn close(&mut self, crc: u32) {
        self.parcel_starts.last_mut().expect("the open parcel's start").crc = Some(crc);
    }
}

/// A decode begun at `checkpoint`, whose window is `window`, keeping each
/// frame's history where `keeps_history` asks.
pub(crate) fn begin(checkpoint: &Checkpoint, window: &[u8], keeps_history: bool) -> Result<Engine> {
    if window.len() != checkpoint.window_len() {
        return Err(Error::WindowLength { expected: checkpoint.window_len(), given: window.len() });
    }
    match checkpoint.start {
        Start::Frame => Ok(Engine::between(checkpoint.offset, checkpoint.plaintext, keeps_history)),
        Start::Seekable { checksums, .. } => {
            let mut engine =
                Engine::between(checkpoint.offset, checkpoint.plaintext, keeps_history);
            engine.list(window, checksums);
            Ok(engine)
        }
        Start::Block { descriptor, frame_plaintext, entropy, .. } => {
            let (encoded, history) = window.split_at(usize::from(entropy));
            let entropy = carried::decode(encoded).ok_or(Error::InvalidIndex {
                reason: "a window that is not what a checkpoint carries",
            })?;
            Engine::in_frame(
                checkpoint.offset,
                checkpoint.plaintext,
                descriptor,
                frame_plaintext,
                entropy,
                history,
                keeps_history,
            )
        }
    }
}

/// Whether `entropy` holds a sequence table as RLE, which a resume restates.
fn holds_rle(entropy: &Entropy) -> bool {
    [&entropy.literal_lengths, &entropy.offsets, &entropy.match_lengths]
        .iter()
        .any(|table| matches!(table, Table::Rle(_)))
}
