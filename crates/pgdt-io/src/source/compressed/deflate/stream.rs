//! An archive entry's zlib stream, decoded by the forward pass a gzip member is
//! (`docs/design/decisions.md`, "D305").

use pgdt_core::Result;
use pgdt_gzip_seek::Framing;

use super::super::stream::{EntryStream, Fed, NO_CHECKPOINTS};
use super::gzip_error;

/// What its decode holds: the inflater's, and the window a pass hands a
/// checkpoint's out of.
pub(crate) const STREAM_BYTES: u64 =
    pgdt_gzip_seek::DECODER_BYTES + pgdt_gzip_seek::WINDOW_SIZE as u64;

/// A decode from the stream's first byte.
pub(crate) fn entry_stream() -> Result<impl EntryStream + 'static> {
    pgdt_gzip_seek::Forward::new(Framing::Zlib, NO_CHECKPOINTS).map_err(gzip_error)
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
