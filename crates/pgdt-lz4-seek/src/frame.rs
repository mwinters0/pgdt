//! The framing: the magic numbers a file's frames begin with, and what a
//! frame's header states about the blocks after it.
//!
//! **Three kinds of frame.** An lz4 frame is a header, data blocks each
//! behind a four-byte header stating its stored length, an end mark, and a
//! content checksum where the header asks for one. A **legacy** frame (`lz4
//! -l`) is its magic and then blocks alone, each compressed, each holding
//! 8 MiB of plaintext but the last, independent of one another, with no
//! header, checksum or end mark: it ends at the file's end or where a block's
//! stated length is too large for one, those four bytes being the next
//! frame's magic. A **skippable** frame is a magic, a length and that many
//! bytes nobody decodes.
//!
//! **What a decode across a block boundary needs** is the descriptor, where
//! its frame's plaintext began, and, in a frame whose blocks are linked, the
//! 64 KiB of plaintext before it: the format has no entropy state.

use std::ops::RangeInclusive;

use crate::error::{Error, Result};

/// The magic an lz4 frame begins with, little-endian in the file.
pub const FRAME_MAGIC: u32 = 0x184D_2204;

/// The magic a legacy frame begins with.
pub const LEGACY_MAGIC: u32 = 0x184C_2102;

/// The magics a skippable frame begins with; zstd skips the same range.
pub const SKIPPABLE_MAGIC: RangeInclusive<u32> = 0x184D_2A50..=0x184D_2A5F;

/// The plaintext of each legacy block but the last.
pub const LEGACY_BLOCK: u32 = 8 << 20;

/// The largest stored legacy block, `LZ4_COMPRESSBOUND` of
/// [`LEGACY_BLOCK`]: a stated length past it is the next frame's magic.
pub(crate) const LEGACY_BOUND: u32 = LEGACY_BLOCK + LEGACY_BLOCK / 255 + 16;

/// The history a linked block may reach into.
pub const WINDOW_SIZE: usize = 64 * 1024;

/// The longest frame header: magic, descriptor, content size, dictionary ID
/// and header checksum.
pub const HEADER_MAX: usize = 19;

/// The bytes before the variable part of a header: magic and descriptor.
pub(crate) const HEADER_FIXED: usize = 6;

const FLG_VERSION: u8 = 0b1100_0000;
const FLG_VERSION_01: u8 = 0b0100_0000;
const FLG_INDEPENDENT: u8 = 0b0010_0000;
const FLG_BLOCK_CHECKSUMS: u8 = 0b0001_0000;
const FLG_CONTENT_SIZE: u8 = 0b0000_1000;
const FLG_CONTENT_CHECKSUM: u8 = 0b0000_0100;
const FLG_RESERVED: u8 = 0b0000_0010;
const FLG_DICTIONARY: u8 = 0b0000_0001;
const BD_RESERVED: u8 = 0b1000_1111;

/// What the four bytes a frame begins with say it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Magic {
    /// An lz4 frame.
    Frame,
    /// A legacy frame.
    Legacy,
    /// A skippable frame, its length in the four bytes after.
    Skippable,
}

impl Magic {
    /// The kind of frame `bytes` begin, `None` for anything else.
    pub fn of(bytes: [u8; 4]) -> Option<Magic> {
        match u32::from_le_bytes(bytes) {
            FRAME_MAGIC => Some(Magic::Frame),
            LEGACY_MAGIC => Some(Magic::Legacy),
            m if SKIPPABLE_MAGIC.contains(&m) => Some(Magic::Skippable),
            _ => None,
        }
    }
}

/// What a frame's header says about its blocks: everything a decode resumed
/// inside the frame needs besides the window and where the frame's plaintext
/// began.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Descriptor {
    /// A legacy frame: no header, end mark or checksum, and blocks of
    /// [`LEGACY_BLOCK`].
    pub legacy: bool,
    /// Each block may reach into the 64 KiB of plaintext before it.
    pub linked: bool,
    /// Each block is followed by the XXH32 of its stored bytes.
    pub block_checksums: bool,
    /// The end mark is followed by the XXH32 of the frame's plaintext.
    pub content_checksum: bool,
    /// The most plaintext a block holds.
    pub block_max: u32,
    /// The frame's plaintext length, where its header states one.
    pub content_size: Option<u64>,
}

impl Descriptor {
    /// A legacy frame's.
    pub const LEGACY: Descriptor = Descriptor {
        legacy: true,
        linked: false,
        block_checksums: false,
        content_checksum: false,
        block_max: LEGACY_BLOCK,
        content_size: None,
    };

