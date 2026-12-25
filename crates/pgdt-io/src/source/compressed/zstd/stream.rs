//! A directory's small `.zst` file, decoded by the forward pass a dump's is.

use pgdt_core::Result;

use super::super::stream::{EntryStream, Fed, NO_CHECKPOINTS};
use super::zstd_error;

/// A decode from the file's first byte.
pub(crate) fn file_stream() -> impl EntryStream + 'static {
    pgdt_zstd_seek::Forward::new(pgdt_zstd_seek::Spacing::uniform(NO_CHECKPOINTS))
}

impl EntryStream for pgdt_zstd_seek::Forward {
    fn read(&mut self, input: &[u8], out: &mut [u8]) -> Result<Fed> {
        loop {
            let step = pgdt_zstd_seek::Forward::read(self, input, out).map_err(zstd_error)?;
            let fed = Fed { consumed: step.progress.consumed, produced: step.progress.produced };
            if fed != Fed::default() || step.parcel_start.is_none() {
                return Ok(fed);
            }
        }
    }

    fn finish(self: Box<Self>) -> Result<()> {
        pgdt_zstd_seek::Forward::finish(*self).map(drop).map_err(zstd_error)
    }
}
