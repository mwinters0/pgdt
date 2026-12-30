//! What each block of a map is read through, and how a reader leaves it.

use std::sync::Arc;

use pgdt_core::{ChunkPlace, EntryName, Error, Result};
use pgdt_io::{
    ByteRangeSource, CompressedEntry, EntryCharge, EntryCodec, EntryFileSource, EntrySource,
    Extent, FirstRead, MemberSource, OwnedSource,
};
use pgdt_model::{
    Archive, ArchiveEntry, ArchiveFormat, ArchiveMethod, BlockStart, DumpIndex, EntryData,
};

use crate::archive::Frontier;

/// **The source whose bytes the offsets of the block starting at `block`
/// count**, in the dump `file` reads, `archive` its map's where it is one,
/// paired with the owner of what its readers hold, which an entry's source is
/// built over: what every reader of a block a map lists reads it through — a back-fill's,
/// its first read's among them, a query's census, a replay's — and what its
/// advice is asked of (`docs/design/decisions.md`, "D299").
///
/// This is `file` for a block of the file itself, and a source of its own for
/// each ask of one an archive's entry holds ([`entry_source`]), whose place the
/// archive states or the pass that read it found.
pub fn block_source(
    file: &OwnedSource,
    archive: Option<&Archive>,
    block: &BlockStart,
) -> Result<OwnedSource> {
    let Some(name) = &block.entry else { return Ok(file.clone()) };
    let archive = archive.expect("a block in an entry is an archive's map's");
    match archive.entries[name.place as usize].data {
        EntryData::At(start) => Ok(entry_source(file, archive, name, start)?.source()),
        // A block a pass has read is the last of these alone, where a later
        // parse found the file to end ahead of it.
        // deficiency: KD246 — an entry whose damaged chunk length carries the
        // walk past the file's end reads as
        // one the file ends inside, and `mark_cut` marks every later entry cut
        // with it, those a query has read among them, whose rows it then
        // refuses though they read. Only an archive stating its places has a
        // table read ahead of an earlier one. **(c) unowned**; closing it means
        // an entry already read kept as it is.
        EntryData::Unplaced | EntryData::None | EntryData::Cut => {
            Err(Error::ArchiveRefused(archive.cut_refusal(name)))
        }
    }
}

/// What an archive's entry is read through ([`entry_source`]).
pub enum EntryRead {
    /// Its chunks, in a custom archive's one file and not compressed.
    Framed(Arc<EntrySource>),
    /// Its stream, decompressed: a custom archive's chunks', or a file of its
    /// own, in a directory archive's.
    Compressed(Arc<CompressedEntry>),
    /// A file of its own, in a directory archive's, not compressed.
    File(Arc<EntryFileSource>),
    /// Its member, in a tar's one file.
    Member(Arc<MemberSource>),
}

impl EntryRead {
    /// The source its data is read through, its offsets the entry's, with
    /// the owner it was built over.
    pub fn source(&self) -> OwnedSource {
        match self {
            Self::Framed(framed) => OwnedSource::built(Arc::clone(framed)),
            Self::Compressed(entry) => OwnedSource::built(Arc::clone(entry)),
            Self::File(file) => OwnedSource::built(Arc::clone(file)),
            Self::Member(member) => OwnedSource::built(Arc::clone(member)),
        }
    }

    /// The byte of the archive's file just past its data, once a read has met
    /// its end, or a tar's member its header, where that is a place in the file
    /// ([`EntrySource::data_end`], [`CompressedEntry::data_end`],
    /// [`MemberSource::data_end`]).
    pub fn data_end(&self) -> Option<u64> {
        match self {
            Self::Framed(framed) => framed.data_end(),
            Self::Compressed(entry) => entry.data_end(),
            Self::Member(member) => member.data_end(),
            Self::File(_) => None,
        }
    }

    /// Where a read enters the chunks holding its data, a custom archive's, once
    /// one has met its end ([`EntrySource::places`], [`CompressedEntry::places`]).
    pub fn places(&self) -> Option<Arc<[ChunkPlace]>> {
        match self {
            Self::Framed(framed) => framed.places(),
            Self::Compressed(entry) => entry.places(),
            Self::File(_) | Self::Member(_) => None,
        }
    }
}

