//! How an archive compresses its entries, and what a directory's small file is
//! read through: one compressed stream, decoded from its first byte to its last
//! with no index kept, each codec's adapter giving it over its crate's forward
//! pass.

use std::num::NonZeroU64;

use pgdt_core::Result;

/// **How an archive compresses its entries' data**, each entry one stream of
/// its own (`docs/design/postgres-invariants.md`, I112, I116).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryCodec {
    /// Deflate: a zlib stream in a custom archive's chunks, a gzip file as a
    /// directory's file.
    Gzip,
    Lz4,
    Zstd,
}

/// **What an entry's stream is held in**, which says how a gzip one is framed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeldIn {
    /// A custom archive's chunks: a gzip one a zlib stream (I112).
    Chunks,
    /// A directory archive's file of its own: a gzip one a gzip file, one
    /// member or more, as `gzread` reads it (I116).
    File,
}

/// **A forward pass asked for no checkpoint past its first**: what it would
/// keep one for is a read going back, and a small file is read once
/// (`docs/design/decisions.md`, "D313").
pub(super) const NO_CHECKPOINTS: NonZeroU64 = NonZeroU64::MAX;

/// What one step of a decode took and gave.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Fed {
    /// Compressed bytes taken.
    pub(crate) consumed: usize,
    /// Plaintext bytes written.
    pub(crate) produced: usize,
}

/// One small file as its decode goes through it, fed the file's bytes in order.
pub(crate) trait EntryStream: Send {
    /// Take bytes from `input`, those after the last taken, and write
    /// plaintext into `out`. Neither, with room in `out`, is a decode needing
    /// more than `input` holds: a pass's step that only placed a checkpoint is
    /// gone on past.
    fn read(&mut self, input: &[u8], out: &mut [u8]) -> Result<Fed>;

    /// The stream's bytes have ended: refused where the stream has not, every
    /// check its writer left being compared as the read reaching it goes by.
    fn finish(self: Box<Self>) -> Result<()>;
}
