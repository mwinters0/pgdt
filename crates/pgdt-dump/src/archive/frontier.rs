//! **An archive's map told where its entries are, as a pass finds them** in one
//! that does not say (`docs/design/decisions.md`, "D307"): each entry's data
//! runs to the next one's start, so one place stands between what is known and
//! what is not. **And told how far the file runs**, where its length was not
//! known when it was mapped ([`reach`]; "D315").

use std::sync::Arc;

use pgdt_core::{ChunkPlace, EntryName};
use pgdt_model::{
    Archive, ArchiveFormat, DataBlock, DumpIndex, EntryData, LargeObjectRegion, Span, SpanBody,
    TocHeader,
};

/// **How far an archive's data is placed**: the first entry that is not, whose
/// data starts where the stretch no pass has walked does, every one ahead of it
/// placed and every one past it not.
///
/// It holds positions into the map it was found in ([`Self::of`]), which only
/// it may move.
#[derive(Debug, Clone, Copy)]
pub struct Frontier {
    /// The entry, in the archive's own list.
    entry: usize,
    /// The stretch's span, the entry's block just past it where it holds one.
    span: usize,
}

impl Frontier {
    /// `index`'s, or `None` where it has nothing left to place.
    pub fn of(index: &DumpIndex) -> Option<Self> {
        let unplaced = |entry: &pgdt_model::ArchiveEntry| entry.data == EntryData::Unplaced;
        let entry = index.archive.as_ref()?.entries.iter().position(unplaced)?;
        // Every block past it spans no bytes, at the map's end, which is the
        // stretch's too where nothing has shown the file runs past it.
        let stretch = |span: &Span| matches!(span.body, SpanBody::Unscanned);
        let span = index.spans.iter().rposition(stretch);
        debug_assert!(span.is_some(), "an entry not placed lies in a stretch not read");
        Some(Self { entry, span: span? })
    }

    /// The first entry not placed.
    pub fn entry<'a>(&self, index: &'a DumpIndex) -> &'a Arc<EntryName> {
        &archive(index).entries[self.entry].name
    }

    /// The byte of the file its data block starts at.
    pub fn start(&self, index: &DumpIndex) -> u64 {
        index.spans[self.span].start
    }

    /// Where in `index`'s spans its block is, where it holds a table's rows.
    pub fn block(&self) -> usize {
        self.span + 1
    }

    /// **Its data ends at `end`**, so the next one's starts there: its place and
    /// its span stated in `index`, at the position the stretch was at, and the
    /// frontier past it. `None` is every entry placed, or the file ending there,
    /// which every entry left is past the end of — known only where its length,
    /// `size`, is: otherwise the next walk meets the end ("D315").
    pub fn place(self, index: &mut DumpIndex, end: u64, size: Option<u64>) -> Option<Self> {
        reach(index, end);
        let start = self.start(index);
        let stretch_end = index.spans[self.span].end;
        self.settle(index, end);
        let archive = archive_mut(index);
        archive.entries[self.entry].data = EntryData::At(start);
        let rest = &archive.entries[self.entry + 1..];
        let next = rest.iter().position(|entry| entry.data == EntryData::Unplaced);
        let ends = size.is_some_and(|size| end >= size);
        if let Some(next) = next.filter(|_| !ends) {
            return Some(Self { entry: self.entry + 1 + next, span: self.span + 1 });
        }
        for entry in &mut archive.entries[self.entry + 1..] {
            cut(&mut entry.data);
        }
        index.spans.remove(self.span + 1);
        index.spans[self.span].end = stretch_end;
        None
    }

    /// **The rest of the file is its data and every later entry's**: a whole
    /// tar's large objects, the last of its data (I119), each entry placed
    /// where the first's starts and the one span theirs
    /// (`docs/design/decisions.md`, "D314").
    pub fn place_rest(self, index: &mut DumpIndex) {
        let start = self.start(index);
        let size = index.spans[self.span].end;
        self.settle(index, size);
        index.spans.remove(self.span + 1);
        for entry in &mut archive_mut(index).entries[self.entry..] {
            if entry.data == EntryData::Unplaced {
                entry.data = EntryData::At(start);
            }
        }
    }

    /// Whether every entry from it on holds large objects, which no block of
    /// the map's lies past.
    pub fn objects_alone(&self, index: &DumpIndex) -> bool {
        let rest = &archive(index).entries[self.entry..];
        rest.iter().all(|entry| entry.data != EntryData::Unplaced || entry.name.table.is_none())
    }

    /// **The file ends inside its data**, which `index` then spans the rest of
    /// the file with, every later entry past the end.
    pub fn cut(self, index: &mut DumpIndex) {
        let size = index.spans[self.span].end;
        self.settle(index, size);
        index.spans.remove(self.span + 1);
        for entry in &mut archive_mut(index).entries[self.entry..] {
            cut(&mut entry.data);
        }
    }

    /// Give its data the span from the stretch's start to `end`, the stretch
    /// the rest, just past it.
    fn settle(self, index: &mut DumpIndex, end: u64) {
        let Self { span, .. } = self;
        let name = self.entry(index);
        let start = self.start(index);
        match index.spans.get(span + 1).and_then(entry_of) == Some(name) {
            true => index.spans.swap(span, span + 1),
            // Large objects, which the map lists once they are found.
            false => {
                let objects = Span {
                    database: index.spans[span].database.clone(),
                    toc: stated(index, name.dump_id),
                    body: SpanBody::Data(DataBlock::LargeObjects(LargeObjectRegion {})),
                    ..index.spans[span].clone()
                };
                index.spans.insert(span, objects);
            }
        }
        (index.spans[span].start, index.spans[span].end) = (start, end);
        index.spans[span + 1].start = end;
    }
}

