//! What a resume refuses.

use std::fmt;

/// This crate's result.
pub type Result<T> = std::result::Result<T, Error>;

/// Every refusal this crate makes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// A frame's window cannot be what a frame header declares: zero, or past
    /// the format's largest.
    Window {
        /// The size asked for.
        size: u64,
    },
    /// A repeat offset a resume was given is zero or reaches past the frame's
    /// window, which no frame's decode can leave.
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
    /// A block's bytes do not parse as the format lays them out: a reserved
    /// block type, a section running past its block, or a table description
    /// that is not one.
    Block {
        /// Offset of the block within the bytes a resume was fed, counted from
        /// the checkpoint.
        offset: u64,
        /// What is wrong with it.
        reason: &'static str,
    },
    /// A block that repeats a table its checkpoint holds as RLE grows past the
    /// largest block its frame admits when that table is restated.
    Restated {
        /// Offset of the block within the bytes a resume was fed, counted from
        /// the checkpoint.
        offset: u64,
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
            Error::RepeatOffset { offset } => {
                write!(f, "repeat offset {offset} is zero or reaches past the frame's window")
            }
            Error::Table { table } => {
                write!(f, "the {table} table is not a description a frame writes")
            }
            Error::Block { offset, reason } => {
                write!(
                    f,
                    "the zstd block {offset} bytes past the checkpoint is malformed: {reason}"
                )
            }
            Error::Restated { offset } => write!(
                f,
                "the zstd block {offset} bytes past the checkpoint outgrows its frame's largest block \
                 once its repeated RLE table is restated"
            ),
            Error::Zstd { message } => write!(f, "libzstd: {message}"),
        }
    }
}

impl std::error::Error for Error {}

/// libzstd's error code as an [`Error`].
pub(crate) fn zstd(code: usize) -> Error {
    Error::Zstd { message: zstd_safe::get_error_name(code) }
}
