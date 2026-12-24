//! The framing: the magics a file's frames begin with, what a frame's header
//! states, and the header a resume opens with.
//!
//! **Two kinds of frame.** A zstd frame is a header, blocks each behind a
//! three-byte header stating its stored length, an RLE block's its
//! plaintext's, and a content checksum
//! where the header asks for one. A skippable frame is a magic, a length and
//! that many bytes nobody decodes; the seekable format's seek table is one.
//!
//! **A resume opens with a header of its own**: libzstd decodes only from a
//! frame's start, so the blocks after a checkpoint are fed to it behind a
//! header declaring nothing else but a window: the original frame's, or the
//! least a header declares at or above it (`Descriptor::resume_window`).

use std::ops::RangeInclusive;

use crate::block::HEADER_LEN;
use crate::carried::ENTROPY_MAX;
use crate::error::{Error, Result};

/// The magic a zstd frame begins with, little-endian in the file.
pub const FRAME_MAGIC: u32 = 0xFD2F_B528;
pub(crate) const MAGIC: u32 = FRAME_MAGIC;

/// The magics a skippable frame begins with; lz4 skips the same range.
pub const SKIPPABLE_MAGIC: RangeInclusive<u32> = 0x184D_2A50..=0x184D_2A5F;

/// The longest frame header: magic, descriptor, window descriptor, a
/// four-byte dictionary ID and an eight-byte content size.
pub const HEADER_MAX: usize = 18;

/// The bytes a header's length is read from: magic and descriptor.
pub(crate) const HEADER_FIXED: usize = 5;

/// The largest window this crate decodes: libzstd's on a 64-bit target, and
/// the only fixed bound on one, a pass refusing a narrower window only past the
/// ceiling it is given (`Forward::limit_window`) (`docs/design/decisions.md`, "D288").
pub const WINDOW_MAX: u64 = 1 << WINDOW_LOG_MAX;

/// The smallest window a resume declares, what a descriptor's least
/// exponent states: a frame stating a smaller one, by its content size, is
/// resumed as though it declared this.
pub(crate) const WINDOW_MIN: u64 = 1 << WINDOW_LOG_MIN;

const FHD_RESERVED: u8 = 0b0000_1000;
const FHD_CHECKSUM: u8 = 0b0000_0100;
const FHD_SINGLE_SEGMENT: u8 = 0b0010_0000;

/// What the four bytes a frame begins with say it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Magic {
    /// A zstd frame.
    Frame,
    /// A skippable frame, its length in the four bytes after.
    Skippable,
}

impl Magic {
    /// The kind of frame `bytes` begin, `None` for anything else.
    pub fn of(bytes: [u8; 4]) -> Option<Magic> {
        match u32::from_le_bytes(bytes) {
            FRAME_MAGIC => Some(Magic::Frame),
            m if SKIPPABLE_MAGIC.contains(&m) => Some(Magic::Skippable),
            _ => None,
        }
    }
}

/// What a zstd frame's header states about the blocks after it (RFC 8878,
/// §3.1.1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Descriptor {
    /// The window, in bytes: what a block's matches may reach back into,
    /// and what a decode holds. A single-segment frame's is its content size.
    pub window: u64,
    /// The plaintext's length, where the header states it.
    pub content_size: Option<u64>,
    /// Whether a content checksum follows the last block.
    pub checksum: bool,
}

impl Descriptor {
    /// The length of a header whose frame header descriptor byte is
    /// `descriptor`.
    pub(crate) fn header_len(descriptor: u8) -> usize {
        let single_segment = descriptor & FHD_SINGLE_SEGMENT != 0;
        let id = [0, 1, 2, 4][usize::from(descriptor & 3)];
        let size = match descriptor >> 6 {
            0 => usize::from(single_segment),
            flag => 1 << flag,
        };
        HEADER_FIXED + usize::from(!single_segment) + id + size
    }

