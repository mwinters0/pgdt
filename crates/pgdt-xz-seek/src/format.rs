//! The `.xz` format's primitives, shared by every parse of the container and
//! by the one encoder: the fixed sizes of a stream's parts, the two integer
//! encodings its fields are written in, and the verdict a structure that
//! disagrees with itself earns.
//!
//! The walk, the block header and the table's own validation read the same
//! fields the same way, so each is stated once here, below all three.

use crate::error::{Error, Result};

pub(crate) const STREAM_HEADER_SIZE: u64 = 12;
pub(crate) const STREAM_FOOTER_SIZE: u64 = 12;
/// Indicator, a one-byte record count, two bytes of padding and a CRC32.
pub(crate) const INDEX_SIZE_MIN: u64 = 8;
/// The smallest possible stream: a header, an empty index and a footer.
pub(crate) const STREAM_SIZE_MIN: u64 = STREAM_HEADER_SIZE + INDEX_SIZE_MIN + STREAM_FOOTER_SIZE;

/// `LZMA_VLI_BYTES_MAX`: seven bits a byte over 63 bits.
const VLI_BYTES_MAX: usize = 9;
/// The floor the format states for an index record's Unpadded Size, which is
/// liblzma's `UNPADDED_SIZE_MIN` too: `xz-invariants.md`, XZ15.
pub(crate) const UNPADDED_SIZE_MIN: u64 = 5;

/// A little-endian 32-bit field: every structural CRC32, and the footer's
/// backward size.
pub(crate) fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// The verdict of a parse that finds the structure present and disagreeing
/// with itself, at the offset where it does.
pub(crate) fn inconsistent<T>(compressed_offset: u64) -> Result<T> {
    Err(Error::IndexInconsistent { compressed_offset })
}

/// One variable-length integer: seven bits a byte, little end first.
///
/// A terminating `0x00` anywhere but the first byte is a non-minimal encoding,
/// which the format forbids — `vli_decoder.c` returns `LZMA_DATA_ERROR` for it,
/// and accepting it here would make two byte strings mean one index.
///
/// An index's record count and records, and a block header's declared sizes,
/// filter ids and property lengths, are all this encoding.
pub(crate) fn vli(buf: &[u8], p: &mut usize, at: u64) -> Result<u64> {
    let mut value = 0u64;
    for i in 0..VLI_BYTES_MAX {
        let Some(byte) = buf.get(*p).copied() else {
            return inconsistent(at + *p as u64);
        };
        *p += 1;
        value |= ((byte & 0x7f) as u64) << (i * 7);
        if byte & 0x80 == 0 {
            if byte == 0x00 && i > 0 {
                return inconsistent(at + *p as u64);
            }
            return Ok(value);
        }
    }
    inconsistent(at + *p as u64)
}

/// Append `value` as a variable-length integer, in the minimal number of bytes.
///
/// Minimality is not an optimisation: [`vli`] refuses a non-minimal encoding,
/// and so does `xz`.
#[cfg(any(feature = "xz4rust", test))]
pub(crate) fn push_vli(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The integer every parse reads, checked against values written out by
    /// hand. The differential evidence for the walk as a whole is
    /// `tests/walk.rs`, against the `--robot` oracle.
    #[test]
    fn a_variable_length_integer_is_seven_bits_a_byte_and_must_be_minimal() {
        let mut p = 0;
        assert_eq!(vli(&[0x00], &mut p, 0).unwrap(), 0);
        assert_eq!(p, 1);

        let mut p = 0;
        assert_eq!(vli(&[0x7f], &mut p, 0).unwrap(), 127);

        let mut p = 0;
        assert_eq!(vli(&[0x80, 0x01], &mut p, 0).unwrap(), 128);
        assert_eq!(p, 2);

        let mut p = 0;
        assert_eq!(vli(&[0xff, 0xff, 0xff, 0xff, 0x07], &mut p, 0).unwrap(), (1u64 << 31) - 1);

        // Non-minimal: a continuation byte followed by a terminating zero.
        let mut p = 0;
        assert!(vli(&[0x80, 0x00], &mut p, 0).is_err());
        // Ten bytes is one too many.
        let mut p = 0;
        assert!(vli(&[0x80; 10], &mut p, 0).is_err());
        // Ran out of buffer.
        let mut p = 0;
        assert!(vli(&[0x80], &mut p, 0).is_err());
    }
}
