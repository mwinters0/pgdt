//! lz4's first pass, run by the codec-neutral shell ([`FirstPass`]): its
//! decodes, and what its spill file's failures say.
//!
//! **The index is the first full pass's by-product**, as a gzip member's is
//! (`docs/design/decisions.md`, "D128", "D284"): a frame states nothing about
//! where its blocks' plaintext lies, so the scan that maps the file is the
//! decode that finds its checkpoints, placed by `pgdt_lz4_seek`'s rule at
//! [`CHECKPOINT_SPACING`] — a function of the file alone, so a pass resumed
//! from a saved index builds the one an uninterrupted pass builds.
//!
//! **The frontier is serial**: one `pgdt_lz4_seek::Forward` stepped under the
//! pass's lock, no task run ahead of it, so its started line says it reads
//! serially — but where it leads its reader on a thread of its own
//! ([`LEADS`]).

use std::num::NonZeroU64;
use std::path::Path;
use std::sync::Arc;

use pgdt_core::{Error, Result};

use super::super::first_pass::{Feed, FirstPass, LEADS, PassWindows, Sizing, Spilling, Started};
use super::super::{CHECKPOINT_SPACING, INPUT_CHUNK};
use super::{Lz4Index, lz4_error};

mod feeding;
mod pass;

use self::feeding::Feeding;
use self::pass::{Pass, SKIP_SCRATCH};

/// What a failure of an lz4 pass's spill file says it was doing.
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
/// unit's CRC-32 is recorded from the plaintext this pass decodes. A frame
/// carrying no check — every one `pg_dump` writes — has its first pass
/// trusted. **A read behind the frontier inside a closed unit is compared
/// against that unit's recorded CRC-32** as the decode leaves the unit, or as
/// the run's reads complete; one inside the open unit decodes the frontier's
/// own bytes and is the frontier's to check (`pass.rs`).
pub(crate) type Lz4FirstPass = FirstPass<Pass>;

impl FirstPass<Pass> {
    /// A pass from the file's first byte, placing checkpoints at
    /// [`CHECKPOINT_SPACING`] and spilling their windows into `spill`, its
    /// status lines naming the file `named`.
    pub(crate) fn fresh(named: String, feed: Feed, stored_size: u64, spill: &Path) -> Lz4FirstPass {
        Self::spaced(named, feed, stored_size, CHECKPOINT_SPACING, spill)
    }

    /// A pass named `named` from the file's first byte, placing checkpoints
    /// at `spacing` and spilling their windows into `spill`, its first read
    /// saying it has started.
    pub(crate) fn spaced(
        named: String,
        feed: Feed,
        stored_size: u64,
        spacing: NonZeroU64,
        spill: &Path,
    ) -> Lz4FirstPass {
        let frontier = Feeding::new(pgdt_lz4_seek::Forward::new(spacing));
        // The file's start, a pass's first checkpoint, is placed with no
        // window and never read through a provider, so the spill holds those
        // after it.
        let windows = PassWindows::after(None, 1, spill, &SPILLING);
        let pass = Pass::new(frontier, 1, Arc::new(windows));
        FirstPass::over(named, feed, stored_size, pass, sizing(spacing), Started::Fresh)
    }

    /// A pass named `named` resumed at the last checkpoint of `index`, an
    /// incomplete index a previous pass over the *same* file saved, its
    /// windows read through the provider riding on it and those it places
    /// spilled into `spill`, its first read saying it has started and from
    /// which checkpoint.
    ///
    /// **Checked against the file, reading no bytes of it**: an index whose
    /// last checkpoint lies at or past the file's end, or that
    /// `pgdt_lz4_seek` cannot resume, does not describe this file, which
    /// [`open`](crate::open) turns into
    /// [`Recognized::Mismatch`](crate::Recognized::Mismatch).
    pub(crate) fn resumed(
        named: String,
        feed: Feed,
        stored_size: u64,
        index: Lz4Index,
        spill: &Path,
    ) -> Result<Lz4FirstPass> {
        let Lz4Index { index, windows } = index;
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
        let pass_windows = PassWindows::after(windows, base, spill, &SPILLING);
        let started = Started::Resumed { checkpoint: base - 1, plaintext: last.plaintext };
        let spacing = index.spacing();
        let pass = Pass::new(Feeding::new(forward), base, Arc::new(pass_windows));
        Ok(FirstPass::over(named, feed, stored_size, pass, sizing(spacing), started))
    }
}

/// What the pass holds, its units `spacing` apart: one chunk — its two
/// decodes and the skip scratch — and, where its frontier leads its reader
/// ([`LEADS`]), that lead, one unit, as its one task.
fn sizing(spacing: NonZeroU64) -> Sizing {
    Sizing {
        chunks: 1,
        pass_bytes: PASS_BYTES,
        decoder_bytes: DECODE_BYTES,
        task_bytes: spacing.get(),
        leads: LEADS,
        reader_bytes: DECODE_BYTES + SKIP_SCRATCH as u64,
        #[cfg(any(feature = "http", test))]
        piece: PIECE,
        #[cfg(any(feature = "http", test))]
        download_bytes: 2 * PIECE.get(),
    }
}

#[cfg(test)]
mod tests;
