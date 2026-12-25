//! A directory's small `.lz4` file, decoded by the forward pass a dump's is.

use pgdt_core::Result;

use super::super::stream::{EntryStream, Fed, NO_CHECKPOINTS};
use super::lz4_error;

/// A decode from the file's first byte.
pub(crate) fn file_stream() -> impl EntryStream + 'static {
    pgdt_lz4_seek::Forward::new(NO_CHECKPOINTS)
}

impl EntryStream for pgdt_lz4_seek::Forward {
    fn read(&mut self, input: &[u8], out: &mut [u8]) -> Result<Fed> {
        loop {
            let step = pgdt_lz4_seek::Forward::read(self, input, out).map_err(lz4_error)?;
            let fed = Fed { consumed: step.progress.consumed, produced: step.progress.produced };
            if fed != Fed::default() || step.checkpoint.is_none() {
                return Ok(fed);
            }
        }
    }

    fn finish(self: Box<Self>) -> Result<()> {
        pgdt_lz4_seek::Forward::finish(*self).map(drop).map_err(lz4_error)
    }
}