    /// The length of the header whose descriptor byte is `flg`, magic to
    /// header checksum.
    pub fn header_len(flg: u8) -> usize {
        let mut len = HEADER_FIXED + 1;
        if flg & FLG_CONTENT_SIZE != 0 {
            len += 8;
        }
        if flg & FLG_DICTIONARY != 0 {
            len += 4;
        }
        len
    }

    /// Read the header of the lz4 frame at compressed `offset`, `header`
    /// holding it from its magic on (more after it is ignored).
    ///
    /// # Errors
    ///
    /// [`Error::NotLz4`] where `header` does not begin with an lz4 frame's
    /// magic; [`Error::Truncated`] where it ends inside the header;
    /// [`Error::Header`] for another version, a reserved bit, an unnamed
    /// block size or a checksum that does not match; [`Error::Dictionary`]
    /// where it names a dictionary.
    pub fn read(header: &[u8], offset: u64) -> Result<Descriptor> {
        let truncated = Error::Truncated { offset: offset + header.len() as u64 };
        let magic: [u8; 4] = header.get(..4).ok_or(truncated.clone())?.try_into().expect("four");
        if u32::from_le_bytes(magic) != FRAME_MAGIC {
            return Err(Error::NotLz4 { offset });
        }
        let (flg, bd) = match header.get(4..HEADER_FIXED) {
            Some(&[flg, bd]) => (flg, bd),
            _ => return Err(truncated),
        };
        let len = Descriptor::header_len(flg);
        let header = header.get(..len).ok_or(truncated)?;
        let invalid = |reason| Error::Header { offset, reason };
        if flg & FLG_VERSION != FLG_VERSION_01 {
            return Err(invalid("a version other than 01"));
        }
        if flg & FLG_RESERVED != 0 || bd & BD_RESERVED != 0 {
            return Err(invalid("a reserved bit is set"));
        }
        let block_max = match bd >> 4 {
            4 => 64 << 10,
            5 => 256 << 10,
            6 => 1 << 20,
            7 => 4 << 20,
            _ => return Err(invalid("a block size the format does not name")),
        };
        let stored = header[len - 1];
        let computed = (twox_hash::XxHash32::oneshot(0, &header[4..len - 1]) >> 8) as u8;
        if stored != computed {
            return Err(invalid("the header checksum does not match"));
        }
        let mut rest = &header[HEADER_FIXED..len - 1];
        let mut content_size = None;
        if flg & FLG_CONTENT_SIZE != 0 {
            content_size = Some(u64::from_le_bytes(rest[..8].try_into().expect("eight")));
            rest = &rest[8..];
        }
        if flg & FLG_DICTIONARY != 0 {
            let id = u32::from_le_bytes(rest[..4].try_into().expect("four"));
            return Err(Error::Dictionary { offset, id });
        }
        Ok(Descriptor {
            legacy: false,
            linked: flg & FLG_INDEPENDENT == 0,
            block_checksums: flg & FLG_BLOCK_CHECKSUMS != 0,
            content_checksum: flg & FLG_CONTENT_CHECKSUM != 0,
            block_max,
            content_size,
        })
    }

    /// Whether this is a descriptor some frame's header can state.
    pub(crate) fn is_valid(&self) -> bool {
        if self.legacy {
            return *self == Descriptor::LEGACY;
        }
        matches!(self.block_max, 0x1_0000 | 0x4_0000 | 0x10_0000 | 0x40_0000)
    }

    /// The longest block this frame stores, its checksum excluded.
    pub(crate) fn stored_max(&self) -> u32 {
        if self.legacy { LEGACY_BOUND } else { self.block_max }
    }

    /// What one decode holds while it reads a frame of this descriptor: a
    /// block's stored bytes gathered across calls, its plaintext awaiting
    /// room, and the window.
    ///
    /// Deficiency register: `deficiency: KD225` — the sum is of lengths, and
    /// the two buffers grow: the gathered block by `extend_from_slice` a call's
    /// piece at a time, the plaintext by `resize` to each block's room, both
    /// kept for the decode's life, so either's capacity reaches up to twice
    /// its term (a checksummed 4 MiB block gathered in 64 KiB pieces holds
    /// 8 MiB). **(b) owned by P18**, 18.7.7's `zstd-resident` reading an lz4
    /// unit decode against its charge.
    pub fn decoder_bytes(&self) -> u64 {
        u64::from(self.stored_max()) + 4 + u64::from(self.block_max) + WINDOW_SIZE as u64
    }
}

/// What one decode holds at most, whatever frames it reads: a legacy
/// frame's [`Descriptor::decoder_bytes`].
pub const DECODER_BYTES_MAX: u64 =
    LEGACY_BOUND as u64 + 4 + LEGACY_BLOCK as u64 + WINDOW_SIZE as u64;

#[cfg(test)]
mod tests;
