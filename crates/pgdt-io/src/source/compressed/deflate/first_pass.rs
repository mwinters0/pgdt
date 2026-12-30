//! gzip's first passes, a gzip file's and a zlib stream's: the pass every
//! codec shares ([`Pass`]) over what it reads of `pgdt_gzip_seek`
//! (`codec.rs`), the file's with tasks run ahead of its frontier (`ahead.rs`),
//! the stream's with none (`zlib.rs`).
//!
//! **The index is the first full pass's by-product**
//! (`docs/design/decisions.md`, "D128"): a single
//! member states nothing about its own interior, so the scan that maps the
//! file is the decode that finds its checkpoints, placed by `pgdt_gzip_seek`'s rule
//! at `CHECKPOINT_SPACING` — a function of the file and its budget ("D319")
//! alone, so a pass resumed from a saved index builds the one an uninterrupted pass builds.
//! A fetched BGZF file is read here too, the rule coalescing its members as
//! the local arm's walk does (`docs/design/decisions.md`, "D116").
//!
//! **The frontier is `pgdt_gzip_seek`'s parallel pass**, which runs reaches of
//! the file ahead of it on as many of the caller's threads as its parallelism
//! allows, lifting the inflate but not the scan (`ahead.rs`), a fetched
//! file's tasks and frontier reading the shell's one download of it.

use std::num::NonZeroU64;
use std::sync::Arc;

use pgdt_core::{Error, Result};

use super::super::first_pass::pass::{Pass, SKIP_SCRATCH};
use super::super::first_pass::{Feed, FirstPass, Named, PassWindows, Sizing, Started};
use super::super::window::{Spilling, WindowStore};
use super::{GzipIndex, INPUT_CHUNK, gzip_error};

mod ahead;
mod codec;
mod zlib;

use self::ahead::{Frontier, Reaches};
use self::codec::Deflate;
pub(crate) use self::zlib::ZlibFirstPass;
pub(in crate::source::compressed) use self::zlib::serial_sizing;

/// What a failure of a gzip pass's own window file says it was doing.
const SPILLING: Spilling = Spilling {
    make: "make the file a gzip first pass holds its windows in, in",
    write: "write the file a gzip first pass holds its windows in, in",
    read: "read back the file a gzip first pass holds its windows in, in",
};

/// What one forward decode of the pass holds besides the plaintext it hands
/// out: the inflater and its window, the window copy a checkpoint is read out
/// of, and the compressed input chunk. The parallel frontier keeps 32 KiB of
/// history beside those, which leaves its inflater's code tables unbilled.
///
/// Deficiency register: `deficiency: KD152` — a fetched frontier's input is
/// the rest of the download's piece it stands in (`Download::read_frontier`),
/// up to a reach, where this charges `INPUT_CHUNK`: a fetched first pass holds
/// up to a reach less an input chunk that no term names, the download's own
/// term billing the piece and not this copy of it. **(c) unowned**; promoted
/// by a reading of a fetched first pass's resident.
const DECODE_BYTES: u64 =
    pgdt_gzip_seek::DECODER_BYTES + pgdt_gzip_seek::WINDOW_SIZE as u64 + INPUT_CHUNK;

/// What the pass holds besides the plaintext it hands out: its two decodes —
/// the frontier and one behind it, a forward decode at most — and the scratch
/// a read skipping to its first wanted byte decodes into.
const PASS_BYTES: u64 = 2 * DECODE_BYTES + SKIP_SCRATCH as u64;

/// A gzip file read by its first pass, building its index as a forward
/// decode reaches each checkpoint.
///
/// **What the frontier hands out is checked at the member's end**, as every
/// byte of a single member is: its trailer is the only check the file carries,
/// the parcels' own CRC-32s being recorded from the plaintext this pass decodes.
/// A pass stopped short of it has compared nothing, and a later pass resumed
/// from its index compares the member's trailer against those recorded values
/// combined, so a corrupted prefix is still refused at the end. **A read
/// behind the frontier inside a closed pallet is compared against each
/// parcel's recorded CRC-32**, or its members' trailers where it is whole BGZF
/// members, as the decode passes its end, the last as it leaves the pallet or
/// the run's reads complete; one inside the open pallet decodes the frontier's own bytes and is
/// the frontier's to check, and is left once the frontier closes that pallet,
/// the next read there decoding the closed pallet ([`Pass`]).
pub(crate) type GzipFirstPass = FirstPass<Deflate<Frontier>>;

/// **A first pass over the gzip file at `path` from its first byte**, its
/// checkpoints `spacing` plaintext bytes apart and its tasks' reaches `reach`
/// compressed ones: what a test reads a small file by several tasks through.
///
/// # Panics
///
/// Where `path` does not open: a test's fixture, not a reader's input.
#[cfg(feature = "test-support")]
pub fn first_pass_cut(
    path: &std::path::Path,
    spacing: NonZeroU64,
    reach: NonZeroU64,
) -> crate::OwnedSource {
    let (feed, stored) = (Feed::file(path).unwrap(), std::fs::metadata(path).unwrap().len());
    let reaches = Reaches { bytes: reach, ..Reaches::SHIPPED };
    let store = WindowStore::default();
    GzipFirstPass::cut("gzip".into(), feed, stored, spacing, reaches, &store).unwrap().into()
}

/// What a pass over a file `stored_size` bytes long holds, cut as it ships.
pub(in crate::source::compressed) fn shipped_sizing(stored_size: u64) -> Sizing {
    sizing(Reaches::SHIPPED, stored_size)
}

