//! The decode under a forward pass and a pallet read: frames, blocks and the
//! skippable frames between them, read in order from bytes the caller feeds,
//! stopping at each place a decode could begin.
//!
//! **A step does one thing**: reads a header, skips, decodes a block, or hands
//! out plaintext a block decoded earlier. A step reading a frame's header or a
//! data block's reports it as an [`Event`], the block's data not yet read, so
//! the caller sees each place a checkpoint could go with the window before it
//! intact. Bytes a piece needs that a call does not supply are gathered
//! across calls; a block whose stored bytes arrive whole is decoded from the
//! caller's input, and into the caller's room where the most the block can
//! decode to fits there — its frame's largest, or a stored block's own
//! length — so the common read copies nothing twice.
//!
//! **Every check the writer left is compared as it is read**: a block's
//! checksum before the block is decoded, a frame's content checksum and
//! stated size at its end mark — the content checksum only where the decode
//! read the frame from its header, XXH32 of a part being no part of the
//! whole's. The CRC-32 of the plaintext since the last [`Engine::cut`] is
//! kept beside, what a pallet's check is.

use std::hash::Hasher as _;

use crc32fast::Hasher as Crc;
use twox_hash::XxHash32;

use crate::error::{Error, Result};
use crate::frame::{Descriptor, HEADER_FIXED, LEGACY_BOUND, Magic, WINDOW_SIZE};

/// A place a decode could begin, reported as the step reading it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    /// A frame's header was read. A decode of the frame begins at `since`,
    /// where the skippable frames before it, if any, began.
    Frame { since: u64 },
    /// A data block's header at `at` was read, its data not yet.
    Block { at: u64 },
}

