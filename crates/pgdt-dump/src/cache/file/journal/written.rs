//! What of a cache its journal, or the head inside its file, holds already
//! ([`Written`]), and so what of one a save owes the journal.

use std::io::Write as _;
use std::mem::Discriminant;
use std::sync::{Arc, Weak};

use pgdt_core::EntryName;
use pgdt_io::CompressionIndex;
use pgdt_io::internal::IndexTail;
use pgdt_model::{Archive, BlockRecord, DataBlock, DumpIndex, DumpMetadata, Span, SpanBody};

use super::append::{Encoding, Frames, encode};
use super::{Kind, Small, Stated};
use crate::cache::file::{CacheFile, CacheFileRef, StreamIndex};

/// **What was last written of a cache**, kept so a save writes what has changed
/// since and no more: by default of one holding nothing.
///
/// **Told from the map itself, no pass saying what it changed**: a span by its
/// [`Mark`], and what is shared by the allocation it is in, an `Arc` changed by
/// copying on write never the same one while a [`Weak`] is held on it. So a
/// save reads every span's mark, and encodes those that differ.
#[derive(Debug, Default)]
pub(in crate::cache) struct Written {
    stated: Option<Stated>,
    spans: Vec<Mark>,
    metadata: Option<Weak<DumpMetadata>>,
    archive: Option<Weak<Archive>>,
    streams: Vec<(Option<Arc<EntryName>>, CompressionIndex)>,
}

/// **What tells a span from what was last written at its place**: everything a
/// pass changes of one that has joined the map, or puts another there in place
/// of it.
#[derive(Debug)]
struct Mark {
    start: u64,
    end: u64,
    /// Its text is attached once, at the end of the scan that found it.
    text: bool,
    body: Discriminant<SpanBody>,
    block: BlockMark,
}

#[derive(Debug)]
enum BlockMark {
    /// No block no pass has read, nor one read.
    None,
    /// The entry of an archive that lists it, several lying at one place until
    /// each is found.
    Unread(Option<u32>),
    Read(Weak<BlockRecord>),
}

impl Mark {
    fn of(span: &Span) -> Mark {
        let block = match &span.body {
            SpanBody::Data(DataBlock::Rows(block)) => {
                BlockMark::Read(Arc::downgrade(&block.record))
            }
            SpanBody::Data(DataBlock::Unread(block)) => {
                BlockMark::Unread(block.start.entry.as_ref().map(|entry| entry.place))
            }
            _ => BlockMark::None,
        };
        let body = std::mem::discriminant(&span.body);
        Mark { start: span.start, end: span.end, text: span.text.is_some(), body, block }
    }

    /// Whether `span` is what was written but for where it starts and ends.
    fn is_of(&self, span: &Span) -> bool {
        let block = match (&self.block, &span.body) {
            (BlockMark::Read(record), SpanBody::Data(DataBlock::Rows(block))) => {
                same(record, &block.record)
            }
            (BlockMark::Unread(place), SpanBody::Data(DataBlock::Unread(block))) => {
                *place == block.start.entry.as_ref().map(|entry| entry.place)
            }
            (BlockMark::None, SpanBody::Data(DataBlock::Rows(_) | DataBlock::Unread(_))) => false,
            (BlockMark::None, _) => true,
            _ => false,
        };
        block && self.body == std::mem::discriminant(&span.body) && self.text == span.text.is_some()
    }
}

/// Whether `held` is what was written. The [`Weak`] keeps its allocation, so no
/// other is made at its address.
fn same<T>(written: &Weak<T>, held: &Arc<T>) -> bool {
    Weak::as_ptr(written) == Arc::as_ptr(held)
}

/// [`same`], of what may be none.
fn same_where_any<T>(written: &Option<Weak<T>>, held: &Option<Arc<T>>) -> bool {
    match (written, held) {
        (Some(written), Some(held)) => same(written, held),
        (None, None) => true,
        _ => false,
    }
}

/// What one save wrote that was not, to be [taken](Written::take) once the whole
/// of it is in the journal.
#[derive(Debug)]
pub(in crate::cache::file) struct Changes {
    stated: Option<Stated>,
    spans: Vec<(usize, Mark)>,
    len: usize,
    streams: Vec<(Option<Arc<EntryName>>, CompressionIndex)>,
}

