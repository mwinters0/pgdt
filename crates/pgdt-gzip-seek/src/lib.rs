//! Random access into gzip files and zlib streams: decode from a checkpoint without decoding
//! from the file's start.
//!
//! A gzip file is one or more members, each a header, a deflate stream and a
//! trailer checking it. A deflate stream can be resumed at any of its block
//! boundaries given the bit it begins at and the 32 KiB of plaintext before it,
//! so an index of such places — [`Index`], a list of [`Checkpoint`]s — makes
//! every span between two of them, a **pallet**, decodable on its own.
//!
//! **A zlib stream is a file of one member** to a forward pass and a pallet
//! decode ([`Framing::Zlib`]): its deflate data is indexed and resumed as a
//! member's is, its header and trailer its own. A walk and a parallel pass
//! read gzip's framing alone.
//!
//! **Two ways to an index.** A single member states nothing about its own
//! interior, so its index is a by-product of decoding it once: [`Forward`] is
//! that pass, placing a checkpoint at the first place a decode resumes at or
//! after each multiple of a spacing the caller chooses — a block boundary, or
//! inside a static block before one of its symbols — and at every member
//! start but a BGZF member's joining a pallet (below), and handing each
//! checkpoint's window out as it goes. [`Parallel`] is the same
//! pass with reaches of the file, a fixed count of its compressed bytes each,
//! found speculatively ahead of it — a BGZF file's read off its members'
//! headers — and decoded, on whatever threads the caller runs its
//! [`ReachTask`]s on, and it builds the same index whatever ran. A **BGZF** file states every
//! member's length in its header, so [`Walk`] reads its index off the headers
//! and trailers without decoding a byte, coalescing members into pallets of at
//! least the spacing — and a forward pass over one coalesces them alike,
//! so a caller decoding the file anyway builds the same index without the
//! walk's reads.
//!
//! **Nothing here reads a file.** Every type is driven by bytes the caller
//! supplies — [`Forward::read`], [`Parallel::read`] and [`PalletRead::read`]
//! take the next compressed bytes and space for plaintext, a [`ReachTask`]
//! and a [`Walk`] say where they need bytes from and take them back — and
//! none starts a thread, holds a borrow across calls, or has a lifetime, so a
//! caller decodes on whatever thread and over whatever transport it has.
//!
//! **Every byte handed out is checked.** The forward pass compares each
//! member's CRC-32 and `ISIZE`, or a zlib stream's Adler-32, and records each
//! parcel's own [`Check`] on its [`ParcelStart`] as it goes, but a pallet's of
//! whole BGZF members, which their trailers check, so a pass resumed inside a
//! member still compares its trailer; a pallet decode compares the CRC-32 its
//! index recorded of each parcel as the parcel ends, and the
//! trailer of every member it holds whole, before it reports itself finished;
//! and a pallet that ends anywhere but where its index says is refused — but
//! inside a static block, where it is held to its plaintext length and CRC-32,
//! the inflater's place in the file there unknown.
//!
//! **The plaintext's size is open until a pass reaches the end** ([`Size`]): a
//! single member's length modulo 2³² is all its trailer says, so only a decode
//! learns it.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use std::io::Write;
//! use std::num::NonZeroU64;
//!
//! let plaintext: Vec<u8> = (0..200_000u32).flat_map(|i| i.to_le_bytes()).collect();
//! let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
//! encoder.write_all(&plaintext)?;
//! let file = encoder.finish()?;
//!
//! // The first pass: the plaintext, the index, and each checkpoint's window.
//! let spacing = NonZeroU64::new(128 * 1024).unwrap();
//! let mut pass = pgdt_gzip_seek::Forward::new(pgdt_gzip_seek::Framing::Gzip, spacing)?;
//! let (mut taken, mut out, mut windows) = (0, vec![0u8; 64 * 1024], Vec::new());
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
//! The inflater is reached through the zlib API in one module that holds every
//! `unsafe` this crate has; the API above is safe. The engine behind it is a
//! feature's — zlib-rs by default, the one that ships, zlib-ng or stock zlib
//! otherwise (`docs/design/decisions.md`, "D112") — and [`engine`] names the
//! one a build links. A speculation decodes with a deflate decoder of the
//! crate's own, the one decode the zlib API cannot make — from a block found
//! mid-member, its history unknown — but only to find where a reach begins and
//! what history it ends with: every byte of plaintext the crate hands out is
//! the engine's (`docs/design/decisions.md`, "D117").
// upstream: UF4 -- the root raises nothing above the workspace's
// `deny(unsafe_code)`, `zlib.rs` allowing it, until the crate can forbid it.
#![warn(missing_docs)]

mod bgzf;
mod check;
mod engine;
mod error;
mod find;
mod forward;
mod framing;
mod index;
mod member;
mod native;
mod pallet;
mod parallel;
mod placement;
mod reach;
mod speculate;
#[cfg(test)]
mod test_support;
mod zlib;

pub use bgzf::{BGZF_HEADER_LEN, BGZF_MAX_PLAINTEXT, Request, Walk, WalkStep, bgzf_member_len};
pub use check::Check;
pub use error::{Error, Result};
pub use forward::{Forward, ForwardStep};
pub use framing::Framing;
pub use index::{Checkpoint, End, Index, PalletTask, ParcelStart, Size, Start};
pub use member::GZIP_MAGIC;
pub use pallet::{PalletRead, Progress};
pub use parallel::{Parallel, ParallelStep, ReachDone, ReachTask, TaskId};
pub use speculate::SPECULATION_LIMIT;
pub use zlib::{DECODER_BYTES, WINDOW_SIZE, engine};
