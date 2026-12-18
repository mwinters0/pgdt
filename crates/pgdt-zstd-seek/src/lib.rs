//! Random access into zstd files: decode from a checkpoint without decoding
//! from the file's start.
//!
//! A zstd file is one or more frames, each a header and a run of blocks, with
//! skippable frames anywhere between them. A block's decode leans on what
//! the blocks before it in its frame left: the window of plaintext its
//! matches reach into, the Huffman table a `Treeless` literals section
//! reuses, the three sequence tables `Repeat_Mode` reuses, and the three
//! repeat offsets. An index of frame starts and block boundaries — [`Index`],
//! a list of [`Checkpoint`]s, each block boundary's state carried beside it
//! — makes every span between two of them, a **unit**, decodable on its own.
//!
//! **A file states nothing about its own interior**, so its index is a
//! by-product of decoding it once: [`Forward`] is that pass, a walker reading
//! each block's tables and sequences beside libzstd's decode of it, placing
//! a checkpoint at the first place a decode can begin at or after each
//! multiple of a spacing ([`spacing`]), and handing each checkpoint's window
//! — the state its frame carries there — out as it goes.
//!
//! **The engine is libzstd's**, unforked: a frame read from its header is fed
//! to it whole, and one entered at a checkpoint inside it is a [`Resume`],
//! which makes the checkpoint a zstd-format dictionary
//! (`docs/design/decisions.md`, "D283"). Every byte of plaintext handed out
//! is libzstd's; the framing, the walk and the index are this crate's.
//!
//! **Nothing here reads a file.** [`Forward::read`], [`UnitRead::read`] and
//! [`Resume::read`] take the next compressed bytes and space for plaintext,
//! start no thread and hold no borrow across calls, so a caller decodes on
//! whatever thread and over whatever transport it has.
//!
//! **A seekable-format file states its interior**: its last frame is a seek
//! table listing every frame, so [`SeekTable`] reads its index without a
//! pass, its frames coalesced into units at the caller's spacing, which no
//! window widens as it does a pass's.
//!
//! **Every byte handed out is checked.** libzstd compares a frame's content
//! size and checksum where it reads the frame from its header; each block
//! decodes to the plaintext its walk read; the forward pass records each
//! parcel's CRC-32 — a unit's, or the part of one up to a [`ParcelStart`],
//! where a checkpoint was withdrawn — and a unit decode compares each as the
//! parcel ends, or a unit read from a seek table holds each frame to its
//! entry's lengths and checksum, as a pass told its file's table does; and a
//! unit that ends anywhere but where its index says is refused. A frame naming
//! a dictionary is refused, nothing supplying one.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use std::num::NonZeroU64;
//!
//! let plaintext: Vec<u8> = (0..300_000u32).flat_map(|i| (i % 251).to_le_bytes()).collect();
//! // Streamed, as `pg_dump` writes: no content size, no checksum, a 2 MiB window.
//! let file = zstd::stream::encode_all(&plaintext[..], 3)?;
//!
//! // The first pass: the plaintext, the index, and each checkpoint's window.
//! let mut pass = pgdt_zstd_seek::Forward::new(NonZeroU64::new(256 * 1024).unwrap());
//! let (mut taken, mut out, mut windows) = (0, vec![0u8; 64 * 1024], vec![Vec::new()]);
//! loop {
//!     let step = pass.read(&file[taken..], &mut out)?;
//!     taken += step.progress.consumed;
//!     if step.checkpoint.is_some() {
//!         windows.push(pass.window().to_vec());
//!     }
//!     if step.progress == Default::default() && step.checkpoint.is_none() {
//!         break;
//!     }
//! }
//! let index = pass.finish()?;
//!
//! // Any unit, decoded alone.
//! let unit = index.unit(index.unit_count() - 1).unwrap();
//! let range = unit.compressed_range();
//! let mut decoded = vec![0u8; (unit.plaintext_range().end - unit.plaintext_range().start) as usize];
//! unit.decode(&windows[unit.unit()], &file[range.start as usize..range.end as usize], &mut decoded)?;
//! assert_eq!(decoded, plaintext[unit.plaintext_range().start as usize..]);
//! # Ok(())
//! # }
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod block;
mod carried;
mod dictionary;
mod engine;
mod entries;
mod entropy;
mod error;
mod forward;
mod frame;
mod index;
mod ncount;
mod resume;
mod ring;
mod seekable;
mod unit;
mod walk;

pub use entropy::{Entropy, REPEAT_OFFSETS_AT_START, Table};
pub use error::{Error, Result};
pub use forward::{Forward, ForwardStep};
pub use frame::{
    Descriptor, FRAME_MAGIC, HEADER_MAX, Magic, SKIPPABLE_MAGIC, WINDOW_MAX, WINDOWS_A_UNIT,
    decoder_bytes, spacing, window_bytes,
};
pub use index::{Checkpoint, End, Index, ParcelStart, Size, Start, UnitTask};
pub use resume::{Progress, Resume};
pub use seekable::{FOOTER_LEN, Footer, SEEKABLE_MAGIC, SeekTable};
pub use unit::UnitRead;