/// **A read enters the chunks of the entry `name` of `index`'s custom archive at
/// `places`**, found as its compressed stream was first read
/// (`docs/design/decisions.md`, "D334"). The archive is copied only where it was
/// told others, a save writing it again then.
pub fn enter_at(index: &mut DumpIndex, name: &EntryName, places: Arc<[ChunkPlace]>) {
    let at = name.place as usize;
    if archive(index).entries[at].places != places {
        archive_mut(index).entries[at].places = places;
    }
}

/// **The file `index` maps runs at least to `end`**: where its map ends short
/// of it, which only one mapped before its length was known does, the span
/// ending the map is stretched there, and each block at the map's end that no
/// place puts there — of an entry not placed yet, or past the file's end —
/// moved with it (`docs/design/decisions.md`, "D315"). Nothing, of a map
/// reaching it or a plain dump's.
pub fn reach(index: &mut DumpIndex, end: u64) {
    let DumpIndex { spans, scanned_through, archive, .. } = index;
    let (Some(archive), old) = (archive.as_deref(), *scanned_through) else { return };
    if end <= old {
        return;
    }
    let floats = |span: &Span| {
        let data = entry_of(span).map(|name| &archive.entries[name.place as usize].data);
        span.start == old && matches!(data, Some(EntryData::Unplaced | EntryData::Cut))
    };
    for span in spans.iter_mut().rev() {
        if floats(span) {
            (span.start, span.end) = (end, end);
            continue;
        }
        debug_assert_eq!(span.end, old, "a map's last span ends where it does");
        span.end = end;
        break;
    }
    *scanned_through = end;
}

/// **The file ends before the data of the entry `name` does**, whose place
/// `index`'s archive states, and so before every later one's, a tar's as a
/// custom archive's; or in a directory its own file is not whole, which
/// condemns no other (`docs/design/decisions.md`, "D312").
pub fn mark_cut(index: &mut DumpIndex, name: &EntryName) {
    let archive = archive_mut(index);
    let at = name.place as usize;
    let to = match archive.format {
        ArchiveFormat::Custom | ArchiveFormat::Tar => archive.entries.len(),
        ArchiveFormat::Directory => at + 1,
    };
    for entry in &mut archive.entries[at..to] {
        cut(&mut entry.data);
    }
}

/// `data` of an entry the file ends ahead of.
fn cut(data: &mut EntryData) {
    if *data != EntryData::None {
        *data = EntryData::Cut;
    }
}

fn archive(index: &DumpIndex) -> &Archive {
    index.archive.as_deref().expect("only an archive has an entry to place")
}

/// Copied on write where another holder shares it.
fn archive_mut(index: &mut DumpIndex) -> &mut Archive {
    Arc::make_mut(index.archive.as_mut().expect("only an archive has an entry to place"))
}

/// The entry whose rows `span` holds.
fn entry_of(span: &Span) -> Option<&Arc<EntryName>> {
    match &span.body {
        SpanBody::Data(DataBlock::Rows(block)) => block.address.entry.as_ref(),
        SpanBody::Data(DataBlock::Unread(block)) => block.start.entry.as_ref(),
        _ => None,
    }
}

/// What the table of contents states of the entry `dump_id`, its own span's.
fn stated(index: &DumpIndex, dump_id: u32) -> Option<TocHeader> {
    let owned = index.spans.iter().filter(|span| span.toc_owned);
    let mut owned = owned.filter_map(|span| span.toc.as_ref());
    owned.find(|toc| toc.dump_id == Some(dump_id)).cloned()
}

#[cfg(test)]
mod tests;
