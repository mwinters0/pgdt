//! Random access into zstd files: decode from a checkpoint without decoding
//! from the frame's start.
//!
//! A zstd frame is a header and a run of blocks, and a block's decode leans on
//! what the blocks before it left: the window of plaintext its matches reach
//! into, the Huffman table a `Treeless` literals section reuses, the three
//! sequence tables `Repeat_Mode` reuses, and the three repeat offsets. Given
//! those at a block boundary — an [`Entropy`] and the plaintext before it —
//! [`Resume`] decodes the frame on from there.
//!
//! **The engine is libzstd's**, unforked: a checkpoint becomes a zstd-format
//! dictionary, which seeds a decode with exactly those four, and the blocks
//! are fed behind a frame header of the resume's own. Every byte of plaintext
//! handed out is libzstd's. The one thing a dictionary cannot hold is an RLE
//! sequence table, so the first block after the checkpoint to carry sequences
//! is restated where it repeats one (`docs/design/decisions.md`, "D283").
//!
//! **Nothing here reads a file or walks one.** What a frame carries across a
//! boundary is read by whoever decoded up to it; [`Resume::read`] takes the
//! next compressed bytes and space for plaintext, starts no thread and holds
//! no borrow across calls.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use pgdt_zstd_seek::{Entropy, Resume};
//!
//! let plaintext: Vec<u8> = (0..100_000u32).flat_map(|i| (i % 251).to_le_bytes()).collect();
//! // Streamed, as `pg_dump` writes: no content size, no checksum, a 2 MiB window.
//! let frame = zstd::stream::encode_all(&plaintext[..], 3)?;
//! assert_eq!((frame[4], frame[5]), (0, 11 << 3));
//!
//! // The first block's boundary, past the six-byte header: the frame's start.
//! let mut resume = Resume::new(2 << 20, &Entropy::frame_start(), &[])?;
//! let (mut taken, mut written, mut out) = (6, 0, vec![0u8; plaintext.len()]);
//! loop {
//!     let step = resume.read(&frame[taken..], &mut out[written..])?;
//!     taken += step.consumed;
//!     written += step.produced;
//!     if step == Default::default() {
//!         break;
//!     }
//! }
//! assert_eq!(out, plaintext);
//! # Ok(())
//! # }
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod block;
mod dictionary;
mod entropy;
mod error;
mod frame;
mod ncount;
mod resume;

pub use entropy::{Entropy, REPEAT_OFFSETS_AT_START, Table};
pub use error::{Error, Result};
pub use resume::{Progress, Resume};
