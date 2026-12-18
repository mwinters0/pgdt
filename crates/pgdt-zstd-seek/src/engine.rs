//! The decode under a forward pass and a pallet read: frames, blocks and the
//! skippable frames between them, read in order from bytes the caller feeds,
//! stopping at each place a decode could begin.
//!
//! **A step does one thing**: reads a frame's header, skips, gathers a block
//! and walks it, or feeds a walked block to libzstd and hands out what it
//! decodes. A step reading a frame's header, or walking a block, reports it
//! as an [`Event`] before the block is decoded, so the caller sees each place
//! a checkpoint could go with the state before it intact.
//!
//! **libzstd is fed one whole block at a time**, so each block boundary is a
//! place its output stops (`docs/design/runtime-invariants.md`, "RT33"): a
//! frame read from its header by a context fed that header, so libzstd
//! compares its checksum, and this crate every frame's stated size at its end
//! (`Engine::end_frame`); a frame entered at a checkpoint inside it by a
//! [`Resume`], which reads no checksum. Each block decodes to
//! the plaintext its walk read, or the decode is refused as disagreeing with
//! it. The CRC-32 of the plaintext since the last [`Engine::cut`] is kept
//! beside, and a pallet read from a seek table, or a pass told its file's
//! table, holds each frame to its entry.

mod decoder;
mod listed;

use crc32fast::Hasher as Crc;

use crate::block::{self, HEADER_LEN};
use crate::entropy::Entropy;
use crate::error::{Error, Result};
use crate::frame::{BLOCK_SIZE_MAX, Descriptor, HEADER_FIXED, Magic, WINDOW_MAX};
use crate::ring::Ring;
use crate::walk::{self, Fault, Scratch, Walked};

use decoder::Decoder;
use listed::Listed;

/// A place a decode could begin, reported as the step reading it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    /// A frame's header was read. A decode of the frame begins at `since`,
    /// where the skippable frames before it, if any, began.
    Frame { since: u64 },
    /// The block whose header is at `at` was read whole and walked, not yet
    /// decoded: [`Engine::entropy`] and the history are the state before it.
    Block {
        at: u64,
        walked: Walked,
        /// The frame ends with it.
        last: bool,
    },
}

impl Event {
    /// The compressed offset a decode beginning at this place begins at.
    pub(crate) fn offset(self) -> u64 {
        match self {
            Event::Frame { since } => since,
            Event::Block { at, .. } => at,
        }
    }
}

/// What one step did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Stepped {
    pub(crate) consumed: usize,
    pub(crate) produced: usize,
    pub(crate) event: Option<Event>,
    /// Whether the step moved the decode at all: a header read whole from
    /// bytes gathered earlier consumes nothing and still moves it.
    pub(crate) moved: bool,
}

enum State {
    /// Between frames: a frame's magic, a skippable frame's or the input's
    /// end comes next. A frame read from here begins at `since`.
    Between { since: u64 },
    /// Inside a skippable frame, `left` bytes of it still to pass.
    Skipping { since: u64, left: u64 },
    /// Inside a frame.
    Frame { frame: Box<Frame>, piece: Piece },
}

struct Frame {
    descriptor: Descriptor,
    /// The frame's first plaintext offset.
    plaintext: u64,
    decoder: Decoder,
    /// The state the frame carries across the next block boundary.
    entropy: Entropy,
}

enum Piece {
    /// The next block's header.
    Header,
    /// The block whose header is at `at`, gathered with it.
    Body { at: u64, header: block::Header },
    /// The gathered block, walked to `walked` and `next`, not yet decoded.
    Walked { at: u64, header: block::Header, walked: Walked, next: Entropy },
    /// The gathered block fed to the decoder from `fed`, `owed` bytes of its
    /// plaintext not yet handed out.
    Decoding { at: u64, fed: usize, owed: u64, last: bool },
    /// The content checksum after the last block.
    Checksum,
}

