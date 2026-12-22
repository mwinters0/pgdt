//! What each block of a map is read through, and how a reader leaves it.

use std::sync::Arc;

use pgdt_core::{EntryName, Error, Result};
use pgdt_io::{ByteRangeSource, EntryCodec, EntryFileSource, EntrySource, Holdings, MemberSource};
use pgdt_model::{
    Archive, ArchiveEntry, ArchiveFormat, ArchiveMethod, BlockStart, DumpIndex, EntryData,
};

use crate::archive::Frontier;

/// **The source whose bytes the offsets of the block starting at `block`
/// count**, in the dump `file` reads, `archive` its map's where it is one and
/// `holdings` what its readers hold, which an entry's source is built over:
/// what every reader of a block a map lists reads it through — a back-fill's,
/// its first read's among them, a query's census, a replay's — and what its
/// advice is asked of (`docs/design/decisions.md`, "D299").
///
/// This is `file` for a block of the file itself, and a source of its own for
/// each ask of one an archive's entry holds ([`entry_source`]), whose place the
/// archive states or the pass that read it found.
pub fn block_source(
    file: &Arc<dyn ByteRangeSource>,
    holdings: &Holdings,
    archive: Option<&Archive>,
    block: &BlockStart,
) -> Result<Arc<dyn ByteRangeSource>> {
    let Some(name) = &block.entry else { return Ok(Arc::clone(file)) };
    let archive = archive.expect("a block in an entry is an archive's map's");
    match archive.entries[name.place as usize].data {
        EntryData::At(start) => Ok(entry_source(file, holdings, archive, name, start)?.source()),
        // A block a pass has read is the last of these alone, where a later
        // parse found the file to end ahead of it.
        // deficiency: KD246 — an entry whose chunk lengths are damaged reads as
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
    /// Its chunks, in the archive's one file.
    Framed(Arc<EntrySource>),
    /// A file of its own, in a directory archive's: an [`EntryFileSource`], or
    /// an [`EntrySource`] decoding one.
    File(Arc<dyn ByteRangeSource>),
    /// Its member, in a tar's one file.
    Member(Arc<MemberSource>),
}

impl EntryRead {
    /// The source its data is read through, its offsets the entry's.
    pub fn source(&self) -> Arc<dyn ByteRangeSource> {
        match self {
            Self::Framed(framed) => Arc::clone(framed) as _,
            Self::File(file) => Arc::clone(file),
            Self::Member(member) => Arc::clone(member) as _,
        }
    }

    /// The byte of the archive's file just past its data, once a read has met
    /// its end, or a tar's member its header, where that is a place in the file ([`EntrySource::data_end`],
    /// [`MemberSource::data_end`]).
    pub fn data_end(&self) -> Option<u64> {
        match self {
            Self::Framed(framed) => framed.data_end(),
            Self::Member(member) => member.data_end(),
            Self::File(_) => None,
        }
    }
}

/// **The source of the entry `name` of `archive`, whose data block starts
/// `start` bytes into the archive `file` reads**, built over `holdings`, what
/// the archive's readers hold (`docs/design/decisions.md`, "D327"): where the entry says, or a
/// pass has walked to and not yet told the map ([`Frontier`]). A directory's
/// entry is read through its own file, from its first byte, the place laid
/// for it in the map being in no file (`docs/design/decisions.md`, "D309"),
/// and decoded from there where it is compressed ("D313"). A tar's is read
/// through its member, found from `start` ("D314").
pub fn entry_source(
    file: &Arc<dyn ByteRangeSource>,
    holdings: &Holdings,
    archive: &Archive,
    name: &Arc<EntryName>,
    start: u64,
) -> Result<EntryRead> {
    let entry = &archive.entries[name.place as usize];
    match archive.format {
        ArchiveFormat::Custom => {
            let (file, name, codec) = (Arc::clone(file), Arc::clone(name), entry_codec(entry));
            let framed = EntrySource::new(file, start, name, codec, holdings);
            return Ok(EntryRead::Framed(Arc::new(framed)));
        }
        ArchiveFormat::Tar => {
            let member = MemberSource::new(Arc::clone(file), start, Arc::clone(name));
            return Ok(EntryRead::Member(Arc::new(member)));
        }
        ArchiveFormat::Directory => {}
    }
    let own: Arc<dyn ByteRangeSource> = Arc::new(entry_file(file, holdings, entry)?);
    Ok(EntryRead::File(match entry_codec(entry) {
        None => own,
        Some(codec) => Arc::new(EntrySource::in_file(own, Arc::clone(name), codec, holdings)),
    }))
}

/// The file of the directory archive `file` reads holding `entry`'s data, a
/// placed one's, opened over `holdings`.
fn entry_file(
    file: &Arc<dyn ByteRangeSource>,
    holdings: &Holdings,
    entry: &ArchiveEntry,
) -> Result<EntryFileSource> {
    let found = entry.file.as_ref().and_then(|file| file.found.as_deref());
    let found = found.expect("a placed entry's file was found");
    EntryFileSource::open(Arc::clone(file), found, holdings)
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
/// holds to decode an entry**, before any run over it is carved, which its
/// source is asked the cost of (`docs/design/decisions.md`, "D306", "D308"):
/// the most any codec takes that its entries holding rows are under, each sized
/// by its first whose place is known, read over `holdings`. Nothing, where
/// none of them is compressed.
pub(crate) async fn announce_entry_decode(
    file: &Arc<dyn ByteRangeSource>,
    holdings: &Holdings,
    index: &DumpIndex,
) {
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
    let mut most = None;
    for (codec, entry, start) in firsts {
        // Its stream, undecoded: a directory's own file from its first byte.
        let stream: Option<Arc<dyn ByteRangeSource>> = match (start, archive.format) {
            (None, _) => None,
            (Some(_), ArchiveFormat::Directory) => {
                entry_file(file, holdings, entry).ok().map(|own| Arc::new(own) as _)
            }
            (Some(start), ArchiveFormat::Custom) => {
                let name = Arc::clone(&entry.name);
                Some(Arc::new(EntrySource::new(Arc::clone(file), start, name, None, holdings)))
            }
            // Its members are never compressed (I119).
            (Some(_), ArchiveFormat::Tar) => None,
        };
        most = most.max(Some(EntrySource::decode_bytes(codec, stream.as_deref()).await));
    }
    if let Some(most) = most {
        file.hint_entry_decode(most);
    }
}

/// **Whether the file `source` reads, a directory's entry's holding
/// `INSERT`s, goes on past `end`, where the last of them does, with the two
/// newlines `pg_dump` ends them with** (`docs/design/postgres-invariants.md`,
/// I108): a file cut on a statement's end lacks them, and nothing else says it
/// is short.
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
