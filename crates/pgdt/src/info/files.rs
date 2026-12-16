//! Which file of a directory archive each span of its map is in
//! (`docs/design/decisions.md`, "D309"): the map lays them end to end, and a
//! person is shown the file and the place in it.

use std::collections::{BTreeSet, HashMap};

use pgdt_io::CONTENTS_FILE;
use pgdt_model::{Archive, ArchiveFormat, DumpIndex, EntryData, EntryFile, Span, SpanBody};

/// The files a directory archive's data is in, by its entries' dump IDs, and
/// where each starts in the map, `None` for one not there.
pub(super) struct Files<'a> {
    of: HashMap<u32, (&'a EntryFile, Option<u64>)>,
}

/// Where a span is: its file's name and the bytes of that file it covers,
/// `toc.dat`'s by that name and in its plaintext however it was compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(super) struct FilePlace<'a> {
    pub(super) name: &'a str,
    pub(super) start: u64,
    pub(super) end: u64,
    /// Whether the directory holds no such file.
    pub(super) missing: bool,
}

impl<'a> Files<'a> {
    /// `index`'s, or `None` where it maps one file.
    pub(super) fn of(index: &'a DumpIndex) -> Option<Self> {
        let archive = index.archive.as_deref()?;
        if archive.format != ArchiveFormat::Directory {
            return None;
        }
        let of = archive.entries.iter().filter_map(|entry| {
            let start = match entry.data {
                EntryData::At(start) => Some(start),
                EntryData::None | EntryData::Unplaced | EntryData::Cut => None,
            };
            Some((entry.name.dump_id, (entry.file.as_ref()?, start)))
        });
        Some(Self { of: of.collect() })
    }

    /// The place of `span`, a span of the map's: an entry's data in its file,
    /// and everything else in `toc.dat`, which opens the map.
    pub(super) fn place(&self, span: &Span) -> FilePlace<'a> {
        let data = matches!(span.body, SpanBody::Data(_));
        let dump_id = span.toc.as_ref().filter(|_| data).and_then(|toc| toc.dump_id);
        let Some((file, start)) = dump_id.and_then(|dump_id| self.of.get(&dump_id)) else {
            let Span { start, end, .. } = *span;
            return FilePlace { name: CONTENTS_FILE, start, end, missing: false };
        };
        let (from, missing) = (start.unwrap_or(span.start), file.found.is_none());
        let name = file.found.as_deref().unwrap_or(&file.stated);
        FilePlace { name, start: span.start - from, end: span.end - from, missing }
    }
}

/// How a directory archive's files of rows are compressed, each way once, or
/// `None` where it has none.
pub(super) fn compressions(archive: &Archive) -> Option<String> {
    let rows = archive.entries.iter().filter(|entry| entry.name.table.is_some());
    let methods: BTreeSet<String> =
        rows.filter_map(|entry| entry.method).map(|method| method.to_string()).collect();
    (!methods.is_empty()).then(|| methods.into_iter().collect::<Vec<_>>().join(" and "))
}
