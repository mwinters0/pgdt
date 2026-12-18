//! Random access into lz4 files: decode from a checkpoint without decoding
//! from the file's start.
//!
//! An lz4 file is one or more frames, each a header and a run of blocks, with
//! skippable frames anywhere between them; a legacy frame (`lz4 -l`) is
//! blocks alone. A block's decode leans on nothing but its frame's descriptor
//! and, where the frame's blocks are linked, the 64 KiB of plaintext before
//! it, so an index of block headers and frame starts — [`Index`], a list of
//! [`Checkpoint`]s — makes every span between two of them, a **pallet**,
//! decodable on its own.
//!
//! **A file states nothing about its own interior**, so its index is a
//! by-product of decoding it once: [`Forward`] is that pass, placing a
//! checkpoint at the first place a decode can begin at or after each multiple
//! of a spacing the caller chooses, and handing each checkpoint's window out
//! as it goes.
//!
//! **Nothing here reads a file.** [`Forward::read`] and [`PalletRead::read`]
//! take the next compressed bytes and space for plaintext, start no thread
//! and hold no borrow across calls, so a caller decodes on whatever thread
//! and over whatever transport it has.
//!
//! **Every check there is, is compared.** The forward pass compares every check
//! the writer left — a header's, each block's, each frame's stated content
//! size, and its content checksum where it read the frame from its header — and
//! records each parcel's own CRC-32 on its [`ParcelStart`] as it goes, a parcel
//! being a pallet or, where a checkpoint was withdrawn, the part of one from one
//! parcel start to the next; a
//! pallet decode compares each parcel's CRC-32 as it ends, and the writer's
//! checks it reads whole, before it reports itself finished; and a pallet that
//! ends anywhere but where its index says is refused. A frame naming a
//! dictionary is refused, nothing supplying one.
//!
//! **The plaintext's size is open until a pass reaches the end** ([`Size`]):
//! a frame need not state its length, and `pg_dump`'s never does.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use std::io::Write;
//! use std::num::NonZeroU64;
//!
//! let plaintext: Vec<u8> = (0..200_000u32).flat_map(|i| (i % 251).to_le_bytes()).collect();
//! let mut encoder = lz4_flex::frame::FrameEncoder::new(Vec::new());
//! encoder.write_all(&plaintext)?;
//! let file = encoder.finish()?;
//!
//! // The first pass: the plaintext, the index, and each checkpoint's window.
//! let mut pass = pgdt_lz4_seek::Forward::new(NonZeroU64::new(128 * 1024).unwrap());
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
//! // Any pallet, decoded alone.
//! let pallet = index.pallet(index.pallet_count() - 1).unwrap();
//! let range = pallet.compressed_range();
//! let mut decoded = vec![0u8; (pallet.plaintext_range().end - pallet.plaintext_range().start) as usize];
//! pallet.decode(&windows[pallet.pallet()], &file[range.start as usize..range.end as usize], &mut decoded)?;
//! assert_eq!(decoded, plaintext[pallet.plaintext_range().start as usize..]);
//! # Ok(())
//! # }
//! ```
//!
//! Every compressed block's plaintext is `lz4_flex`'s block decoder's, a
//! stored block's copied as it lies; the framing, the checks and the index
//! are this crate's.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod engine;
mod error;
mod forward;
mod frame;
mod index;
mod pallet;

pub use error::{Error, Result};
pub use forward::{Forward, ForwardStep};
pub use frame::{
    DECODER_BYTES_MAX, Descriptor, FRAME_MAGIC, HEADER_MAX, LEGACY_BLOCK, LEGACY_MAGIC, Magic,
    SKIPPABLE_MAGIC, WINDOW_SIZE,
};
pub use index::{Checkpoint, End, Index, PalletTask, ParcelStart, Size, Start};
pub use pallet::{PalletRead, Progress};
