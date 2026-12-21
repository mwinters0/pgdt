//! What a resume, a pass, a pallet decode or an index refuses, each failure in
//! the file carrying the offset — compressed or plaintext, as its field
//! says — that it names, but a seek table's and one libzstd reports.

use std::fmt;

/// This crate's result.
pub type Result<T> = std::result::Result<T, Error>;

/// Every refusal this crate makes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// A frame's window cannot be what a frame header declares: zero, or past
    /// the largest libzstd decodes.
    Window {
        /// The size asked for.
        size: u64,
    },
    /// A frame declares a window past the ceiling its pass was given
    /// ([`Forward::limit_window`](crate::Forward::limit_window)), refused at
    /// its header, before any decoder or history is built for it.
    WindowCeiling {
        /// Compressed offset of the frame.
        offset: u64,
        /// The window its header declares.
        window: u64,
        /// The widest the pass admits.
        ceiling: u64,
    },
    /// A repeat offset a resume was given is zero or reaches past the window
    /// the resume declares, the frame's or 1 KiB at least, which no conforming
    /// frame's decode leaves.
    RepeatOffset {
        /// The offending offset.
        offset: u32,
    },
    /// A table a resume was given is not one a frame could have written: a
    /// description that does not parse, or whose bytes run past it.
    Table {
        /// Which table.
        table: &'static str,
    },
    /// A block's bytes do not parse as the format lays them out — a reserved
    /// block type, a section running past its block, a table description
    /// that is not one — or libzstd refuses to decode it.
    Block {
        /// Compressed offset of the block's header, or of the frame's end
        /// where libzstd refuses its checksum or reads the frame as going on:
        /// in the file for a pass or a pallet decode, counted from the
        /// checkpoint for a [`Resume`] fed directly.
        ///
        /// [`Resume`]: crate::Resume
        offset: u64,
        /// What is wrong with it.
        reason: &'static str,
    },
    /// A block that repeats a table its checkpoint holds as RLE grows past the
    /// largest block its frame admits when that table is restated.
    Restated {
        /// Compressed offset of the block's header, counted as
        /// [`Error::Block`]'s is.
        offset: u64,
    },
    /// The bytes at `offset`, where a frame must begin, are no zstd frame's
    /// magic: at offset zero the file is not zstd, past it the file carries
    /// something after its last frame, or its seek table places a frame where
    /// none begins.
    NotZstd {
        /// Compressed offset.
        offset: u64,
    },
    /// The frame header at `offset` cannot be read: no frame's magic, cut
    /// short, a reserved bit set, a window past the largest libzstd decodes,
    /// or libzstd refusing it or reading it as longer.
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
    /// A frame's plaintext is not the length its header states.
    ContentSize {
        /// Compressed offset where the frame ends.
        offset: u64,
        /// The header's length.
        stated: u64,
        /// What was decoded.
        decoded: u64,
    },
    /// A seekable-format file's seek table is not one the format lays out,
    /// or contradicts the file it ends: reserved bits set, a length other
    /// than its entries', frames ending elsewhere than it begins, or an entry
    /// a frame's header disagrees with.
    SeekTable {
        /// What is wrong with it.
        reason: &'static str,
    },
    /// A frame's plaintext does not match the checksum its seek table lists
    /// for it: the low 32 bits of its XXH64.
    FrameCheck {
        /// Compressed offset of the frame.
        offset: u64,
        /// The seek table's value.
        stored: u32,
        /// What the decode gives.
        computed: u32,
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
    /// A pallet decoded to something other than what its index says, or a block
    /// to another length than its walk read: a different length, an end at a
    /// different place in the file, or a frame wider than the index's
    /// largest window.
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
    /// A checkpoint's window is not the length its checkpoint states; one of
    /// that length whose entropy does not decode is [`Error::InvalidIndex`],
    /// and one whose tables or repeat offsets no dictionary takes is refused as
    /// those are. One wrong in bytes that still load is refused by none: a pallet's
    /// CRC-32 finds it where a match or a table reads them, and a pass resumed
    /// over it finds nothing.
    WindowLength {
        /// The checkpoint's length.
        expected: usize,
        /// The window's.
        given: usize,
    },
    /// A buffer of the wrong length: one decoded into, or one handed in
    /// holding a seek table or a frame's head.
    BufferSize {
        /// The length needed.
        expected: usize,
        /// The length given.
        given: usize,
    },
    /// libzstd refused the dictionary a checkpoint became, or the bytes it was
    /// fed.
    Zstd {
        /// libzstd's name for the error.
        message: &'static str,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Window { size } => {
                write!(f, "a zstd window of {size} bytes is not one a frame can declare")
            }
            Error::WindowCeiling { offset, window, ceiling } => write!(
                f,
                "the zstd frame at byte {offset} declares a window of {window} bytes, past the \
                 {ceiling} this pass admits"
            ),
            Error::RepeatOffset { offset } => {
                write!(f, "repeat offset {offset} is zero or reaches past the frame's window")
            }
            Error::Table { table } => {
                write!(f, "the {table} table is not a description a frame writes")
            }
            Error::Block { offset, reason } => {
                write!(f, "the zstd block at byte {offset} is invalid: {reason}")
            }
            Error::Restated { offset } => write!(
                f,
                "the zstd block at byte {offset} outgrows its frame's largest block once its \
                 repeated RLE table is restated"
            ),
            Error::NotZstd { offset } => write!(f, "no zstd frame at byte {offset}"),
            Error::Header { offset, reason } => {
                write!(f, "the zstd frame header at byte {offset} is invalid: {reason}")
            }
            Error::Dictionary { offset, id } => write!(
                f,
                "the zstd frame at byte {offset} names dictionary {id}, which nothing supplies"
            ),
            Error::ContentSize { offset, stated, decoded } => write!(
                f,
                "the zstd frame ending at byte {offset} states {stated} bytes and holds {decoded}"
            ),
            Error::SeekTable { reason } => write!(f, "invalid zstd seek table: {reason}"),
            Error::FrameCheck { offset, stored, computed } => write!(
                f,
                "the zstd frame at byte {offset} fails its seek table's checksum: \
                 listed {stored:#010x}, computed {computed:#010x}"
            ),
            Error::PalletCheck { plaintext, stored, computed } => write!(
                f,
                "the parcel at plaintext byte {plaintext} fails its CRC-32: \
                 recorded {stored:#010x}, computed {computed:#010x}"
            ),
            Error::Truncated { offset } => write!(f, "the zstd input ends early, at byte {offset}"),
            Error::IndexMismatch { plaintext, reason } => write!(
                f,
                "the file disagrees with its index at plaintext byte {plaintext}: {reason}"
            ),
            Error::InvalidIndex { reason } => write!(f, "invalid zstd index: {reason}"),
            Error::WindowLength { expected, given } => {
                write!(f, "a window of {given} bytes where its checkpoint states {expected}")
            }
            Error::BufferSize { expected, given } => {
                write!(f, "an output buffer of {given} bytes where {expected} are needed")
            }
            Error::Zstd { message } => write!(f, "libzstd: {message}"),
        }
    }
}

impl std::error::Error for Error {}

/// libzstd's error code as an [`Error`].
pub(crate) fn zstd(code: usize) -> Error {
    Error::Zstd { message: zstd_safe::get_error_name(code) }
}