/// **The source of the entry `name` of `archive`, whose data block starts
/// `start` bytes into the archive `file` reads**, built over the owner of what
/// the archive's readers hold (`docs/design/decisions.md`, "D327"): where the entry says, or a
/// pass has walked to and not yet told the map ([`Frontier`]). A directory's
/// entry is read through its own file, from its first byte, the place laid
/// for it in the map being in no file (`docs/design/decisions.md`, "D309"). One
/// compressed, of either, is read by the compressed source over its stream
/// ("D313", "D334"), told which entry it is here alone. A tar's is read
/// through its member, found from `start` ("D314").
pub fn entry_source(
    file: &OwnedSource,
    archive: &Archive,
    name: &Arc<EntryName>,
    start: u64,
) -> Result<EntryRead> {
    let entry = &archive.entries[name.place as usize];
    let (name, codec) = (Arc::clone(name), entry_codec(entry));
    Ok(match (archive.format, codec) {
        (ArchiveFormat::Custom, None) => {
            EntryRead::Framed(Arc::new(EntrySource::new(file, start, name, &entry.places)))
        }
        (ArchiveFormat::Custom, Some(codec)) => {
            EntryRead::Compressed(Arc::new(CompressedEntry::in_chunks(file, start, name, codec)))
        }
        (ArchiveFormat::Directory, None) => {
            EntryRead::File(Arc::new(EntryFileSource::open(file, found(entry))?))
        }
        (ArchiveFormat::Directory, Some(codec)) => {
            let own = CompressedEntry::open(file, found(entry), name, codec)?;
            EntryRead::Compressed(Arc::new(own))
        }
        // A member is never compressed (I119).
        (ArchiveFormat::Tar, _) => {
            EntryRead::Member(Arc::new(MemberSource::new(file, start, name)))
        }
    })
}

/// The name the file of `entry`, a placed one of a directory archive, was found
/// under.
fn found(entry: &ArchiveEntry) -> &str {
    let found = entry.file.as_ref().and_then(|file| file.found.as_deref());
    found.expect("a placed entry's file was found")
}

/// What decodes `entry`'s data, where it is compressed: in a directory, how
/// its file was found named (`docs/design/decisions.md`, "D308").
pub fn entry_codec(entry: &ArchiveEntry) -> Option<EntryCodec> {
    match entry.method? {
        ArchiveMethod::None => None,
        ArchiveMethod::Gzip => Some(EntryCodec::Gzip),
        ArchiveMethod::Lz4 => Some(EntryCodec::Lz4),
        ArchiveMethod::Zstd => Some(EntryCodec::Zstd),
    }
}

/// **Tell `file` what a reader of the archive it holds, whose map is `index`,
/// is charged for an entry**, before any run over it is carved, which
/// its source is asked the cost of (`docs/design/decisions.md`, "D306", "D308"):
/// the most any codec takes that its entries holding rows are under, each sized
/// by its first whose place is known, read over the archive's owner; and the
/// framed bytes a custom archive's uncompressed one is taken out of ("D335").
/// Nothing, where every one is a run of a file's own bytes. Each compressed entry
/// is told beside it, by the bytes it is stored in and a directory's file by its
/// first pass's reaches too, for how many workers their first reads allow ("D336").
pub(crate) async fn announce_entry_charge(file: &OwnedSource, index: &DumpIndex) {
    let Some(archive) = index.archive.as_deref() else { return };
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
        let Some(codec) = entry_codec(entry) else { continue };
        match firsts.iter_mut().find(|(met, ..)| *met == codec) {
            Some((_, _, Some(_))) => {}
            Some(first) => *first = (codec, entry, place(entry)),
            None => firsts.push((codec, entry, place(entry))),
        }
    }
    let mut most = EntryCharge::default();
    let framed = |entry: &ArchiveEntry| {
        entry.name.table.is_some() && entry.method == Some(ArchiveMethod::None)
    };
    if archive.format == ArchiveFormat::Custom && archive.entries.iter().any(framed) {
        most = EntrySource::charge();
    }
    for (codec, entry, start) in firsts {
        let own = start.map(|start| entry_source(file, archive, &entry.name, start));
        most = most.most(match own {
            Some(Ok(EntryRead::Compressed(own))) => {
                let (entries, longest) = match archive.format {
                    ArchiveFormat::Directory => {
                        let files = stored(file, archive, codec).await;
                        let longest = files.iter().map(|(_, stored)| *stored).max();
                        (files, longest.unwrap_or(0))
                    }
                    // No pass over one asks how long it is.
                    ArchiveFormat::Custom => (within_chunks(file, index, codec).await, 0),
                    ArchiveFormat::Tar => (Vec::new(), 0),
                };
                let first_read = |(name, stored)| {
                    let own_file = archive.format == ArchiveFormat::Directory;
                    let reaches = if own_file { codec.pass_reaches(stored) } else { 1 };
                    (name, FirstRead { stored, reaches })
                };
                file.dump().expect_first_reads(entries.into_iter().map(first_read));
                own.charge(longest).await.unwrap_or_default()
            }
            // Of one that does not open, the read of its rows says why, and the
            // others' are charged.
            Some(_) | None => CompressedEntry::least_charge(codec),
        });
    }
    if most != EntryCharge::default() {
        file.dump().set_entry_charge(most);
    }
}

