//! lz4's first pass, the one every codec shares ([`Pass`]) run by the codec-neutral
//! shell ([`FirstPass`]): what it costs, what its own window file's failures
//! say, and what it reads of `pgdt_lz4_seek` (`codec.rs`).
//!
//! **The index is the first full pass's by-product**, as a gzip member's is
//! (`docs/design/decisions.md`, "D128", "D284"): a frame states nothing about
//! where its blocks' plaintext lies, so the scan that maps the file is the
//! decode that finds its checkpoints, placed by `pgdt_lz4_seek`'s rule at
//! `CHECKPOINT_SPACING` — a function of the file and its budget ("D319")
//! alone, so a pass resumed from a saved index builds the one an uninterrupted pass builds.

use std::num::NonZeroU64;
use std::sync::Arc;

use pgdt_core::{Error, Result};

use super::super::INPUT_CHUNK;
use super::super::first_pass::pass::{Pass, SKIP_SCRATCH};
use super::super::first_pass::{Feed, FirstPass, Named, PassWindows, Sizing, Started};
use super::super::window::{Spilling, WindowStore};
use super::{Lz4Index, lz4_error};

mod codec;

use self::codec::Lz4;

/// What a failure of an lz4 pass's own window file says it was doing.
const SPILLING: Spilling = Spilling {
    make: "make the file an lz4 first pass holds its windows in, in",
    write: "write the file an lz4 first pass holds its windows in, in",
    read: "read back the file an lz4 first pass holds its windows in, in",
};

/// What one forward decode of the pass holds besides the plaintext it hands
/// out: the most any frame makes a decode hold, a legacy frame's, since the
/// pass meets frames it has not read when it is charged at open
/// (`docs/design/decisions.md`, "D285"); the window read as a decode behind
/// the frontier begins, and the copy a checkpoint is read out of; and the
/// compressed input chunk.
const DECODE_BYTES: u64 =
    pgdt_lz4_seek::DECODER_BYTES_MAX + 2 * pgdt_lz4_seek::WINDOW_SIZE as u64 + INPUT_CHUNK;

/// What the pass holds besides the plaintext it hands out: its two decodes —
/// the frontier and one behind it, a forward decode at most — and the scratch
/// a read skipping to its first wanted byte decodes into.
const PASS_BYTES: u64 = 2 * DECODE_BYTES + SKIP_SCRATCH as u64;

/// A fetched download's piece: the input chunk, so the frontier's refill is
/// one piece's rest.
#[cfg(any(feature = "http", test))]
const PIECE: NonZeroU64 = NonZeroU64::new(INPUT_CHUNK).unwrap();

/// An lz4 file read by its first pass, building its index as a forward
/// decode reaches each checkpoint.
///
/// **What the frontier hands out is checked as the writer's checks are
/// read**: a block's checksum before the block, a frame's content checksum
/// and stated size at its end mark, where the frame carries them, but the
/// content checksum of a frame a resumed pass began inside; each
/// parcel's CRC-32 is recorded from the plaintext this pass decodes. A frame
/// carrying no check — every one `pg_dump` writes — has its first pass
/// trusted. **A read behind the frontier inside a closed pallet is compared
/// against each parcel's recorded CRC-32** as the decode passes its end, the last
/// as it leaves the pallet or the run's reads complete; one inside the open pallet decodes the frontier's
/// own bytes and is the frontier's to check ([`Pass`]).
pub(crate) type Lz4FirstPass = FirstPass<Lz4>;

impl FirstPass<Lz4> {
    /// A pass from the file's first byte, placing checkpoints at
    /// `store`'s spacing and keeping their windows in it, its
    /// status lines naming the file `named`. `end` is where its stream ends,
    /// `None` where nothing states it.
    pub(crate) fn fresh(
        named: Named,
        feed: Feed,
        end: Option<u64>,
        store: &WindowStore,
    ) -> Lz4FirstPass {
        Self::spaced(named, feed, end, store.spacing(), store)
    }

    /// A pass named `named` from the file's first byte, placing checkpoints
    /// at `spacing` and keeping their windows in `store`, its first read
    /// saying it has started.
    pub(crate) fn spaced(
        named: Named,
        feed: Feed,
        end: Option<u64>,
        spacing: NonZeroU64,
        store: &WindowStore,
    ) -> Lz4FirstPass {
        let frontier = pgdt_lz4_seek::Forward::new(spacing);
        // The file's start, a pass's first checkpoint, is placed with no
        // window and never read through a provider, so the store holds those
        // after it.
        let windows = PassWindows::fresh(1, store, &SPILLING);
        let pass = Pass::new(Lz4, end, frontier, 1, Arc::new(windows));
        FirstPass::over(named, feed, end, pass, SIZING, Started::Fresh)
    }

    /// A pass named `named` resumed at the last checkpoint of `index`, an
    /// incomplete index a previous pass over the *same* file saved, its
    /// windows read through the provider riding on it and those it places
    /// kept in `store`, its first read saying it has started and from
    /// which checkpoint.
    ///
    /// **Checked against the file, reading no bytes of it**: an index whose
    /// last checkpoint lies at or past the file's end, or that
    /// `pgdt_lz4_seek` cannot resume, does not describe this file, which
    /// [`open`](crate::open) turns into
    /// [`Recognized::Mismatch`](crate::Recognized::Mismatch). Its body is
    /// zstd's alike, each refusing in its leaf crate's own error; a hook for the
    /// refusal would make the two one.
    pub(crate) fn resumed(
        named: Named,
        feed: Feed,
        stored_size: u64,
        index: Lz4Index,
        store: &WindowStore,
    ) -> Result<Lz4FirstPass> {
        let Lz4Index { index, windows, spend } = index;
        let checkpoints = index.checkpoints();
        let last = *checkpoints.last().expect("an index holds its first checkpoint");
        if last.offset >= stored_size {
            return Err(lz4_error(pgdt_lz4_seek::Error::InvalidIndex {
                reason: "the index's last checkpoint lies past the file's end",
            }));
        }
        let mut window = vec![0u8; last.window_len()];
        if !window.is_empty() {
            let provider = windows.as_ref().ok_or_else(|| {
                Error::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "an lz4 index resumed inside a frame was handed in with no window provider",
                ))
            })?;
            provider.read_window(checkpoints.len() - 1, &mut window)?;
        }
        let forward = pgdt_lz4_seek::Forward::resume(&index, &window).map_err(lz4_error)?;
        let base = checkpoints.len();
        let pass_windows = PassWindows::after(windows, base, spend, store, &SPILLING);
        let started = Started::Resumed { checkpoint: base - 1, plaintext: last.plaintext };
        let pass = Pass::new(Lz4, Some(stored_size), forward, base, Arc::new(pass_windows));
        Ok(FirstPass::over(named, feed, Some(stored_size), pass, SIZING, started))
    }
}

/// What any pass holds.
pub(in crate::source::compressed) fn sizing() -> Sizing {
    SIZING
}

/// What the pass holds, running nothing ahead of its frontier: one chunk,
/// and no task.
const SIZING: Sizing = Sizing {
    chunks: 1,
    pass_bytes: PASS_BYTES,
    decoder_bytes: DECODE_BYTES,
    task_bytes: 0,
    reader_bytes: DECODE_BYTES + SKIP_SCRATCH as u64,
    #[cfg(any(feature = "http", test))]
    piece: PIECE,
    #[cfg(any(feature = "http", test))]
    download_bytes: 2 * PIECE.get(),
};

#[cfg(test)]
mod tests;