impl Event {
    /// The compressed offset a decode beginning at this place begins at.
    pub(crate) fn offset(self) -> u64 {
        match self {
            Event::Frame { since } => since,
            Event::Block { at } => at,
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
    Frame { frame: Frame, piece: Piece },
}

struct Frame {
    descriptor: Descriptor,
    /// The frame's first plaintext offset.
    plaintext: u64,
    /// The XXH32 of the frame's plaintext so far, where the decode read the
    /// frame from its header and the header asks for one.
    content: Option<XxHash32>,
}

enum Piece {
    /// The next block's header, or the end mark.
    Header,
    /// A data block's stored bytes and checksum, after its header at `at`.
    Data { at: u64, len: u32, compressed: bool },
    /// Decoded plaintext not yet handed out.
    Draining,
    /// The content checksum after the end mark at `at`.
    ContentChecksum { at: u64 },
}

/// One decode, from a place a decode can begin.
pub(crate) struct Engine {
    /// The compressed offset of the next byte taken from the input.
    offset: u64,
    /// The plaintext offset of the next byte handed out.
    plaintext: u64,
    state: State,
    /// The bytes of a piece gathered across calls; taken from the input, so
    /// counted in `offset`. Inside a frame, its capacity is its descriptor's
    /// [`Descriptor::gathered_max`].
    gathered: Vec<u8>,
    /// A block's plaintext, `decoded[handed..]` not yet handed out. Inside a
    /// frame, its capacity is its descriptor's `block_max`.
    decoded: Vec<u8>,
    handed: usize,
    /// The frame's last plaintext, up to 64 KiB, where its blocks are linked.
    history: Vec<u8>,
    crc: Crc,
}

impl Engine {
    /// A decode between frames at compressed `offset`, plaintext `plaintext`.
    pub(crate) fn between(offset: u64, plaintext: u64) -> Engine {
        Engine::new(offset, plaintext, State::Between { since: offset })
    }

    /// A decode at the block header at compressed `offset` of a frame
    /// `descriptor` describes, whose plaintext began at `frame_plaintext`,
    /// `window` the plaintext before the block.
    pub(crate) fn in_frame(
        offset: u64,
        plaintext: u64,
        descriptor: Descriptor,
        frame_plaintext: u64,
        window: &[u8],
    ) -> Engine {
        let frame = Frame { descriptor, plaintext: frame_plaintext, content: None };
        let mut engine =
            Engine::new(offset, plaintext, State::Frame { frame, piece: Piece::Header });
        engine.history.extend_from_slice(window);
        engine.fit(&descriptor);
        engine
    }

    fn new(offset: u64, plaintext: u64, state: State) -> Engine {
        Engine {
            offset,
            plaintext,
            state,
            gathered: Vec::new(),
            decoded: Vec::new(),
            handed: 0,
            history: Vec::with_capacity(WINDOW_SIZE),
            crc: Crc::new(),
        }
    }

    /// Size the gathered piece and the plaintext to the two terms
    /// `descriptor`'s [`Descriptor::decoder_bytes`] counts for them, where a
    /// frame begins, so neither grows inside it: grown by its writes, either
    /// would reach twice its term. Both are empty here.
    fn fit(&mut self, descriptor: &Descriptor) {
        fit(&mut self.gathered, descriptor.gathered_max());
        fit(&mut self.decoded, descriptor.block_max as usize);
    }

    /// The compressed offset of the next byte the decode takes.
    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }

    /// The plaintext offset of the next byte handed out.
    pub(crate) fn plaintext(&self) -> u64 {
        self.plaintext
    }

    /// Plaintext decoded and not yet handed out.
    pub(crate) fn pending(&self) -> usize {
        match self.state {
            State::Frame { piece: Piece::Draining, .. } => self.decoded.len() - self.handed,
            _ => 0,
        }
    }

    /// Whether the decode stands where one could begin — between frames, or
    /// at a block header — or at an end mark, holding nothing, at [`Engine::offset`].
    pub(crate) fn is_resting(&self) -> bool {
        self.gathered.is_empty()
            && matches!(
                self.state,
                State::Between { .. } | State::Frame { piece: Piece::Header, .. }
            )
    }

    /// Whether the input may end here: between frames, or at a legacy
    /// frame's block header, which nothing but the file's end or the next
    /// frame's magic closes.
    pub(crate) fn may_end(&self) -> bool {
        self.gathered.is_empty()
            && match &self.state {
                State::Between { .. } => true,
                State::Frame { frame, piece: Piece::Header } => frame.descriptor.legacy,
                _ => false,
            }
    }

    /// The frame being read and its first plaintext offset, `None` between
    /// frames.
    pub(crate) fn frame(&self) -> Option<(Descriptor, u64)> {
        match &self.state {
            State::Frame { frame, .. } => Some((frame.descriptor, frame.plaintext)),
            _ => None,
        }
    }

    /// The plaintext a block decoded next may reach into: the frame's last
    /// 64 KiB where its blocks are linked, none otherwise; between frames,
    /// the last frame's until the next header clears it.
    pub(crate) fn window(&self) -> &[u8] {
        &self.history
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
            State::Frame { piece: Piece::Data { at, len, compressed }, .. } => {
                self.block(at, len, compressed, input, out)?
            }
            State::Frame { piece: Piece::Draining, .. } => self.drain(out),
            State::Frame { piece: Piece::ContentChecksum { at }, .. } => {
                self.content_checksum(at, input)?
            }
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
            State::Frame { piece: Piece::Data { .. }, .. } => 3,
            State::Frame { piece: Piece::Draining, .. } => 4,
            State::Frame { piece: Piece::ContentChecksum { .. }, .. } => 5,
        }
    }