/// One decode, from a place a decode can begin.
pub(crate) struct Engine {
    /// The compressed offset of the next byte taken from the input.
    offset: u64,
    /// The plaintext offset of the next byte handed out.
    plaintext: u64,
    state: State,
    /// The bytes of a piece gathered across calls; taken from the input, so
    /// counted in `offset`.
    gathered: Vec<u8>,
    /// The frame's last plaintext, up to its window, where the decode places
    /// checkpoints; a pallet decode keeps none.
    history: Ring,
    keeps_history: bool,
    /// The widest window a frame read from its header may declare.
    window_ceiling: u64,
    scratch: Scratch,
    /// The context a frame read from its header is decoded by, kept across
    /// frames.
    context: Option<zstd_safe::DCtx<'static>>,
    crc: Crc,
    /// The entries a pallet read from a seek table, or a pass told its file's
    /// table, holds its frames to.
    listed: Option<Listed>,
    /// Why a pass set its table aside, where it did.
    set_aside: Option<Error>,
}

impl Engine {
    /// A decode between frames at compressed `offset`, plaintext `plaintext`,
    /// keeping each frame's history where `keeps_history` asks.
    pub(crate) fn between(offset: u64, plaintext: u64, keeps_history: bool) -> Engine {
        Engine::new(offset, plaintext, State::Between { since: offset }, keeps_history)
    }

    /// A decode at the block header at compressed `offset` of a frame
    /// `descriptor` describes, whose plaintext began at `frame_plaintext`,
    /// carrying `entropy` and `history` across the boundary.
    pub(crate) fn in_frame(
        offset: u64,
        plaintext: u64,
        descriptor: Descriptor,
        frame_plaintext: u64,
        entropy: Entropy,
        history: &[u8],
        keeps_history: bool,
    ) -> Result<Engine> {
        let decoder = Decoder::resumed(&descriptor, &entropy, history)?;
        let frame = Frame { descriptor, plaintext: frame_plaintext, decoder, entropy };
        let mut engine = Engine::new(
            offset,
            plaintext,
            State::Frame { frame: Box::new(frame), piece: Piece::Header },
            keeps_history,
        );
        engine.history.reset(engine.ring_cap(&descriptor));
        engine.history.push(history);
        Ok(engine)
    }

    fn new(offset: u64, plaintext: u64, state: State, keeps_history: bool) -> Engine {
        Engine {
            offset,
            plaintext,
            state,
            gathered: Vec::new(),
            history: Ring::default(),
            keeps_history,
            window_ceiling: WINDOW_MAX,
            scratch: Scratch::default(),
            context: None,
            crc: Crc::new(),
            listed: None,
            set_aside: None,
        }
    }

    /// Hold each frame from here on to the seek table's entries `window`
    /// holds, as a pallet read from a seek table is.
    pub(crate) fn list(&mut self, window: &[u8], checksums: bool) {
        self.listed = Some(Listed::new(window, checksums, self.offset, false));
    }

    /// Hold each frame from here on to the seek table's `entries`, the first
    /// beginning at compressed `at`, as a pass told its file's table does: a
    /// contradiction of an entry's place or lengths sets them aside
    /// ([`Engine::set_aside`]), a frame failing its listed checksum fails.
    pub(crate) fn hold_to(&mut self, at: u64, entries: &[u8], checksums: bool) {
        self.listed = Some(Listed::new(entries, checksums, at, true));
        self.set_aside = None;
    }

    /// Why the entries a pass was held to were set aside, where they were.
    pub(crate) fn set_aside(&self) -> Option<&Error> {
        self.set_aside.as_ref()
    }

    /// Hold the decode to its entries by `check`, where it is held to any:
    /// a pass's contradiction setting them aside, every other failure the
    /// decode's.
    fn hold(&mut self, check: impl FnOnce(&mut Listed) -> Result<()>) -> Result<()> {
        let Some(listed) = &mut self.listed else { return Ok(()) };
        match check(listed) {
            Err(cause @ Error::IndexMismatch { .. }) if listed.sets_aside() => {
                self.listed = None;
                self.set_aside = Some(cause);
                Ok(())
            }
            checked => checked,
        }
    }

