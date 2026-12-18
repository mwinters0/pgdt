//! The checks a run of plaintext carries, and how those of two runs end to
//! end make those of both: what lets a pallet's be recorded at no second pass
//! over its bytes, and a member's trailer be compared after a resume.

use crate::framing::Framing;
use crate::zlib;

/// A run of plaintext's checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Check {
    /// Its CRC-32, under either framing: what a pallet's decode compares.
    pub crc: u32,
    /// Its Adler-32, under zlib's framing alone: the trailer's check, which
    /// no CRC-32 gives, so a resumed pass combines its pallets'.
    pub adler: Option<u32>,
}

impl Check {
    /// The checks of no plaintext.
    pub(crate) fn empty(framing: Framing) -> Check {
        let adler = match framing {
            Framing::Gzip => None,
            Framing::Zlib => Some(zlib::ADLER32_EMPTY),
        };
        Check { crc: 0, adler }
    }

    /// A run of a gzip member's, whose CRC-32 is `crc`.
    pub(crate) fn gzip(crc: u32) -> Check {
        Check { crc, adler: None }
    }

    /// Extend the run by `bytes`.
    pub(crate) fn update(&mut self, bytes: &[u8]) {
        self.crc = zlib::crc32(self.crc, bytes);
        if let Some(adler) = &mut self.adler {
            *adler = zlib::adler32(*adler, bytes);
        }
    }

    /// This run followed by one of `len` bytes whose checks are `next`.
    pub(crate) fn then(self, next: Check, len: u64) -> Check {
        Check {
            crc: zlib::crc32_combine(self.crc, next.crc, len),
            adler: self
                .adler
                .zip(next.adler)
                .map(|(first, second)| zlib::adler32_combine(first, second, len)),
        }
    }
}

#[cfg(test)]
mod tests;