impl FirstPass<Deflate<Frontier>> {
    /// A pass from the file's first byte, placing checkpoints at
    /// `store`'s spacing and keeping their windows in it, its
    /// status lines naming the file `named`.
    pub(crate) fn fresh(
        named: Named,
        feed: Feed,
        stored_size: u64,
        store: &WindowStore,
    ) -> Result<GzipFirstPass> {
        Self::spaced(named, feed, stored_size, store.spacing(), store)
    }

    /// A pass named `named` from the file's first byte, placing checkpoints
    /// at `spacing` and keeping their windows in `store`, its first read
    /// saying it has started, or an entry's the first past `spacing`.
    pub(crate) fn spaced(
        named: Named,
        feed: Feed,
        stored_size: u64,
        spacing: NonZeroU64,
        store: &WindowStore,
    ) -> Result<GzipFirstPass> {
        Self::cut(named, feed, stored_size, spacing, Reaches::SHIPPED, store)
    }

    /// [`FirstPass::spaced`], cutting the file as `reaches` says for the
    /// tasks run ahead of the frontier.
    fn cut(
        named: Named,
        feed: Feed,
        stored_size: u64,
        spacing: NonZeroU64,
        reaches: Reaches,
        store: &WindowStore,
    ) -> Result<GzipFirstPass> {
        let mut pass =
            pgdt_gzip_seek::Parallel::new(spacing, reaches.bytes, reaches.limit, stored_size)
                .map_err(gzip_error)?;
        pass.set_lead(reaches.lead);
        let windows = PassWindows::fresh(0, store, &SPILLING);
        let frontier = Frontier::new(pass, stored_size);
        let pass = Pass::new(Deflate::new(), Some(stored_size), frontier, 0, Arc::new(windows));
        let sizing = sizing(reaches, stored_size);
        Ok(FirstPass::over(named, feed, Some(stored_size), pass, sizing, Started::Fresh))
    }

    /// A pass named `named` resumed at the last checkpoint of `index`, an
    /// incomplete index a previous pass over the *same* file saved, its
    /// windows read through the provider riding on it and those it places
    /// kept in `store`, its first read saying it has started and from
    /// which checkpoint, or an entry's the first past the store's spacing.
    ///
    /// **Checked against the file, reading no bytes of it**: an index whose
    /// last checkpoint lies at or past the file's end, or that `pgdt_gzip_seek`
    /// cannot resume, does not describe this file, which
    /// [`open`](crate::open) turns into
    /// [`Recognized::Mismatch`](crate::Recognized::Mismatch).
    pub(crate) fn resumed(
        named: Named,
        feed: Feed,
        stored_size: u64,
        index: GzipIndex,
        store: &WindowStore,
    ) -> Result<GzipFirstPass> {
        Self::resumed_cut(named, feed, stored_size, index, Reaches::SHIPPED, store)
    }

    /// [`FirstPass::resumed`], cutting the file as `reaches` says.
    fn resumed_cut(
        named: Named,
        feed: Feed,
        stored_size: u64,
        index: GzipIndex,
        reaches: Reaches,
        store: &WindowStore,
    ) -> Result<GzipFirstPass> {
        let GzipIndex { index, windows, spend } = index;
        let checkpoints = index.checkpoints();
        let last = *checkpoints.last().expect("an index holds its first checkpoint");
        if last.bit / 8 >= stored_size {
            return Err(gzip_error(pgdt_gzip_seek::Error::InvalidIndex {
                reason: "the index's last checkpoint lies past the file's end",
            }));
        }
        let mut window = vec![0u8; last.window_len()];
        if !window.is_empty() {
            let provider = windows.as_ref().ok_or_else(|| {
                Error::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "a gzip index resumed inside a member was handed in with no window provider",
                ))
            })?;
            provider.read_window(checkpoints.len() - 1, &mut window)?;
        }
        let mut pass = pgdt_gzip_seek::Parallel::resume(
            &index,
            &window,
            reaches.bytes,
            reaches.limit,
            stored_size,
        )
        .map_err(gzip_error)?;
        pass.set_lead(reaches.lead);
        // A pass resumed at a member start places that checkpoint again.
        let placed = checkpoints.len() - usize::from(last.start == pgdt_gzip_seek::Start::Member);
        let base = checkpoints.len();
        let pass_windows = PassWindows::after(windows, base, spend, store, &SPILLING);
        let frontier = Frontier::new(pass, stored_size);
        let started = Started::Resumed { checkpoint: base - 1, plaintext: last.plaintext };
        let end = Some(stored_size);
        let pass = Pass::new(Deflate::new(), end, frontier, placed, Arc::new(pass_windows));
        let sizing = sizing(reaches, stored_size);
        Ok(FirstPass::over(named, feed, Some(stored_size), pass, sizing, started))
    }
}

/// What a pass cutting a file `stored_size` bytes long as `reaches` says
/// holds, and how far it runs ahead.
fn sizing(reaches: Reaches, stored_size: u64) -> Sizing {
    Sizing {
        reaches: reaches.count(stored_size),
        pass_bytes: PASS_BYTES,
        decoder_bytes: DECODE_BYTES,
        task_bytes: reaches.task_bytes(),
        taking_bytes: reaches.taking_bytes(),
        #[cfg(any(feature = "http", test))]
        piece: reaches.bytes,
        #[cfg(any(feature = "http", test))]
        download_bytes: reaches.download_bytes(),
    }
}

#[cfg(test)]
mod tests;