/// Each entry of rows under `codec` and how many bytes its file is stored in,
/// in the directory archive `file` reads: a `stat` for each name a file could
/// have, one not found left out, and none answered where any fails otherwise.
async fn stored(
    file: &OwnedSource,
    archive: &Archive,
    codec: EntryCodec,
) -> Vec<(Arc<EntryName>, u64)> {
    let rows = archive.entries.iter().filter(|entry| entry.name.table.is_some());
    let named = rows.filter(|entry| entry_codec(entry) == Some(codec));
    let (entries, names): (Vec<_>, Vec<_>) =
        named.filter_map(|entry| Some((&entry.name, entry.file.as_ref()?.stated.clone()))).unzip();
    let directory = file.dump().directory().expect("a directory archive is a directory's");
    let files = directory.find(names).await.unwrap_or_default();
    let found = entries.into_iter().zip(files);
    found.filter_map(|(name, found)| Some((Arc::clone(name), found?.stored_size))).collect()
}

/// Each entry of rows under `codec` of the custom archive `file` reads, whose map is
/// `index`, and how many bytes of it hold the entry, its chunks' framing among them:
/// from where it starts to where the next placed one does, or to the file's end. **One
/// not placed is anywhere past those that are**, so could be all of that.
async fn within_chunks(
    file: &OwnedSource,
    index: &DumpIndex,
    codec: EntryCodec,
) -> Vec<(Arc<EntryName>, u64)> {
    let Some(archive) = index.archive.as_deref() else { return Vec::new() };
    let size = file.extent().await.ok().and_then(Extent::exact).unwrap_or(u64::MAX);
    let unplaced = Frontier::of(index).map(|frontier| frontier.start(index));
    let placed = archive.entries.iter().filter_map(|entry| match entry.data {
        EntryData::At(start) => Some(start),
        EntryData::Unplaced | EntryData::None | EntryData::Cut => None,
    });
    let mut starts: Vec<u64> = placed.chain(unplaced).collect();
    starts.sort_unstable();
    let held = |entry: &ArchiveEntry| {
        let (start, end) = match entry.data {
            EntryData::At(start) => {
                let next = starts.partition_point(|other| *other <= start);
                (start, starts.get(next).copied().unwrap_or(size))
            }
            EntryData::Unplaced => (unplaced?, size),
            EntryData::None | EntryData::Cut => return None,
        };
        Some((Arc::clone(&entry.name), end.saturating_sub(start)))
    };
    let rows = archive.entries.iter().filter(|entry| entry.name.table.is_some());
    rows.filter(|entry| entry_codec(entry) == Some(codec)).filter_map(held).collect()
}

/// **Whether the file `source` reads, a directory's entry's holding
/// `INSERT`s, goes on past `end`, where the last of them does, with the two
/// newlines `pg_dump` ends them with** (`docs/design/postgres-invariants.md`,
/// I108): a file cut on a statement's end lacks them, and nothing else says it
/// is short.
// deficiency: KD266 — one of the two is enough, and a file ending at the first
// is refused here. `pg_dump` writes both after the last statement (I108) and
// begins no statement with a newline, so where `end` is followed by one newline
// every statement was written; a file cut between two statements has none
// there. `pg_restore` restores such a file whole, and a `COPY` file short of
// the blank lines after its `\.` is read. Accepting it must hold that newline
// to be the file's last byte: followed by anything but the second, it is no cut
// of a file `pg_dump` wrote. **(c) unowned**; promoted by a user with such a file.
pub async fn inserts_whole(source: &dyn ByteRangeSource, end: u64) -> Result<bool> {
    Ok(source.read_at_most(end, 2).await?[..] == *b"\n\n")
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
