//! What each block of a map is read through.

use std::sync::Arc;

use pgdt_io::ByteRangeSource;
use pgdt_model::BlockStart;

/// **The source whose bytes the offsets of the block starting at `block`
/// count**, in the dump `file` reads: what every reader of a block a map
/// lists reads it through — a back-fill's, its first read's among them, a
/// query's census, a replay's — and what its advice is asked
/// of (`docs/design/decisions.md`, "D299").
///
/// Every block starts in the file itself ([`BlockStart::header`]), so
/// this is `file`.
pub fn block_source(
    file: &Arc<dyn ByteRangeSource>,
    _block: &BlockStart,
) -> Arc<dyn ByteRangeSource> {
    Arc::clone(file)
}
