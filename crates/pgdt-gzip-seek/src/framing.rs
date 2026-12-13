//! Which framing surrounds the deflate data, and zlib's own (RFC 1950): a
//! two-byte header, one deflate stream, and the Adler-32 of its plaintext,
//! high byte first. gzip's is `member.rs`'s.

use crate::error::{Error, Result};

/// What surrounds the deflate data a decode reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Framing {
    /// A gzip file (RFC 1952): one or more members, each a header, a deflate
    /// stream, and its plaintext's CRC-32 and length.
    Gzip,
    /// One zlib stream (RFC 1950), and nothing after it: a header, a deflate
    /// stream, and its plaintext's Adler-32. It is read as its file's one
    /// member (`docs/design/decisions.md`, "D305").
    Zlib,
}

/// A zlib stream's trailer: its plaintext's Adler-32, high byte first.
pub(crate) const ADLER_LEN: usize = 4;

/// `FLG`'s bit saying a preset dictionary's Adler-32 follows the header.
const FDICT: u8 = 0x20;

/// Check a zlib stream's header, its `CMF` and `FLG` bytes.
///
/// # Errors
///
/// [`Error::ZlibHeader`] for bytes that are no zlib header — another method
/// than deflate, a window past 32 KiB, or the two bytes together no multiple
/// of 31 — and for a stream compressed with a preset dictionary, which it does
/// not hold.
pub(crate) fn zlib_header([cmf, flg]: [u8; 2]) -> Result<()> {
    let refused = |reason| Err(Error::ZlibHeader { reason });
    let (method, window) = (cmf & 0x0f, cmf >> 4);
    if method != 8 || window > 7 || !u16::from_be_bytes([cmf, flg]).is_multiple_of(31) {
        return refused("not a zlib stream");
    }
    if flg & FDICT != 0 {
        return refused("a zlib stream needing a preset dictionary");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