    /// Whether every frame the decode was held to has been read.
    pub(crate) fn is_listed_done(&self) -> bool {
        self.listed.as_ref().is_none_or(Listed::is_done)
    }

    /// Refuse a frame read from its header from here on whose window passes
    /// `ceiling`, before its decoder or history is built
    /// ([`Error::WindowCeiling`]).
    pub(crate) fn limit_window(&mut self, ceiling: u64) {
        self.window_ceiling = ceiling;
    }

    /// The compressed offset of the next byte the decode takes.
    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }

    /// The plaintext offset of the next byte handed out.
    pub(crate) fn plaintext(&self) -> u64 {
        self.plaintext
    }

    /// Whether the decode stands where one could begin — between frames, or
    /// at a block header — holding nothing, at [`Engine::offset`].
    pub(crate) fn is_resting(&self) -> bool {
        self.gathered.is_empty()
            && matches!(
                self.state,
                State::Between { .. } | State::Frame { piece: Piece::Header, .. }
            )
    }

    /// Whether the input may end here: between frames.
    pub(crate) fn may_end(&self) -> bool {
        self.gathered.is_empty() && matches!(self.state, State::Between { .. })
    }

    /// The frame being read and its first plaintext offset, `None` between
    /// frames.
    pub(crate) fn frame(&self) -> Option<(Descriptor, u64)> {
        match &self.state {
            State::Frame { frame, .. } => Some((frame.descriptor, frame.plaintext)),
            _ => None,
        }
    }

    /// The state the frame carries across the boundary the decode stands at
    /// or the block it has walked begins at.
    pub(crate) fn entropy(&self) -> Option<&Entropy> {
        match &self.state {
            State::Frame { frame, .. } => Some(&frame.entropy),
            _ => None,
        }
    }

    /// Appends the frame's last plaintext, up to its window, to `out`.
    pub(crate) fn history_to(&self, out: &mut Vec<u8>) {
        self.history.copy_to(out);
    }

    /// How many bytes of history the frame holds.
    pub(crate) fn history_len(&self) -> usize {
        self.history.len()
    }

    /// The CRC-32 of the plaintext decoded since the last cut, the count
    /// started again.
    pub(crate) fn cut(&mut self) -> u32 {
        std::mem::take(&mut self.crc).finalize()
    }

    /// Take what the next piece needs from `input` and act on it, writing
    /// plaintext into `out`.
    pub(crate) fn step(&mut self, input: &[u8], out: &mut [u8]) -> Result<Stepped> {
        let before = (self.offset, self.plaintext, self.gathered.len(), self.phase());
        let mut stepped = match self.state {
            State::Between { since } => self.between_frames(since, input)?,
            State::Skipping { since, left } => self.skip(since, left, input),
            State::Frame { piece: Piece::Header, .. } => self.block_header(input)?,
            State::Frame { piece: Piece::Body { at, header }, .. } => {
                self.body(at, header, input)?
            }
            State::Frame { piece: Piece::Walked { .. } | Piece::Decoding { .. }, .. } => {
                self.decode(out)?
            }
            State::Frame { piece: Piece::Checksum, .. } => self.checksum(input)?,
        };
        stepped.moved = stepped.event.is_some()
            || before != (self.offset, self.plaintext, self.gathered.len(), self.phase());
        Ok(stepped)
    }

    /// Which state and piece the decode is in, for [`Stepped::moved`].
    fn phase(&self) -> u8 {
        match self.state {
            State::Between { .. } => 0,
            State::Skipping { .. } => 1,
            State::Frame { piece: Piece::Header, .. } => 2,
            State::Frame { piece: Piece::Body { .. }, .. } => 3,
            State::Frame { piece: Piece::Walked { .. }, .. } => 4,
            State::Frame { piece: Piece::Decoding { .. }, .. } => 5,
            State::Frame { piece: Piece::Checksum, .. } => 6,
        }
    }

    /// Gather the piece's first `need` bytes, answering whether all are here.
    fn gather(&mut self, input: &[u8], need: usize, stepped: &mut Stepped) -> bool {
        let take = block::gather(&mut self.gathered, &input[stepped.consumed..], need);
        stepped.consumed += take;
        self.offset += take as u64;
        self.gathered.len() >= need
    }

    /// Where the gathered piece began.
    fn piece_start(&self) -> u64 {
        self.offset - self.gathered.len() as u64
    }

    fn between_frames(&mut self, since: u64, input: &[u8]) -> Result<Stepped> {
        let mut stepped = Stepped::default();
        if !self.gather(input, 4, &mut stepped) {
            return Ok(stepped);
        }
        let at = self.piece_start();
        match Magic::of(self.gathered[..4].try_into().expect("four")) {
            None => return Err(Error::NotZstd { offset: at }),
            Some(Magic::Skippable) => {
                if !self.gather(input, 8, &mut stepped) {
                    return Ok(stepped);
                }
                let left = u32::from_le_bytes(self.gathered[4..8].try_into().expect("four"));
                let plaintext = self.plaintext;
                self.hold(|listed| listed.skippable(at, 8 + u64::from(left), plaintext))?;
                self.gathered.clear();
                self.state = if left == 0 {
                    State::Between { since }
                } else {
                    State::Skipping { since, left: u64::from(left) }
                };
                return Ok(stepped);
            }
            Some(Magic::Frame) => {}
        }
        if !self.gather(input, HEADER_FIXED, &mut stepped) {
            return Ok(stepped);
        }
        let len = Descriptor::header_len(self.gathered[4]);
        if !self.gather(input, len, &mut stepped) {
            return Ok(stepped);
        }
        let descriptor = Descriptor::read(&self.gathered, at)?;
        if descriptor.window > self.window_ceiling {
            let (window, ceiling) = (descriptor.window, self.window_ceiling);
            return Err(Error::WindowCeiling { offset: at, window, ceiling });
        }
        let plaintext = self.plaintext;
        self.hold(|listed| listed.frame(at, plaintext))?;
        let context = self.context.take().unwrap_or_else(decoder::context);
        let decoder = Decoder::whole(context, &self.gathered, at)?;
        self.gathered.clear();
        self.history.reset(self.ring_cap(&descriptor));
        let frame = Frame {
            descriptor,
            plaintext: self.plaintext,
            decoder,
            entropy: Entropy::frame_start(),
        };
        self.state = State::Frame { frame: Box::new(frame), piece: Piece::Header };
        stepped.event = Some(Event::Frame { since });
        Ok(stepped)
    }

    fn skip(&mut self, since: u64, left: u64, input: &[u8]) -> Stepped {
        let take = left.min(input.len() as u64);
        self.offset += take;
        self.state = if take == left {
            State::Between { since }
        } else {
            State::Skipping { since, left: left - take }
        };
        Stepped { consumed: take as usize, ..Stepped::default() }
    }

    fn block_header(&mut self, input: &[u8]) -> Result<Stepped> {
        let mut stepped = Stepped::default();
        if !self.gather(input, HEADER_LEN, &mut stepped) {
            return Ok(stepped);
        }
        let at = self.piece_start();
        let header = block::Header::parse(self.gathered[..HEADER_LEN].try_into().expect("three"))
            .ok_or(Error::Block { offset: at, reason: "the reserved block type" })?;
        if header.size() as u64 > BLOCK_SIZE_MAX {
            return Err(Error::Block { offset: at, reason: "a block past 128 KiB" });
        }
        let State::Frame { piece, .. } = &mut self.state else { unreachable!("in a frame") };
        *piece = Piece::Body { at, header };
        Ok(stepped)
    }

    fn body(&mut self, at: u64, header: block::Header, input: &[u8]) -> Result<Stepped> {
        let mut stepped = Stepped::default();
        if !self.gather(input, HEADER_LEN + header.body_len(), &mut stepped) {
            return Ok(stepped);
        }
        let State::Frame { frame, piece } = &mut self.state else { unreachable!("in a frame") };
        let mut next = frame.entropy.clone();
        let walked = walk::walk(header, &self.gathered[HEADER_LEN..], &mut next, &mut self.scratch)
            .map_err(|fault| match fault {
                Fault::Malformed(reason) => Error::Block { offset: at, reason },
                Fault::TooLarge => Error::Restated { offset: at },
            })?;
        *piece = Piece::Walked { at, header, walked, next };
        stepped.event = Some(Event::Block { at, walked, last: header.last() });
        Ok(stepped)
    }

    /// Feeds the walked block to the decoder and hands out its plaintext.
    fn decode(&mut self, out: &mut [u8]) -> Result<Stepped> {
        let State::Frame { frame, piece } = &mut self.state else { unreachable!("in a frame") };
        if let Piece::Walked { at, header, walked, next } = piece {
            frame.entropy = std::mem::take(next);
            *piece =
                Piece::Decoding { at: *at, fed: 0, owed: walked.plaintext, last: header.last() };
        }
        let Piece::Decoding { at, fed, owed, last } = piece else { unreachable!("decoding") };
        let (at, last) = (*at, *last);
        let mut stepped = Stepped::default();
        if *owed > 0 && out.is_empty() {
            return Ok(stepped);
        }
        let (taken, produced) = frame.decoder.feed(&self.gathered[*fed..], out, at)?;
        *fed += taken;
        if produced as u64 > *owed {
            return Err(Error::IndexMismatch {
                plaintext: self.plaintext,
                reason: "a block decodes to more plaintext than its walk read",
            });
        }
        *owed -= produced as u64;
        let plaintext = &out[..produced];
        self.crc.update(plaintext);
        if let Some(listed) = &mut self.listed {
            listed.update(plaintext);
        }
        self.history.push(plaintext);
        self.plaintext += produced as u64;
        stepped.produced = produced;
        if *fed < self.gathered.len() || *owed > 0 {
            if taken == 0 && produced == 0 {
                return Err(Error::IndexMismatch {
                    plaintext: self.plaintext,
                    reason: "a block decodes to less plaintext than its walk read",
                });
            }
            return Ok(stepped);
        }
        self.gathered.clear();
        if !last {
            *piece = Piece::Header;
        } else if frame.descriptor.checksum {
            *piece = Piece::Checksum;
        } else {
            self.end_frame(&[])?;
        }
        Ok(stepped)
    }

    fn checksum(&mut self, input: &[u8]) -> Result<Stepped> {
        let mut stepped = Stepped::default();
        if !self.gather(input, 4, &mut stepped) {
            return Ok(stepped);
        }
        let checksum: [u8; 4] = self.gathered[..4].try_into().expect("four");
        self.gathered.clear();
        self.end_frame(&checksum)?;
        Ok(stepped)
    }

    /// The frame has ended, `checksum` the bytes after its last block: its
    /// stated size compared, and its decoder finished.
    fn end_frame(&mut self, checksum: &[u8]) -> Result<()> {
        let state = std::mem::replace(&mut self.state, State::Between { since: self.offset });
        let State::Frame { frame, .. } = state else { unreachable!("in a frame") };
        let decoded = self.plaintext - frame.plaintext;
        if let Some(stated) = frame.descriptor.content_size
            && stated != decoded
        {
            return Err(Error::ContentSize { offset: self.offset, stated, decoded });
        }
        let (end, plaintext) = (self.offset, self.plaintext);
        self.hold(|listed| listed.frame_ends(end, decoded, plaintext))?;
        if let Some(context) = frame.decoder.finish(checksum, self.offset)? {
            self.context = Some(context);
        }
        Ok(())
    }

    /// The history kept of a frame of `descriptor`: the most a checkpoint
    /// inside it carries, or none.
    fn ring_cap(&self, descriptor: &Descriptor) -> usize {
        if !self.keeps_history {
            return 0;
        }
        usize::try_from(descriptor.window).expect("a window this crate decodes fits memory")
    }
}
