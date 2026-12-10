//! zstd's first pass, run by the codec-neutral shell ([`FirstPass`]): its
//! decodes, and what its spill file's failures say.
//!
//! **The index is the first full pass's by-product**, as a gzip member's is
//! (`docs/design/decisions.md`, "D128", "D286"): a frame states nothing about
//! where its blocks' plaintext lies, so the scan that maps the file is the
//! decode that finds its checkpoints, placed by `pgdt_zstd_seek`'s rule at
//! [`CHECKPOINT_SPACING`] or twelve of the first frame's declared windows,
//! the larger — a function of the file alone, so a pass resumed from a saved
//! index, which persists its spacing, builds the one an uninterrupted pass
//! builds. Concatenated frames, skippable frames between them, are read by
//! the one pass, a frame's start a checkpoint with no window. A fetched
//! seekable-format file's pass is held to its seek table where the table
//! lists checksums, each frame checked against its own as it ends
//! (`docs/design/decisions.md`, "D292").
//!
//! **The frontier is serial**: one `pgdt_zstd_seek::Forward` stepped under the
//! pass's lock, no task run ahead of it, so its started line says it reads
//! serially — but where it leads its reader on a thread of its own
//! ([`LEADS`]).

use std::num::NonZeroU64;
use std::path::Path;
use std::sync::Arc;

use pgdt_core::{Error, Result};
use pgdt_zstd_seek::SeekTable;

use super::super::CHECKPOINT_SPACING;
#[cfg(any(feature = "http", test))]
use super::super::INPUT_CHUNK;
use super::super::first_pass::{Feed, FirstPass, LEADS, PassWindows, Sizing, Spilling, Started};
use super::{FrameHead, ZstdIndex, zstd_error};

mod feeding;
mod pass;

use self::feeding::Feeding;
use self::pass::{Pass, SKIP_SCRATCH, decode_bytes};

/// What a failure of a zstd pass's spill file says it was doing.
const SPILLING: Spilling = Spilling {
    make: "make the file a zstd first pass holds its windows in, in",
    write: "write the file a zstd first pass holds its windows in, in",
    read: "read back the file a zstd first pass holds its windows in, in",
};

/// A fetched download's piece: the input chunk, so the frontier's refill is
/// one piece's rest.
#[cfg(any(feature = "http", test))]
const PIECE: NonZeroU64 = NonZeroU64::new(INPUT_CHUNK).unwrap();

/// A zstd file read by its first pass, building its index as a forward
/// decode reaches each checkpoint.
///
/// **What the frontier hands out is checked as the writer's checks are
/// read**: libzstd compares a frame's content checksum and stated size at
/// its end, where the frame carries them — of a frame a resumed pass began
/// inside, `pgdt_zstd_seek` its stated size alone — and each block decodes
/// to the plaintext its walk read; each unit's CRC-32 is recorded from the
/// plaintext this pass decodes. A frame
/// carrying no check — every one `pg_dump` writes — has its first pass
/// trusted, but where it is held to a seek table listing its checksum.
/// **A read behind the frontier inside a closed unit is compared
/// against that unit's recorded CRC-32** as the decode leaves the unit, or as
/// the run's reads complete; one inside the open unit decodes the frontier's
/// own bytes and is the frontier's to check (`pass.rs`).
pub(crate) type ZstdFirstPass = FirstPass<Pass>;

impl FirstPass<Pass> {
    /// A pass from the file's first byte, whose first frame's header `head`
    /// holds, placing checkpoints at [`CHECKPOINT_SPACING`] or twelve of that
    /// frame's windows, the larger, held to `table` where one is given, and
    /// spilling their windows into `spill`, its status lines naming the file
    /// `named`.
    ///
    /// # Errors
    ///
    /// The header's refusals ([`FrameHead::descriptor`]), before any decoder
    /// is built.
    pub(crate) fn fresh(
        named: String,
        feed: Feed,
        stored_size: u64,
        head: FrameHead<'_>,
        table: Option<&SeekTable>,
        spill: &Path,
    ) -> Result<ZstdFirstPass> {
        let first = head.descriptor()?;
        let spacing = pgdt_zstd_seek::spacing(CHECKPOINT_SPACING, first.window);
        Ok(Self::spaced(named, feed, stored_size, spacing, first.window, table, spill))
    }