    /// Gather the piece's first `need` bytes, answering whether all are here.
    fn gather(&mut self, input: &[u8], need: usize, stepped: &mut Stepped) -> bool {
        let have = self.gathered.len();
        if have < need {
            let take = (need - have).min(input.len() - stepped.consumed);
            self.gathered.extend_from_slice(&input[stepped.consumed..stepped.consumed + take]);
            stepped.consumed += take;
            self.offset += take as u64;
        }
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
        let magic: [u8; 4] = self.gathered[..4].try_into().expect("four");
        let descriptor = match Magic::of(magic) {
            None => return Err(Error::NotLz4 { offset: at }),
            Some(Magic::Skippable) => {
                if !self.gather(input, 8, &mut stepped) {
                    return Ok(stepped);
                }
                let left = u32::from_le_bytes(self.gathered[4..8].try_into().expect("four"));
                self.gathered.clear();
                self.state = State::Skipping { since, left: u64::from(left) };
                if left == 0 {
                    self.state = State::Between { since };
                }
                return Ok(stepped);
            }
            Some(Magic::Legacy) => Descriptor::LEGACY,
            Some(Magic::Frame) => {
                if !self.gather(input, HEADER_FIXED, &mut stepped) {
                    return Ok(stepped);
                }
                let len = Descriptor::header_len(self.gathered[4]);
                if !self.gather(input, len, &mut stepped) {
                    return Ok(stepped);
                }
                Descriptor::read(&self.gathered, at)?
            }
        };
        self.gathered.clear();
        self.decoded.clear();
        self.history.clear();
        self.fit(&descriptor);
        let content = descriptor.content_checksum.then(|| XxHash32::with_seed(0));
        let frame = Frame { descriptor, plaintext: self.plaintext, content };
        self.state = State::Frame { frame, piece: Piece::Header };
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
        if !self.gather(input, 4, &mut stepped) {
            return Ok(stepped);
        }
        let at = self.piece_start();
        let raw = u32::from_le_bytes(self.gathered[..4].try_into().expect("four"));
        let State::Frame { frame, piece } = &mut self.state else { unreachable!("in a frame") };
        let descriptor = frame.descriptor;
        if descriptor.legacy {
            // A length no legacy block can have is the next frame's magic,
            // left gathered for the read between frames.
            if raw > LEGACY_BOUND {
                self.state = State::Between { since: at };
                return Ok(stepped);
            }
            if raw == 0 {
                return Err(Error::Block { offset: at, message: "an empty legacy block".into() });
            }
            self.gathered.clear();
            *piece = Piece::Data { at, len: raw, compressed: true };
            stepped.event = Some(Event::Block { at });
            return Ok(stepped);
        }
        self.gathered.clear();
        if raw == 0 {
            let decoded = self.plaintext - frame.plaintext;
            if let Some(stated) = descriptor.content_size
                && stated != decoded
            {
                return Err(Error::ContentSize { offset: at, stated, decoded });
            }
            if descriptor.content_checksum {
                *piece = Piece::ContentChecksum { at: self.offset };
            } else {
                self.state = State::Between { since: self.offset };
            }
            return Ok(stepped);
        }
        let len = raw & 0x7FFF_FFFF;
        if len > descriptor.block_max {
            return Err(Error::Block {
                offset: at,
                message: format!(
                    "{len} stored bytes in a frame of blocks of at most {}",
                    descriptor.block_max
                ),
            });
        }
        *piece = Piece::Data { at, len, compressed: raw & 0x8000_0000 == 0 };
        stepped.event = Some(Event::Block { at });
        Ok(stepped)
    }

