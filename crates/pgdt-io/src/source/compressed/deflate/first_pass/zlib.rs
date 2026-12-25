//! A zlib stream's first pass, nothing run ahead of its frontier: its end need
//! not be stated, which a gzip file's pass, cut into chunks, has to be told
//! (`docs/design/decisions.md`, "D331").

use std::num::NonZeroU64;
use std::sync::Arc;

use pgdt_core::Result;
use pgdt_gzip_seek::Framing;

use super::super::super::first_pass::serial::{Pass, SKIP_SCRATCH};
use super::super::super::first_pass::{Feed, FirstPass, Named, PassWindows, Sizing, Started};
use super::super::super::window::WindowStore;
use super::super::gzip_error;
use super::serial::Deflate;
use super::{DECODE_BYTES, SPILLING};

/// A zlib stream read by its first pass, building its index as a forward
/// decode reaches each checkpoint.
///
/// **What the frontier hands out is checked at the stream's end**, by the
/// Adler-32 its trailer holds; each parcel's CRC-32 is recorded from the
/// plaintext this pass decodes, and a read behind the frontier inside a closed
/// pallet is compared against it, as [`Pass`] leaves the pallet.
pub(crate) type ZlibFirstPass = FirstPass<Pass<Deflate<pgdt_gzip_seek::Forward>>>;

impl FirstPass<Pass<Deflate<pgdt_gzip_seek::Forward>>> {
    /// A pass from the stream's first byte, placing checkpoints at `store`'s
    /// spacing and keeping their windows in it, its status lines naming the
    /// stream `named`. `end` is where the stream ends, `None` where nothing
    /// states it.
    ///
    /// # Errors
    ///
    /// The inflater's, where it cannot be made.
    pub(crate) fn fresh(
        named: Named,
        feed: Feed,
        end: Option<u64>,
        store: &WindowStore,
    ) -> Result<ZlibFirstPass> {
        Self::spaced(named, feed, end, store.spacing(), store)
    }

    /// [`FirstPass::fresh`], placing checkpoints at `spacing`.
    pub(crate) fn spaced(
        named: Named,
        feed: Feed,
        end: Option<u64>,
        spacing: NonZeroU64,
        store: &WindowStore,
    ) -> Result<ZlibFirstPass> {
        let frontier = pgdt_gzip_seek::Forward::new(Framing::Zlib, spacing).map_err(gzip_error)?;
        // The stream's start is a checkpoint the pass places with its first
        // step, so none is held yet.
        let windows = PassWindows::fresh(0, store, &SPILLING);
        let pass = Pass::new(Deflate::new(), end, frontier, 0, Arc::new(windows));
        Ok(FirstPass::over(named, feed, end, pass, SIZING, Started::Fresh))
    }
}

/// What any pass over a zlib stream holds.
pub(in crate::source::compressed) fn serial_sizing() -> Sizing {
    SIZING
}

/// What the pass holds, running nothing ahead of its frontier: one chunk,
/// and no task.
const SIZING: Sizing = Sizing {
    chunks: 1,
    pass_bytes: 2 * DECODE_BYTES + SKIP_SCRATCH as u64,
    decoder_bytes: DECODE_BYTES,
    task_bytes: 0,
    reader_bytes: DECODE_BYTES + SKIP_SCRATCH as u64,
    #[cfg(any(feature = "http", test))]
    piece: PIECE,
    #[cfg(any(feature = "http", test))]
    download_bytes: 2 * PIECE.get(),
};

/// A fetched download's piece: the input chunk, so the frontier's refill is
/// one piece's rest.
#[cfg(any(feature = "http", test))]
const PIECE: NonZeroU64 = NonZeroU64::new(super::super::INPUT_CHUNK).unwrap();

#[cfg(test)]
mod tests;