    /// The descriptor of the frame header `bytes` hold whole, the frame at
    /// compressed `offset`.
    ///
    /// # Errors
    ///
    /// [`Error::Truncated`] where `bytes` end inside the header;
    /// [`Error::Header`] for a header that is not zstd's or that declares a
    /// window past [`WINDOW_MAX`]; [`Error::Dictionary`] for one naming a
    /// dictionary, which nothing supplies.
    pub fn read(bytes: &[u8], offset: u64) -> Result<Descriptor> {
        let header = |reason| Error::Header { offset, reason };
        let truncated = Error::Truncated { offset: offset + bytes.len() as u64 };
        let magic: [u8; 4] = bytes.get(..4).ok_or(truncated.clone())?.try_into().expect("four");
        if u32::from_le_bytes(magic) != FRAME_MAGIC {
            return Err(header("not a zstd frame's magic"));
        }
        let &fhd = bytes.get(4).ok_or(truncated.clone())?;
        let len = Descriptor::header_len(fhd);
        if bytes.len() < len {
            return Err(truncated);
        }
        if fhd & FHD_RESERVED != 0 {
            return Err(header("the reserved bit is set"));
        }
        let single_segment = fhd & FHD_SINGLE_SEGMENT != 0;
        let mut at = HEADER_FIXED;
        let window = if single_segment {
            None
        } else {
            let descriptor = bytes[at];
            at += 1;
            let log = WINDOW_LOG_MIN + u32::from(descriptor >> 3);
            let base = 1u64 << log;
            Some(base + base / 8 * u64::from(descriptor & 7))
        };
        let le = |field: &[u8]| field.iter().rev().fold(0u64, |word, &b| word << 8 | u64::from(b));
        let id_len = [0, 1, 2, 4][usize::from(fhd & 3)];
        let id = le(&bytes[at..at + id_len]) as u32;
        at += id_len;
        if id != 0 {
            return Err(Error::Dictionary { offset, id });
        }
        let content_size = match len - at {
            0 => None,
            2 => Some(le(&bytes[at..len]) + 256),
            _ => Some(le(&bytes[at..len])),
        };
        let window = match (window, content_size) {
            (Some(window), _) => window,
            (None, Some(size)) => size,
            (None, None) => unreachable!("a single-segment header states its size"),
        };
        if window > WINDOW_MAX {
            return Err(header("a window past the largest libzstd decodes"));
        }
        Ok(Descriptor { window, content_size, checksum: fhd & FHD_CHECKSUM != 0 })
    }

    /// The window a resume inside this frame declares: its own, or the least
    /// a descriptor states where its content size is smaller.
    pub(crate) fn resume_window(&self) -> u64 {
        self.window.max(WINDOW_MIN)
    }

    /// Whether some header states this descriptor: a window a window
    /// descriptor states, or a single segment's, its content size.
    pub(crate) fn is_valid(&self) -> bool {
        let declarable = (WINDOW_LOG_MIN..=WINDOW_LOG_MAX).any(|log| {
            let base = 1u64 << log;
            (0..8).any(|mantissa| base + base / 8 * mantissa == self.window)
        });
        self.window <= WINDOW_MAX && (declarable || self.content_size == Some(self.window))
    }
}

/// How many of a file's first frame's declared windows a pass's checkpoint
/// spacing is at least, the caller's being the larger where it is
/// ([`spacing`]; `docs/design/decisions.md`, "D286").
pub const WINDOWS_A_PALLET: u64 = 12;

/// The two plaintext spacings a pass places at: a parcel start at the first
/// place a decode can begin at or after each multiple of `parcel`, and a
/// checkpoint, where its caller keeps one, at the first such place at or after
/// each multiple of `checkpoint` (`docs/design/decisions.md`, "D286").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Spacing {
    /// Where a parcel ends: what a reader holds decoded.
    pub parcel: std::num::NonZeroU64,
    /// Where a checkpoint is owed: where a decode may begin.
    pub checkpoint: std::num::NonZeroU64,
}

impl Spacing {
    /// One spacing for both: every place a checkpoint, as every codec but
    /// zstd places them, a seek table's frames coalesced at it too.
    pub const fn uniform(spacing: std::num::NonZeroU64) -> Spacing {
        Spacing { parcel: spacing, checkpoint: spacing }
    }
}

/// The spacings a pass over a file whose first frame declares `window` places
/// at: parcels at `base`, and checkpoints at `base` or [`WINDOWS_A_PALLET`]
/// windows where that is larger.
pub fn spacing(base: std::num::NonZeroU64, window: u64) -> Spacing {
    let windows = std::num::NonZeroU64::new(window.saturating_mul(WINDOWS_A_PALLET));
    Spacing { parcel: base, checkpoint: base.max(windows.unwrap_or(base)) }
}

/// The first multiple of `spacing` past `plaintext`: where the next
/// checkpoint, or parcel start, is owed after one placed there.
pub(crate) fn mark_after(plaintext: u64, spacing: std::num::NonZeroU64) -> u64 {
    (plaintext / spacing.get() + 1) * spacing.get()
}

/// The most a checkpoint's window holds inside a frame declaring `window`:
/// the entropy's longest encoding, then the history, up to the window.
pub fn window_bytes(window: u64) -> u64 {
    window.saturating_add(ENTROPY_MAX as u64)
}

/// What libzstd's decompression context holds besides the buffers its
/// window sizes, rounded up: its entropy tables and literal buffer, which
/// `the_context_holds_no_more_than_its_charge` reads off a live one.
pub(crate) const CONTEXT_BYTES: u64 = 256 * 1024;

