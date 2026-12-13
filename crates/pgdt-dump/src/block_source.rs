//! What each block of a map is read through.

use std::sync::Arc;

use pgdt_core::{ArchiveRefusal, Error, Result};
use pgdt_io::{ByteRangeSource, EntrySource};
use pgdt_model::{Archive, ArchiveMethod, BlockStart, EntryData};

/// **The source whose bytes the offsets of the block starting at `block`
/// count**, in the dump `file` reads, `archive` its map's where it is one:
/// what every reader of a block a map lists reads it through — a back-fill's,
/// its first read's among them, a query's census, a replay's — and what its
/// advice is asked of (`docs/design/decisions.md`, "D299").
///
/// This is `file` for a block of the file itself, and a source of its own for
/// each ask of one an archive's entry holds ([`EntrySource`]) — refused where
/// that entry is compressed, or is where the archive does not say.
pub fn block_source(
    file: &Arc<dyn ByteRangeSource>,
    archive: Option<&Archive>,
    block: &BlockStart,
) -> Result<Arc<dyn ByteRangeSource>> {
    let Some(name) = &block.entry else { return Ok(Arc::clone(file)) };
    let archive = archive.expect("a block in an entry is an archive's map's");
    let entry = &archive.entries[name.place as usize];
    let refused = match (archive.method, entry.data) {
        (ArchiveMethod::Gzip | ArchiveMethod::Lz4 | ArchiveMethod::Zstd, _) => {
            ArchiveRefusal::EntryCompressed(Arc::clone(name))
        }
        (ArchiveMethod::None, EntryData::At(start)) => {
            return Ok(Arc::new(EntrySource::new(Arc::clone(file), start, name.dump_id)));
        }
        (ArchiveMethod::None, EntryData::Unplaced | EntryData::None) => {
            ArchiveRefusal::EntryUnplaced(Arc::clone(name))
        }
    };
    Err(Error::ArchiveRefused(refused))
}