    /// A pass named `named` from the file's first byte, placing checkpoints
    /// at `spacing`, charged frames declaring `window`, held to `table` where
    /// one is given, and spilling their windows into `spill`, its first read
    /// saying it has started.
    pub(crate) fn spaced(
        named: String,
        feed: Feed,
        stored_size: u64,
        spacing: NonZeroU64,
        window: u64,
        table: Option<&SeekTable>,
        spill: &Path,
    ) -> ZstdFirstPass {
        let frontier = Feeding::new(held(pgdt_zstd_seek::Forward::new(spacing), table));
        // The file's start, a pass's first checkpoint, is placed with no
        // window and never read through a provider, so the spill holds those
        // after it.
        let windows = PassWindows::after(None, 1, spill, &SPILLING);
        let pass = Pass::new(&named, frontier, 1, Arc::new(windows), window);
        FirstPass::over(named, feed, stored_size, pass, sizing(window, spacing), Started::Fresh)
    }

    /// A pass named `named` resumed at the last checkpoint of `index`, an
    /// incomplete index a previous pass over the *same* file saved, whose
    /// first frame's header `head` holds, held to `table` where one is given
    /// from the first frame it begins, its windows read through the provider
    /// riding on it and those it places spilled into `spill`, its first read
    /// saying it has started and from which checkpoint.
    ///
    /// **Checked against the file, reading no bytes of it**: an index whose
    /// last checkpoint lies at or past the file's end, or that
    /// `pgdt_zstd_seek` cannot resume, does not describe this file, which
    /// [`open`](crate::open) turns into
    /// [`Recognized::Mismatch`](crate::Recognized::Mismatch).
    pub(crate) fn resumed(
        named: String,
        feed: Feed,
        stored_size: u64,
        index: ZstdIndex,
        head: FrameHead<'_>,
        table: Option<&SeekTable>,
        spill: &Path,
    ) -> Result<ZstdFirstPass> {
        let first = head.descriptor()?;
        let ZstdIndex { index, windows } = index;
        let checkpoints = index.checkpoints();
        let last = *checkpoints.last().expect("an index holds its first checkpoint");
        if last.offset >= stored_size {
            return Err(zstd_error(pgdt_zstd_seek::Error::InvalidIndex {
                reason: "the index's last checkpoint lies past the file's end",
            }));
        }
        let mut window = vec![0u8; last.window_len()];
        if !window.is_empty() {
            let provider = windows.as_ref().ok_or_else(|| {
                Error::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "a zstd index resumed inside a frame was handed in with no window provider",
                ))
            })?;
            provider.read_window(checkpoints.len() - 1, &mut window)?;
        }
        let forward = pgdt_zstd_seek::Forward::resume(&index, &window).map_err(zstd_error)?;
        let forward = held(forward, table);
        let base = checkpoints.len();
        let pass_windows = PassWindows::after(windows, base, spill, &SPILLING);
        let started = Started::Resumed { checkpoint: base - 1, plaintext: last.plaintext };
        let window = index.largest_window().map_or(first.window, |w| w.max(first.window));
        let spacing = index.spacing();
        let pass = Pass::new(&named, Feeding::new(forward), base, Arc::new(pass_windows), window);
        Ok(FirstPass::over(named, feed, stored_size, pass, sizing(window, spacing), started))
    }
}

/// `forward` held to `table`, where one is given.
fn held(
    mut forward: pgdt_zstd_seek::Forward,
    table: Option<&SeekTable>,
) -> pgdt_zstd_seek::Forward {
    if let Some(table) = table {
        forward.check_against(table);
    }
    forward
}

/// What the pass holds inside frames declaring `window`, its units `spacing`
/// apart: one chunk — its two decodes, the frontier and one behind it, and
/// the scratch a read skipping to its first wanted byte decodes into — and,
/// where its frontier leads its reader ([`LEADS`]), that lead, one unit, as
/// its one task.
fn sizing(window: u64, spacing: NonZeroU64) -> Sizing {
    let decode = decode_bytes(window);
    Sizing {
        chunks: 1,
        pass_bytes: 2 * decode + SKIP_SCRATCH as u64,
        decoder_bytes: decode,
        task_bytes: spacing.get(),
        leads: LEADS,
        reader_bytes: decode + SKIP_SCRATCH as u64,
        #[cfg(any(feature = "http", test))]
        piece: PIECE,
        #[cfg(any(feature = "http", test))]
        download_bytes: 2 * PIECE.get(),
    }
}

#[cfg(test)]
mod tests;
