//! An archive entry's deflate stream, a custom archive's a zlib stream decoded
//! by the forward pass a gzip member is (`docs/design/decisions.md`, "D305"),
//! and a directory's file a gzip file.

use pgdt_core::Result;
use pgdt_gzip_seek::Framing;

use super::super::stream::{EntryStream, Fed, HeldIn, NO_CHECKPOINTS};
use super::gzip_error;

/// What its decode holds: the inflater's, and the window a pass hands a
/// checkpoint's out of.
pub(crate) const STREAM_BYTES: u64 =
    pgdt_gzip_seek::DECODER_BYTES + pgdt_gzip_seek::WINDOW_SIZE as u64;

/// A decode from the first byte of a stream held in `held`.
// deficiency: KD243 — `pg_restore` reads a directory's `.gz` file through
// zlib's `gzread`, which ignores whatever follows a gzip stream that is no
// member's header and copies a file that is no gzip at all as it is (`zlib.h`,
// `gzread`). This decode, a small file's, and the first pass over a table's
// refuse both, as damage of the entry. Reading them
// would take a framing that ends at the first non-member and one that falls
// back to the plain bytes, beside the walk of a file's suffix. **(c) unowned**;
// promoted by a user with such a directory.
pub(crate) fn entry_stream(held: HeldIn) -> Result<impl EntryStream + 'static> {
    let framing = match held {
        HeldIn::Chunks => Framing::Zlib,
        HeldIn::File => Framing::Gzip,
    };
    pgdt_gzip_seek::Forward::new(framing, NO_CHECKPOINTS).map_err(gzip_error)
}

impl EntryStream for pgdt_gzip_seek::Forward {
    fn position(&self) -> u64 {
        pgdt_gzip_seek::Forward::position(self)
    }

    fn read(&mut self, input: &[u8], out: &mut [u8]) -> Result<Fed> {
        loop {
            let step = pgdt_gzip_seek::Forward::read(self, input, out).map_err(gzip_error)?;
            let fed = Fed { consumed: step.progress.consumed, produced: step.progress.produced };
            if fed != Fed::default() || step.checkpoint.is_none() {
                return Ok(fed);
            }
        }
    }

    fn finish(self: Box<Self>) -> Result<()> {
        pgdt_gzip_seek::Forward::finish(*self).map(drop).map_err(gzip_error)
    }
}
