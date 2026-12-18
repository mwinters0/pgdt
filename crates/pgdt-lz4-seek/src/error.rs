//! What a decode or an index refuses, each failure in the file carrying the
//! offset — compressed or plaintext, as its field says — that it names.

use std::fmt;

/// This crate's result.
pub type Result<T> = std::result::Result<T, Error>;

/// Every refusal this crate makes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The bytes at `offset`, where a frame must begin, are no lz4 frame's
    /// magic: at offset zero the file is not lz4, past it the file carries
    /// something after its last frame or its leading skippable frames.
    NotLz4 {
        /// Compressed offset.
        offset: u64,
    },
    /// The frame header at `offset` is lz4's and cannot be read: another
    /// version, a reserved bit set, a block size the format does not name, or
    /// a header checksum that does not match.
    Header {
        /// Compressed offset of the frame.
        offset: u64,
        /// What is wrong with it.
        reason: &'static str,
    },
    /// The frame at `offset` names a dictionary, which nothing supplies.
    Dictionary {
        /// Compressed offset of the frame.
        offset: u64,
        /// The dictionary ID its header states.
        id: u32,
    },
    /// The block whose header is at `offset` is invalid: larger than its
    /// frame allows, empty where the format refuses one, or data the decoder
    /// refuses.
    Block {
        /// Compressed offset of the block's header.
        offset: u64,
        /// What is wrong with it.
        message: String,
    },
    /// A block's checksum does not match its stored bytes.
    BlockCheck {
        /// Compressed offset of the block's header.
        offset: u64,
        /// The block's checksum.
        stored: u32,
        /// What its bytes give.
        computed: u32,
    },
    /// A frame's content checksum does not match its plaintext.
    ContentCheck {
        /// Compressed offset of the checksum.
        offset: u64,
        /// The frame's checksum.
        stored: u32,
        /// What its plaintext gives.
        computed: u32,
    },
    /// A frame's plaintext is not the length its header states.
    ContentSize {
        /// Compressed offset of the frame's end mark.
        offset: u64,
        /// The header's length.
        stated: u64,
        /// What was decoded.
        decoded: u64,
    },
    /// A parcel's plaintext does not match the CRC-32 the index recorded for
    /// it.
    PalletCheck {
        /// Plaintext offset of the parcel: the pallet's, or a parcel start's
        /// inside it.
        plaintext: u64,
        /// The index's value.
        stored: u32,
        /// What the decode gives.
        computed: u32,
    },
    /// The input ended inside a frame or a pallet's compressed range, or held no
    /// frame at all.
    Truncated {
        /// Compressed offset the bytes ran out at.
        offset: u64,
    },
    /// A pallet decoded to something other than what its index says: a
    /// different length, or an end at a different place in the file.
    IndexMismatch {
        /// Plaintext offset the disagreement was found at.
        plaintext: u64,
        /// What disagreed.
        reason: &'static str,
    },
    /// An index's parts break an invariant every index this crate builds
    /// holds, or it cannot serve the request.
    InvalidIndex {
        /// What is wrong.
        reason: &'static str,
    },
    /// A checkpoint's window is not the length its checkpoint states.
    WindowLength {
        /// The checkpoint's length.
        expected: usize,
        /// The window's.
        given: usize,
    },
    /// An output buffer of the wrong length.
    BufferSize {
        /// The length needed.
        expected: usize,
        /// The length given.
        given: usize,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotLz4 { offset } => write!(f, "no lz4 frame at byte {offset}"),
            Error::Header { offset, reason } => {
                write!(f, "the lz4 frame header at byte {offset} is invalid: {reason}")
            }
            Error::Dictionary { offset, id } => write!(
                f,
                "the lz4 frame at byte {offset} names dictionary {id:#010x}, which nothing supplies"
            ),
            Error::Block { offset, message } => {
                write!(f, "the lz4 block at byte {offset} is invalid: {message}")
            }
            Error::BlockCheck { offset, stored, computed } => write!(
                f,
                "the lz4 block at byte {offset} fails its checksum: \
                 stored {stored:#010x}, computed {computed:#010x}"
            ),
            Error::ContentCheck { offset, stored, computed } => write!(
                f,
                "the lz4 frame ending at byte {offset} fails its content checksum: \
                 stored {stored:#010x}, computed {computed:#010x}"
            ),
            Error::ContentSize { offset, stated, decoded } => write!(
                f,
                "the lz4 frame ending at byte {offset} states {stated} bytes and holds {decoded}"
            ),
            Error::PalletCheck { plaintext, stored, computed } => write!(
                f,
                "the parcel at plaintext byte {plaintext} fails its CRC-32: \
                 recorded {stored:#010x}, computed {computed:#010x}"
            ),
            Error::Truncated { offset } => write!(f, "the lz4 input ends early, at byte {offset}"),
            Error::IndexMismatch { plaintext, reason } => write!(
                f,
                "the file disagrees with its index at plaintext byte {plaintext}: {reason}"
            ),
            Error::InvalidIndex { reason } => write!(f, "invalid lz4 index: {reason}"),
            Error::WindowLength { expected, given } => {
                write!(f, "a window of {given} bytes where its checkpoint states {expected}")
            }
            Error::BufferSize { expected, given } => {
                write!(f, "an output buffer of {given} bytes where {expected} are needed")
            }
        }
    }
}

impl std::error::Error for Error {}