/// The most one decode inside a frame declaring `window` holds besides the
/// plaintext it hands out and the window its caller hands it, so what a
/// caller charges it before the frame is read
/// (`docs/design/decisions.md`, "D287"):
///
/// - a forward pass, libzstd's context and its buffer of the window and two
///   blocks, the block gathered for the walk, the history ring and the
///   window a checkpoint hands out;
/// - a pallet decode at a block checkpoint, the context and its buffer, the
///   block gathered, and libzstd's copy of the dictionary built from the
///   checkpoint's window, that dictionary dropped once loaded; at a
///   checkpoint holding an RLE table, the block also gathered by the
///   resume's watch until one settles the table, and the block restated
///   from it, its buffer kept until the decode ends ([`crate::Resume`]);
/// - a pass resumed inside a frame, both, libzstd's copy held until the
///   frame ends.
///
/// It counts three windows and the context, this side's three blocks, each
/// held at its own length (`block::gather`), the entropy two checkpoints
/// carry, and libzstd's two blocks and the room it copies past each. **libzstd's input buffer, a block more, is
/// not counted**, nor a buffer's capacity past its window: a decode is
/// charged what it writes (`docs/design/decisions.md`, "D287";
/// `docs/design/runtime-invariants.md`, "RT36").
///
/// **A pass resumed inside a frame holds four windows until the frame ends,
/// inside its charge**: libzstd's copy stands in place of the window its
/// caller reads, which [`window_bytes`] bills beside this. The caller's
/// window is a local of the call that resumes the decode (in `pgdt_io`, the
/// zstd pass's `resumed` and `begin_behind`), dropped as it returns, before
/// any feed decodes into the buffer or the window handed out. No test reads
/// that order; `zstd-resident`'s resumed pass is the reading of both, its
/// frontier resumed at checkpoint 2 or later and its scan, restarted in pallet
/// 0, crossing that pallet's end into pallet 1, whose decode begins inside the
/// frame behind it. Its introspection twin refuses a sitting whose scan
/// crosses no pallet end there.
pub fn decoder_bytes(window: u64) -> u64 {
    window
        .saturating_mul(3)
        .saturating_add(3 * BLOCK_HELD)
        .saturating_add(LIBZSTD_PAST_WINDOW)
        .saturating_add(2 * ENTROPY_MAX as u64)
        .saturating_add(CONTEXT_BYTES)
}

/// The most a block held whole on this side holds: its header and the
/// largest body.
const BLOCK_HELD: u64 = BLOCK_SIZE_MAX + HEADER_LEN as u64;

/// What libzstd's buffer holds past the window: two blocks and
/// `WILDCOPY_OVERLENGTH`, 32 bytes, past each
/// (`ZSTD_decodingBufferSize_internal`, `docs/design/runtime-invariants.md`,
/// "RT36").
const LIBZSTD_PAST_WINDOW: u64 = 2 * BLOCK_SIZE_MAX + 2 * 32;

/// The largest block the format admits, whatever the window.
pub(crate) const BLOCK_SIZE_MAX: u64 = 128 * 1024;

/// The largest window log libzstd decodes on a 64-bit target
/// (`ZSTD_WINDOWLOG_MAX_64`).
pub(crate) const WINDOW_LOG_MAX: u32 = 31;

/// The smallest window log a descriptor states.
const WINDOW_LOG_MIN: u32 = 10;

/// A header declaring the smallest window a descriptor states that holds
/// `window` bytes: no content size, no checksum, no dictionary ID, not a
/// single segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) bytes: [u8; 6],
    /// The window the header declares, in bytes.
    pub(crate) window: u64,
    /// Its log, rounded up.
    pub(crate) window_log: u32,
}

impl Header {
    pub(crate) fn declaring(window: u64) -> Result<Header> {
        for exponent in 0..=WINDOW_LOG_MAX - WINDOW_LOG_MIN {
            let window_log = WINDOW_LOG_MIN + exponent;
            let base = 1u64 << window_log;
            for mantissa in 0..8u64 {
                let declared = base + base / 8 * mantissa;
                let declared_log = if mantissa == 0 { window_log } else { window_log + 1 };
                if declared >= window && window > 0 && declared_log <= WINDOW_LOG_MAX {
                    let mut bytes = [0u8; 6];
                    bytes[..4].copy_from_slice(&MAGIC.to_le_bytes());
                    bytes[5] = (exponent << 3) as u8 | mantissa as u8;
                    return Ok(Header { bytes, window: declared, window_log: declared_log });
                }
            }
        }
        Err(Error::Window { size: window })
    }

    /// The largest block a frame with this header holds.
    pub(crate) fn block_max(&self) -> usize {
        self.window.min(BLOCK_SIZE_MAX) as usize
    }
}

#[cfg(test)]
mod tests;
