//! What each block of a map is read through, and how a reader leaves it.

use std::sync::Arc;

use pgdt_core::{ArchiveRefusal, Error, Result};
use pgdt_io::{ByteRangeSource, EntryCodec, EntrySource};
use pgdt_model::{
    Archive, ArchiveEntry, ArchiveFormat, ArchiveMethod, BlockStart, DumpIndex, EntryData,
};

use crate::archive::Frontier;

/// **The source whose bytes the offsets of the block starting at `block`
/// count**, in the dump `file` reads, `archive` its map's where it is one:
/// what every reader of a block a map lists reads it through — a back-fill's,
/// its first read's among them, a query's census, a replay's — and what its
/// advice is asked of (`docs/design/decisions.md`, "D299").
///
/// This is `file` for a block of the file itself, and a source of its own for
/// each ask of one an archive's entry holds ([`entry_source`]), whose place the
/// archive states or the pass that read it found.
pub fn block_source(
    file: &Arc<dyn ByteRangeSource>,
    archive: Option<&Archive>,
    block: &BlockStart,
) -> Result<Arc<dyn ByteRangeSource>> {
    let Some(name) = &block.entry else { return Ok(Arc::clone(file)) };
    let archive = archive.expect("a block in an entry is an archive's map's");
    rows_read(archive)?;
    let entry = &archive.entries[name.place as usize];
    match entry.data {
        EntryData::At(start) => Ok(entry_source(file, entry, start)),
        // No block a pass has read is one of these.
        EntryData::Unplaced | EntryData::None | EntryData::Cut => {
            Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(Arc::clone(name))))
        }
    }
}

/// **Refuse an archive whose entries' data nothing reads**: a directory's, a
/// place in whose map is in no file ([`ArchiveFormat::Directory`]), so it is
/// asked before any entry's place is taken.
pub fn rows_read(archive: &Archive) -> Result<()> {
    match archive.format {
        ArchiveFormat::Custom => Ok(()),
        ArchiveFormat::Directory => Err(Error::ArchiveRefused(ArchiveRefusal::DirectoryRows)),
    }
}

/// The source of `entry`, whose data block starts `start` bytes into the
/// archive `file` reads: where `entry` says, or a pass has walked to and not
/// yet told the map ([`Frontier`]).
pub fn entry_source(
    file: &Arc<dyn ByteRangeSource>,
    entry: &ArchiveEntry,
    start: u64,
) -> Arc<EntrySource> {
    let name = Arc::clone(&entry.name);
    Arc::new(EntrySource::new(Arc::clone(file), start, name, codec(entry)))
}

/// What decodes `entry`'s data, where it is compressed.
fn codec(entry: &ArchiveEntry) -> Option<EntryCodec> {
    match entry.method? {
        ArchiveMethod::None => None,
        ArchiveMethod::Gzip => Some(EntryCodec::Gzip),
        ArchiveMethod::Lz4 => Some(EntryCodec::Lz4),
        ArchiveMethod::Zstd => Some(EntryCodec::Zstd),
    }
}

/// **Tell `file` what a reader of the archive it holds, whose map is `index`,
/// holds to decode an entry**, before any run over it is carved, which its
/// source is asked the cost of (`docs/design/decisions.md`, "D306", "D308"):
/// the most any codec takes that its entries holding rows are under, each sized
/// by its first whose place is known. Nothing, where none of them is
/// compressed.
pub(crate) async fn announce_entry_decode(file: &Arc<dyn ByteRangeSource>, index: &DumpIndex) {
    let Some(archive) = index.archive.as_deref() else { return };
    // Nothing decodes one's entries ([`rows_read`]).
    if rows_read(archive).is_err() {
        return;
    }
    let frontier = Frontier::of(index);
    let place = |entry: &ArchiveEntry| match entry.data {
        EntryData::At(start) => Some(start),
        // The first one's data opens the stretch no pass has walked.
        EntryData::Unplaced => {
            let frontier = frontier.filter(|at| *at.entry(index) == entry.name)?;
            Some(frontier.start(index))
        }
        EntryData::None | EntryData::Cut => None,
    };
    // Each codec's first entry, and where it is.
    let mut firsts: Vec<(EntryCodec, &ArchiveEntry, Option<u64>)> = Vec::new();
    for entry in archive.entries.iter().filter(|entry| entry.name.table.is_some()) {
        let Some(codec) = codec(entry) else { continue };
        match firsts.iter_mut().find(|(met, ..)| *met == codec) {
            Some((_, _, Some(_))) => {}
            Some(first) => *first = (codec, entry, place(entry)),
            None => firsts.push((codec, entry, place(entry))),
        }
    }
    let mut most = None;
    for (codec, entry, start) in firsts {
        let first = start.map(|start| (start, Arc::clone(&entry.name)));
        most = most.max(Some(EntrySource::decode_bytes(file, codec, first).await));
    }
    if let Some(most) = most {
        file.hint_entry_decode(most);
    }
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

#[cfg(test)]
mod tests;
