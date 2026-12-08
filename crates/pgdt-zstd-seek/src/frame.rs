//! The frame header a resume opens with: libzstd decodes only from a frame's
//! start, so the blocks after a checkpoint are fed to it behind a header of
//! their own declaring the original frame's window and nothing else.

use crate::error::{Error, Result};

/// A zstd frame's magic.
pub(crate) const MAGIC: u32 = 0xFD2F_B528;

/// The largest block the format admits, whatever the window.
pub(crate) const BLOCK_SIZE_MAX: u64 = 128 * 1024;

/// The largest window log libzstd decodes on a 64-bit target
/// (`ZSTD_WINDOWLOG_MAX_64`).
const WINDOW_LOG_MAX: u32 = 31;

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
