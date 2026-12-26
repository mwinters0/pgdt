//! zstd's first pass, the one every codec shares ([`Pass`]) run by the codec-neutral
//! shell ([`FirstPass`]): what it costs, what its own window file's failures
//! say, and what it reads of `pgdt_zstd_seek` and its hooks (`codec.rs`).
//!
//! **The index is the first full pass's by-product**, as a gzip member's is
//! (`docs/design/decisions.md`, "D128", "D286"): a frame states nothing about
//! where its blocks' plaintext lies, so the scan that maps the file is the
//! decode that finds its checkpoints, placed by `pgdt_zstd_seek`'s rule at
//! `CHECKPOINT_SPACING` or twelve of the first frame's declared windows,
//! the larger — a function of the file and its budget ("D319") alone, so a
//! pass resumed from a saved index, which persists both, builds the one an uninterrupted pass
//! builds. Concatenated frames, skippable frames between them, are read by
//! the one pass, a frame's start a checkpoint with no window. A fetched
//! seekable-format file's pass is held to its seek table where the table
//! lists checksums, each frame checked against its own as it ends
//! (`docs/design/decisions.md`, "D292").

use std::sync::Arc;

use pgdt_core::{Error, Result};
use pgdt_zstd_seek::SeekTable;

#[cfg(any(feature = "http", test))]
use super::super::INPUT_CHUNK;
use super::super::first_pass::pass::{Pass, SKIP_SCRATCH};
use super::super::first_pass::{Feed, FirstPass, Named, PassWindows, Sizing, Started};
use super::super::window::{Spilling, WindowStore};
use super::{FrameHead, ZstdIndex, widest_window, zstd_error};

mod codec;

use self::codec::{Zstd, decode_bytes};

/// What a failure of a zstd pass's own window file says it was doing.
const SPILLING: Spilling = Spilling {
    make: "make the file a zstd first pass holds its windows in, in",
    write: "write the file a zstd first pass holds its windows in, in",
    read: "read back the file a zstd first pass holds its windows in, in",
};

/// A fetched download's piece: the input chunk, so the frontier's refill is
/// one piece's rest.
#[cfg(any(feature = "http", test))]
const PIECE: std::num::NonZeroU64 = std::num::NonZeroU64::new(INPUT_CHUNK).unwrap();

/// A zstd file read by its first pass, building its index as a forward
/// decode reaches each checkpoint.
///
/// **What the frontier hands out is checked as the writer's checks are
/// read**: libzstd compares a frame's content checksum and
/// `pgdt_zstd_seek` its stated size at its end, where the frame carries
/// them — of a frame a resumed pass began inside, its stated size alone —
/// and each block decodes
/// to the plaintext its walk read; each parcel's CRC-32 is recorded from the
/// plaintext this pass decodes. A frame
/// carrying no check — every one `pg_dump` writes — has its first pass
/// trusted, but where it is held to a seek table listing its checksum.
/// **A read behind the frontier inside a closed pallet is compared
/// against each parcel's recorded CRC-32** as the decode passes its end, the last
/// as it leaves the pallet or the run's reads complete; one inside the open pallet decodes the frontier's
/// own bytes and is the frontier's to check ([`Pass`]).
pub(crate) type ZstdFirstPass = FirstPass<Zstd>;

impl FirstPass<Zstd> {
    /// A pass from the file's first byte, whose first frame's header `head`
    /// holds, placing parcel starts at `store`'s spacing and checkpoints
    /// there or at twelve of that frame's windows, the larger
    /// (`docs/design/decisions.md`, "D286"), held to `table` where one is given, and
    /// keeping their windows in `store`, its status lines naming the file
    /// `named`. `end` is where its stream ends, `None` where nothing states it.
    ///
    /// # Errors
    ///
    /// The header's refusals ([`FrameHead::descriptor`]), before any decoder
    /// is built.
    pub(crate) fn fresh(
        named: Named,
        feed: Feed,
        end: Option<u64>,
        head: FrameHead<'_>,
        table: Option<&SeekTable>,
        store: &WindowStore,
    ) -> Result<ZstdFirstPass> {
        let first = head.descriptor()?;
        let spacing = pgdt_zstd_seek::spacing(store.spacing(), first.window);
        Ok(Self::spaced(named, feed, end, spacing, first.window, table, store))
    }

