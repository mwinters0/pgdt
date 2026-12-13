//! What each block of a map is read through, and how a reader leaves it.

use std::sync::Arc;

use pgdt_core::{ArchiveRefusal, EntryName, Error, Result};
use pgdt_io::{ByteRangeSource, EntryCodec, EntrySource};
use pgdt_model::{Archive, ArchiveMethod, BlockStart, EntryData};

/// **The source whose bytes the offsets of the block starting at `block`
/// count**, in the dump `file` reads, `archive` its map's where it is one:
/// what every reader of a block a map lists reads it through — a back-fill's,
/// its first read's among them, a query's census, a replay's — and what its
/// advice is asked of (`docs/design/decisions.md`, "D299").
///
/// This is `file` for a block of the file itself, and a source of its own for
/// each ask of one an archive's entry holds ([`EntrySource`]) — refused where
/// that entry is where the archive does not say.
pub fn block_source(
    file: &Arc<dyn ByteRangeSource>,
    archive: Option<&Archive>,
    block: &BlockStart,
) -> Result<Arc<dyn ByteRangeSource>> {
    let Some(name) = &block.entry else { return Ok(Arc::clone(file)) };
    let archive = archive.expect("a block in an entry is an archive's map's");
    match archive.entries[name.place as usize].data {
        EntryData::At(start) => {
            let (name, codec) = (Arc::clone(name), codec(archive.method));
            Ok(Arc::new(EntrySource::new(Arc::clone(file), start, name, codec)))
        }
        EntryData::Unplaced | EntryData::None => {
            Err(Error::ArchiveRefused(ArchiveRefusal::EntryUnplaced(Arc::clone(name))))
        }
    }
}

/// What decodes an entry of an archive under `method`.
fn codec(method: ArchiveMethod) -> Option<EntryCodec> {
    match method {
        ArchiveMethod::None => None,
        ArchiveMethod::Gzip => Some(EntryCodec::Gzip),
        ArchiveMethod::Lz4 => Some(EntryCodec::Lz4),
        ArchiveMethod::Zstd => Some(EntryCodec::Zstd),
    }
}

/// **Tell `file` what a reader of `archive`, which it holds, holds to decode
/// an entry**, sized by the first holding rows, every entry of one archive
/// being written alike: before any run over it is carved, which its source is
/// asked the cost of (`docs/design/decisions.md`, "D306"). Nothing, where its
/// entries are not compressed.
pub(crate) async fn announce_entry_decode(file: &Arc<dyn ByteRangeSource>, archive: &Archive) {
    let Some(codec) = codec(archive.method) else { return };
    let placed = |data, name: &Arc<EntryName>| match data {
        EntryData::At(start) if name.table.is_some() => Some((start, Arc::clone(name))),
        EntryData::At(_) | EntryData::Unplaced | EntryData::None => None,
    };
    let first = archive.entries.iter().find_map(|entry| placed(entry.data, &entry.name));
    file.hint_entry_decode(EntrySource::decode_bytes(file, codec, first).await);
}

/// How much of what follows an entry's rows is read at a time, all of it two
/// newlines in one `pg_dump` wrote (`docs/design/postgres-invariants.md`,
/// I108).
const READ_OUT: usize = 64 * 1024;

/// **Read on from `end`, where the block starting at `block` does, to the end
/// of `source`, its own**, where the checks its writer left are compared, the
/// rows' last byte lying ahead of them: what a reader that read every row of
/// an entry does before it answers for them, or anything they say is saved
/// (`docs/design/decisions.md`, "D306"). Nothing, for a block of the file
/// itself.
pub async fn read_out(source: &dyn ByteRangeSource, block: &BlockStart, end: u64) -> Result<()> {
    if block.entry.is_none() {
        return Ok(());
    }
    let mut at = end;
    loop {
        match source.read_at_most(at, READ_OUT).await?.len() {
            0 => return Ok(()),
            read => at += read as u64,
        }
    }
}
