//! What each block of a map is read through.

use std::sync::Arc;

use pgdt_core::{ArchiveRefusal, Error, Result};
use pgdt_io::ByteRangeSource;
use pgdt_model::BlockStart;

/// **The source whose bytes the offsets of the block starting at `block`
/// count**, in the dump `file` reads: what every reader of a block a map
/// lists reads it through — a back-fill's, its first read's among them, a
/// query's census, a replay's — and what its advice is asked
/// of (`docs/design/decisions.md`, "D299").
///
/// This is `file` for a block of the file itself, and refused for one an
/// archive's entry holds, whose data nothing here reads.
pub fn block_source(
    file: &Arc<dyn ByteRangeSource>,
    block: &BlockStart,
) -> Result<Arc<dyn ByteRangeSource>> {
    match &block.entry {
        None => Ok(Arc::clone(file)),
        Some(entry) => Err(Error::ArchiveRefused(ArchiveRefusal::Entry(Arc::clone(entry)))),
    }
}