    /// [`FirstPass::fresh`] over the stream of an archive's entry, its end
    /// unstated: spaced by its own first frame's window and **charged the
    /// decode the archive's readers are**, `decoder` bytes, so a frame past
    /// that is held to the run's floor wherever it lies, the entry's first
    /// among them (`docs/design/decisions.md`, "D289").
    pub(crate) fn of_entry(
        named: Named,
        feed: Feed,
        head: FrameHead<'_>,
        decoder: u64,
        store: &WindowStore,
    ) -> Result<ZstdFirstPass> {
        let first = head.descriptor()?;
        let spacing = pgdt_zstd_seek::spacing(store.spacing(), first.window);
        let charged = widest_window(0, |window| decode_bytes(window) <= decoder);
        Ok(Self::spaced(named, feed, None, spacing, charged, None, store))
    }

    /// A pass named `named` from the file's first byte, placing parcel starts
    /// and checkpoints at `spacing`, charged frames declaring `window`, held to `table` where
    /// one is given, and keeping their windows in `store`, its first read
    /// saying it has started.
    pub(crate) fn spaced(
        named: Named,
        feed: Feed,
        end: Option<u64>,
        spacing: pgdt_zstd_seek::Spacing,
        window: u64,
        table: Option<&SeekTable>,
        store: &WindowStore,
    ) -> ZstdFirstPass {
        let frontier = held(pgdt_zstd_seek::Forward::new(spacing), table);
        // The file's start, a pass's first checkpoint, is placed with no
        // window and never read through a provider, so the store holds those
        // after it.
        let windows = PassWindows::fresh(1, store, &SPILLING);
        let pass = Pass::new(Zstd::new(named.clone(), window), end, frontier, 1, Arc::new(windows));
        FirstPass::over(named, feed, end, pass, sizing(window), Started::Fresh)
    }

    /// A pass named `named` resumed at the last checkpoint of `index`, an
    /// incomplete index a previous pass over the *same* file saved, whose
    /// first frame's header `head` holds, held to `table` where one is given
    /// from the first frame it begins, its windows read through the provider
    /// riding on it and those it places kept in `store`, its first read
    /// saying it has started and from which checkpoint.
    ///
    /// **Checked against the file, reading no bytes of it**: an index whose
    /// last checkpoint lies at or past the file's end, or whose window
    /// `pgdt_zstd_seek` refuses as no checkpoint's (`InvalidIndex`; one whose
    /// entropy will not load is `KD229`'s), does not describe this file, which
    /// [`open`](crate::open) turns into
    /// [`Recognized::Mismatch`](crate::Recognized::Mismatch). Its body is
    /// lz4's alike, each refusing in its leaf crate's own error; a hook for the
    /// refusal would make the two one.
    pub(crate) fn resumed(
        named: Named,
        feed: Feed,
        stored_size: u64,
        index: ZstdIndex,
        head: FrameHead<'_>,
        table: Option<&SeekTable>,
        store: &WindowStore,
    ) -> Result<ZstdFirstPass> {
        let first = head.descriptor()?;
        let ZstdIndex { index, windows, spend } = index;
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
        let pass_windows = PassWindows::after(windows, base, spend, store, &SPILLING);
        let started = Started::Resumed { checkpoint: base - 1, plaintext: last.plaintext };
        let window = index.largest_window().map_or(first.window, |w| w.max(first.window));
        let codec = Zstd::new(named.clone(), window);
        let pass = Pass::new(codec, Some(stored_size), forward, base, Arc::new(pass_windows));
        Ok(FirstPass::over(named, feed, Some(stored_size), pass, sizing(window), started))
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

/// What the pass holds inside frames declaring `window`, running nothing
/// ahead of its frontier: one chunk, and no task — its two decodes, the
/// frontier and one behind it, and the scratch a read skipping to its first
/// wanted byte decodes into.
pub(in crate::source::compressed) fn sizing(window: u64) -> Sizing {
    let decode = decode_bytes(window);
    Sizing {
        chunks: 1,
        pass_bytes: 2 * decode + SKIP_SCRATCH as u64,
        decoder_bytes: decode,
        task_bytes: 0,
        reader_bytes: decode + SKIP_SCRATCH as u64,
        #[cfg(any(feature = "http", test))]
        piece: PIECE,
        #[cfg(any(feature = "http", test))]
        download_bytes: 2 * PIECE.get(),
    }
}

#[cfg(test)]
mod tests;
