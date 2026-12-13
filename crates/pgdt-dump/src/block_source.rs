//! What each block of a map is read through.

use std::sync::Arc;

use pgdt_io::ByteRangeSource;
use pgdt_model::BlockAddress;

/// **The source whose bytes `block`'s offsets count**, in the dump `file`
/// reads: what every reader of a block a map holds reads it through — a
/// back-fill's, a query's census, a replay's — and what its advice is asked
/// of (`docs/design/decisions.md`, "D299").
///
/// Every address counts in the file itself ([`BlockAddress::header`]), so
/// this is `file`.
pub fn block_source(
    file: &Arc<dyn ByteRangeSource>,
    _block: &BlockAddress,
) -> Arc<dyn ByteRangeSource> {
    Arc::clone(file)
}