impl Written {
    /// `cache`, every part of it written.
    pub(in crate::cache) fn all_of(cache: &CacheFile) -> Written {
        let CacheFile { container_kind, streams, identity, extent: _, calendar_end, index } = cache;
        let stated = Stated {
            container_kind: *container_kind,
            identity: identity.clone(),
            calendar_end: *calendar_end,
        };
        Written { stated: Some(stated), ..Written::map(index, streams) }
    }

    /// [`Written::all_of`] a cache being saved.
    pub(in crate::cache::file) fn whole(cache: &CacheFileRef<'_>) -> Written {
        Written { stated: Some(stated(cache)), ..Written::map(cache.index, &cache.streams) }
    }

    fn map(index: &DumpIndex, streams: &[StreamIndex]) -> Written {
        Written {
            stated: None,
            spans: index.spans.iter().map(Mark::of).collect(),
            metadata: index.metadata.as_ref().map(Arc::downgrade),
            archive: index.archive.as_ref().map(Arc::downgrade),
            streams: streams.iter().map(|s| (s.entry.clone(), s.index.clone())).collect(),
        }
    }

    /// **Write what of `cache` is not written yet to `to`, its save `save`**, as
    /// the frames of it ([`Kind`]), its small state last; each window `cache`'s
    /// streams name is in the cache's file already.
    pub(in crate::cache::file) fn rest(
        &self,
        cache: &CacheFileRef<'_>,
        save: u64,
        to: &mut Frames<'_>,
    ) -> Result<Changes, Encoding> {
        let index = cache.index;
        let stated = Some(stated(cache)).filter(|stated| self.stated.as_ref() != Some(stated));
        if let Some(stated) = &stated {
            to.of(Kind::Stated, stated)?;
        }
        if !same_where_any(&self.metadata, &index.metadata) {
            to.of(Kind::Metadata, &index.metadata)?;
        }
        if !same_where_any(&self.archive, &index.archive) {
            to.of(Kind::Archive, &index.archive)?;
        }
        let mut streams = Vec::new();
        for StreamIndex { entry, index, windows } in &cache.streams {
            let written = self.streams.iter().find(|(of, _)| of == entry).map(|(_, index)| index);
            if written == Some(index) {
                continue;
            }
            let from = written.map_or(0, |written| IndexTail::shared(written, index));
            let tail = IndexTail::of(index, from);
            to.of(Kind::Stream, &(entry, from as u64, tail, windows.get(from..).unwrap_or(&[])))?;
            streams.push((entry.clone(), index.clone()));
        }
        let mut spans = Vec::new();
        for (at, span) in index.spans.iter().enumerate() {
            match self.spans.get(at) {
                Some(mark) if !mark.is_of(span) => to.of(Kind::Span, &(at as u64, span))?,
                Some(mark) if (mark.start, mark.end) != (span.start, span.end) => {
                    to.of(Kind::Moved, &(at as u64, span.start, span.end))?;
                }
                Some(_) => continue,
                None => to.of(Kind::Span, &(at as u64, span))?,
            }
            spans.push((at, Mark::of(span)));
        }
        let small = Small {
            extent: cache.extent,
            spans: index.spans.len() as u64,
            scanned_through: index.scanned_through,
            standard_strings: index.standard_strings,
            line: index.line,
            roles: &index.roles,
            tablespaces: &index.tablespaces,
        };
        to.frame(Kind::Save, |to| {
            to.write_all(&save.to_le_bytes())?;
            encode(to, &small)
        })?;
        Ok(Changes { stated, spans, len: index.spans.len(), streams })
    }

    /// `changes`, of `index`, are written.
    pub(in crate::cache::file) fn take(&mut self, changes: Changes, index: &DumpIndex) {
        let Changes { stated, spans, len, streams } = changes;
        self.stated = stated.or(self.stated.take());
        for (at, mark) in spans {
            // In order, so one past the last is the next.
            match self.spans.get_mut(at) {
                Some(held) => *held = mark,
                None => self.spans.push(mark),
            }
        }
        self.spans.truncate(len);
        self.metadata = index.metadata.as_ref().map(Arc::downgrade);
        self.archive = index.archive.as_ref().map(Arc::downgrade);
        for (entry, index) in streams {
            match self.streams.iter_mut().find(|(of, _)| *of == entry) {
                Some((_, held)) => *held = index,
                None => self.streams.push((entry, index)),
            }
        }
    }
}

fn stated(cache: &CacheFileRef<'_>) -> Stated {
    Stated {
        container_kind: cache.container_kind,
        identity: cache.identity.clone(),
        calendar_end: cache.calendar_end,
    }
}