    fn block(
        &mut self,
        at: u64,
        len: u32,
        compressed: bool,
        input: &[u8],
        out: &mut [u8],
    ) -> Result<Stepped> {
        let State::Frame { frame, .. } = &self.state else { unreachable!("in a frame") };
        let descriptor = frame.descriptor;
        let len = len as usize;
        let need = len + if descriptor.block_checksums { 4 } else { 0 };
        let mut stepped = Stepped::default();
        // Whole in the input: read from there, gathering nothing.
        let stored: &[u8] = if self.gathered.is_empty() && input.len() >= need {
            stepped.consumed = need;
            self.offset += need as u64;
            &input[..need]
        } else {
            if !self.gather(input, need, &mut stepped) {
                return Ok(stepped);
            }
            &self.gathered
        };
        let (data, checksum) = stored.split_at(len);
        if descriptor.block_checksums {
            let stored = u32::from_le_bytes(checksum.try_into().expect("four"));
            let computed = XxHash32::oneshot(0, data);
            if stored != computed {
                return Err(Error::BlockCheck { offset: at, stored, computed });
            }
        }
        let room = if compressed { descriptor.block_max as usize } else { len };
        let dict: &[u8] = if descriptor.linked { &self.history } else { &[] };
        // A block whose room passes what is left of `out`, as a parcel's last
        // nearly always does, is decoded into the engine's own buffer and
        // copied out: a block's copy a parcel, which no figure prices.
        let direct = out.len() >= room;
        let target = if direct {
            &mut out[..room]
        } else {
            self.decoded.resize(room, 0);
            &mut self.decoded[..]
        };
        let n = if compressed {
            lz4_flex::block::decompress_into_with_dict(data, target, dict)
                .map_err(|e| Error::Block { offset: at, message: e.to_string() })?
        } else {
            target[..len].copy_from_slice(data);
            len
        };
        let plaintext = &target[..n];
        self.crc.update(plaintext);
        let State::Frame { frame, piece } = &mut self.state else { unreachable!("in a frame") };
        if let Some(content) = &mut frame.content {
            content.write(plaintext);
        }
        if descriptor.linked {
            remember(&mut self.history, plaintext);
        }
        if direct {
            stepped.produced = n;
            self.plaintext += n as u64;
            *piece = Piece::Header;
        } else {
            self.decoded.truncate(n);
            self.handed = 0;
            *piece = if n == 0 { Piece::Header } else { Piece::Draining };
        }
        self.gathered.clear();
        Ok(stepped)
    }

    fn drain(&mut self, out: &mut [u8]) -> Stepped {
        let n = out.len().min(self.decoded.len() - self.handed);
        out[..n].copy_from_slice(&self.decoded[self.handed..self.handed + n]);
        self.handed += n;
        self.plaintext += n as u64;
        if self.handed == self.decoded.len()
            && let State::Frame { piece, .. } = &mut self.state
        {
            *piece = Piece::Header;
        }
        Stepped { produced: n, ..Stepped::default() }
    }

    fn content_checksum(&mut self, at: u64, input: &[u8]) -> Result<Stepped> {
        let mut stepped = Stepped::default();
        if !self.gather(input, 4, &mut stepped) {
            return Ok(stepped);
        }
        let stored = u32::from_le_bytes(self.gathered[..4].try_into().expect("four"));
        self.gathered.clear();
        let State::Frame { frame, .. } = &mut self.state else { unreachable!("in a frame") };
        if let Some(content) = frame.content.take() {
            let computed = content.finish_32();
            if stored != computed {
                return Err(Error::ContentCheck { offset: at, stored, computed });
            }
        }
        self.state = State::Between { since: self.offset };
        Ok(stepped)
    }
}

/// Give `buffer`, empty, a capacity of `len`, reallocating only where it
/// has another.
fn fit(buffer: &mut Vec<u8>, len: usize) {
    debug_assert!(buffer.is_empty());
    if buffer.capacity() != len {
        *buffer = Vec::with_capacity(len);
    }
}

/// Keep the last 64 KiB of `history` followed by `plaintext`.
fn remember(history: &mut Vec<u8>, plaintext: &[u8]) {
    if plaintext.len() >= WINDOW_SIZE {
        history.clear();
        history.extend_from_slice(&plaintext[plaintext.len() - WINDOW_SIZE..]);
        return;
    }
    let over = (history.len() + plaintext.len()).saturating_sub(WINDOW_SIZE);
    history.drain(..over);
    history.extend_from_slice(plaintext);
}

#[cfg(test)]
mod tests;
