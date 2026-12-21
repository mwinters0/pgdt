//! A journal read back: how much of one is whole ([`Found`]), and the cache its
//! saves come to ([`Replayed`]).

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufRead as _, BufReader, ErrorKind, Read};
use std::os::unix::fs::FileExt;
use std::sync::Arc;

use pgdt_core::EntryName;
use pgdt_core::internal::StatisticsScope;
use pgdt_io::WindowPlace;
use pgdt_io::internal::IndexTail;
use pgdt_model::{Archive, DataBlock, DumpIndex, DumpMetadata, Span, SpanBody};

use super::append::opening_crc;
use super::{FRAME_CRC, FRAME_HEAD, Kind, Small, Stated, decoded, frame_crc, holds};
use crate::cache::file::layout::{PREFIX_LEN, Upon, Version, prefix};
use crate::cache::file::{CacheFile, StreamIndex};

/// How much of a journal is read at a time.
const READ: usize = 256 * 1024;

/// A journal beside a cache, as far as its frames' CRC-32s say.
#[derive(Debug)]
pub(in crate::cache::file) struct Found {
    file: File,
    /// The cache it names, and the save its frames go over.
    version: Version,
    /// Where the head they go over is, where it holds that.
    base: Option<(u64, u64)>,
    /// The number of its last whole save.
    last: Option<u64>,
    /// Where that, or the head, whichever is later, ends.
    end: u64,
    /// What is past it.
    pub rest: Rest,
}

/// What a journal holds past its last whole save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::cache::file) enum Rest {
    Nothing,
    /// A save cut short, as a kill leaves one.
    CutShort,
    /// Bytes that are no save's, as a power cut or damage leaves them, or a
    /// save naming a window the cache's file does not hold.
    Damaged,
}

impl Found {
    /// What of `file` is whole, whose prefix states `version`: every frame's
    /// CRC-32 compared and none decoded.
    pub(in crate::cache::file) fn whole(file: File, version: Version) -> std::io::Result<Found> {
        let len = file.metadata()?.len();
        let mut found =
            Found { version, base: None, last: None, end: PREFIX_LEN, rest: Rest::Nothing, file };
        let mut from = BufReader::with_capacity(READ, Upon { file: &found.file, at: PREFIX_LEN });
        let (mut at, mut crc) = (PREFIX_LEN, opening_crc(&prefix(version)));
        // Whether the frames since `end` are a save's, not yet ended.
        let mut within = false;
        found.rest = loop {
            if at == len {
                break if within { Rest::CutShort } else { Rest::Nothing };
            }
            let Some(frame) = FrameAt::read(&mut from, at, len)? else { break Rest::CutShort };
            let Some(kind) = Kind::of(frame.kind) else { break Rest::Damaged };
            let Some(next) = frame.next(len) else { break Rest::CutShort };
            let mut hashed = frame_crc(crc, frame.kind);
            let mut stated = [0; FRAME_CRC as usize];
            let opening = match hash(&mut from, frame.len, &mut hashed)
                .and_then(|opening| from.read_exact(&mut stated).map(|()| opening))
            {
                // Cut off as this read it, by the run that writes on from it.
                Err(e) if e.kind() == ErrorKind::UnexpectedEof => break Rest::CutShort,
                read => read?,
            };
            hashed.update(&frame.len.to_le_bytes());
            crc = hashed.finalize();
            if stated != crc.to_le_bytes() {
                break Rest::Damaged;
            }
            at = next;
            match kind {
                Kind::Save => {
                    found.last = Some(u64::from_le_bytes(opening));
                    (found.end, within) = (at, false);
                }
                Kind::Base if !within => {
                    found.base = Some((frame.at + FRAME_HEAD, frame.len));
                    found.end = at;
                }
                Kind::Base => break Rest::Damaged,
                _ => within = true,
            }
        };
        drop(from);
        Ok(found)
    }

    /// The save whose head its frames go over, or 0, and where it holds that
    /// head itself, if it does.
    pub(in crate::cache::file) fn base(&self) -> (u64, Option<(u64, u64)>) {
        (self.version.save, self.base)
    }

    /// The version of that head.
    pub(in crate::cache::file) fn over(&self) -> Version {
        self.version
    }

    /// The version of the map it comes to, or `None` where it comes to none,
    /// no save in it being whole.
    pub(in crate::cache::file) fn version(&self) -> Option<Version> {
        let save = self.last.or(self.base.map(|_| self.version.save))?;
        Some(Version { save, ..self.version })
    }

    pub(in crate::cache::file) fn file(&self) -> &File {
        &self.file
    }

    /// **Put its saves over `held`**, what they were saved over, none being
    /// taken that names a window past the end of the cache's file, `file_len`
    /// bytes long, or any after it: nothing orders a window's reaching the disk
    /// before the frame naming it. *Rejected:* refusing the whole unfinished
    /// cache there, which loses hours of a parse to a power cut.
    ///
    /// `None` where a frame whose CRC-32 agrees is none this build writes.
    pub(in crate::cache::file) fn replay(
        &mut self,
        file_len: u64,
        mut held: Replayed,
    ) -> std::io::Result<Option<Replayed>> {
        let mut from = BufReader::with_capacity(READ, Upon { file: &self.file, at: PREFIX_LEN });
        let (mut at, mut last, mut end) = (PREFIX_LEN, None, PREFIX_LEN);
        let mut save = Vec::new();
        let mut rest = self.rest;
        while at < self.end {
            let frame = FrameAt::read(&mut from, at, self.end)?.expect("a frame read whole before");
            let kind = Kind::of(frame.kind).expect("a kind read before");
            at = frame.next(self.end).expect("a frame read whole before");
            if kind == Kind::Base {
                skip(&mut from, frame.len + FRAME_CRC)?;
                end = at;
                continue;
            }
            let mut payload = (&mut from).take(frame.len);
            let Some(change) = Change::read(kind, &mut payload)? else { return Ok(None) };
            if payload.limit() != 0 {
                return Ok(None);
            }
            skip(&mut from, FRAME_CRC)?;
            match change {
                Change::Stream { ref windows, .. }
                    if !windows.iter().all(|place| holds(file_len, place)) =>
                {
                    rest = Rest::Damaged;
                    break;
                }
                Change::Save(number, small) => {
                    for change in save.drain(..) {
                        if !held.take(change) {
                            return Ok(None);
                        }
                    }
                    held.ends_with(small);
                    (last, end) = (Some(number), at);
                }
                change => save.push(change),
            }
        }
        (self.last, self.end, self.rest) = (last, end, rest);
        Ok(Some(held))
    }

    /// Where its last save ends, the next going there, and that frame's CRC-32.
    pub(in crate::cache::file) fn end(&self) -> std::io::Result<(u64, u32)> {
        if self.end == PREFIX_LEN {
            return Ok((self.end, opening_crc(&prefix(self.version))));
        }
        let mut crc = [0; FRAME_CRC as usize];
        self.file.read_exact_at(&mut crc, self.end - FRAME_CRC)?;
        Ok((self.end, u32::from_le_bytes(crc)))
    }
}

/// A frame's first bytes.
struct FrameAt {
    at: u64,
    kind: u8,
    len: u64,
}

impl FrameAt {
    /// The frame at `at` in a journal `end` bytes long, `from` there; `None`
    /// where it ends short of one.
    fn read(from: &mut impl Read, at: u64, end: u64) -> std::io::Result<Option<FrameAt>> {
        if end - at < FRAME_HEAD {
            return Ok(None);
        }
        let (mut kind, mut len) = ([0], [0; 8]);
        from.read_exact(&mut kind)?;
        from.read_exact(&mut len)?;
        Ok(Some(FrameAt { at, kind: kind[0], len: u64::from_le_bytes(len) }))
    }

    /// Where the next begins, or `None` where this one ends past `end`.
    fn next(&self, end: u64) -> Option<u64> {
        let next = self.at.checked_add(FRAME_HEAD + FRAME_CRC)?.checked_add(self.len)?;
        (next <= end).then_some(next)
    }
}

/// Pass `len` bytes of `from` to `crc`, answering the first eight, zeros where
/// there are fewer.
fn hash(
    from: &mut BufReader<impl Read>,
    mut len: u64,
    crc: &mut crc32fast::Hasher,
) -> std::io::Result<[u8; 8]> {
    let (mut opening, mut kept) = ([0; 8], 0);
    while len > 0 {
        let read = from.fill_buf()?;
        if read.is_empty() {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        let read = &read[..read.len().min(usize::try_from(len).unwrap_or(usize::MAX))];
        crc.update(read);
        let keeps = read.len().min(opening.len() - kept);
        opening[kept..kept + keeps].copy_from_slice(&read[..keeps]);
        kept += keeps;
        let passed = read.len();
        from.consume(passed);
        len -= passed as u64;
    }
    Ok(opening)
}

/// Pass `len` bytes of `from` over.
fn skip(from: &mut BufReader<impl Read>, len: u64) -> std::io::Result<()> {
    std::io::copy(&mut from.take(len), &mut std::io::sink()).map(drop)
}

/// What a frame's payload decodes to.
enum Change {
    // Boxed: a span is several hundred bytes and the rest are few.
    Span(u64, Box<Span>),
    Moved(u64, u64, u64),
    Metadata(Option<Arc<DumpMetadata>>),
    Archive(Option<Arc<Archive>>),
    Stated(Stated),
    Stream { entry: Option<Arc<EntryName>>, from: u64, tail: IndexTail, windows: Vec<WindowPlace> },
    Save(u64, Small<BTreeSet<String>>),
}

impl Change {
    /// The payload of a frame of `kind`, or `None` where it decodes to none.
    fn read(kind: Kind, from: &mut impl Read) -> std::io::Result<Option<Change>> {
        Ok(match kind {
            Kind::Base => None,
            Kind::Span => decoded(from)?.map(|(at, span)| Change::Span(at, Box::new(span))),
            Kind::Moved => decoded(from)?.map(|(at, start, end)| Change::Moved(at, start, end)),
            Kind::Metadata => decoded(from)?.map(Change::Metadata),
            Kind::Archive => decoded(from)?.map(Change::Archive),
            Kind::Stated => decoded(from)?.map(Change::Stated),
            Kind::Stream => decoded(from)?.map(|(entry, from, tail, windows)| Change::Stream {
                entry,
                from,
                tail,
                windows,
            }),
            Kind::Save => {
                let mut number = [0; 8];
                match from.read_exact(&mut number) {
                    Err(e) if e.kind() == ErrorKind::UnexpectedEof => return Ok(None),
                    read => read?,
                }
                decoded(from)?.map(|small| Change::Save(u64::from_le_bytes(number), small))
            }
        })
    }
}

/// A cache as a journal's saves make it, over the one they were saved over.
#[derive(Default)]
pub(in crate::cache::file) struct Replayed {
    stated: Option<Stated>,
    small: Option<Small<BTreeSet<String>>>,
    /// `None` at a place no span has been put.
    spans: Vec<Option<Span>>,
    metadata: Option<Arc<DumpMetadata>>,
    archive: Option<Arc<Archive>>,
    streams: Vec<(Option<Arc<EntryName>>, IndexTail, Vec<WindowPlace>)>,
}

impl Replayed {
    /// Over `cache`, its windows' places in its streams.
    pub(in crate::cache::file) fn over(cache: CacheFile) -> Replayed {
        let CacheFile { container_kind, streams, identity, extent, calendar_end, index } = cache;
        let DumpIndex {
            spans,
            scanned_through,
            archive,
            standard_strings,
            line,
            metadata,
            roles,
            tablespaces,
            diagnostics: _,
        } = index;
        let small = Small {
            extent,
            spans: spans.len() as u64,
            scanned_through,
            standard_strings,
            line,
            roles,
            tablespaces,
        };
        let stream =
            |StreamIndex { entry, index, windows }| (entry, IndexTail::of(&index, 0), windows);
        Replayed {
            stated: Some(Stated { container_kind, identity, calendar_end }),
            small: Some(small),
            spans: spans.into_iter().map(Some).collect(),
            metadata,
            archive,
            streams: streams.into_iter().map(stream).collect(),
        }
    }

    /// Put `change` over what is held, `false` where it is of nothing that is.
    fn take(&mut self, change: Change) -> bool {
        match change {
            Change::Span(at, span) => {
                let Ok(at) = usize::try_from(at) else { return false };
                if at >= self.spans.len() {
                    self.spans.resize_with(at + 1, || None);
                }
                if let Some(replaced) = self.spans[at].replace(*span) {
                    release(replaced);
                }
            }
            Change::Moved(at, start, end) => {
                let span = usize::try_from(at).ok().and_then(|at| self.spans.get_mut(at));
                let Some(Some(span)) = span else { return false };
                (span.start, span.end) = (start, end);
            }
            Change::Metadata(metadata) => self.metadata = metadata,
            Change::Archive(archive) => self.archive = archive,
            Change::Stated(stated) => self.stated = Some(stated),
            Change::Stream { entry, from, tail, windows } => {
                let Ok(from) = usize::try_from(from) else { return false };
                match self.streams.iter_mut().find(|(of, ..)| *of == entry) {
                    Some((_, held, places)) => {
                        if from > places.len() || !held.extend(from, tail) {
                            return false;
                        }
                        places.truncate(from);
                        places.extend(windows);
                    }
                    None if from == 0 => self.streams.push((entry, tail, windows)),
                    None => return false,
                }
            }
            Change::Save(..) => unreachable!("a save ends its frames"),
        }
        true
    }

    /// A save ends, its small state `small`: a span past those it counts was
    /// the map's before it and is no longer.
    fn ends_with(&mut self, small: Small<BTreeSet<String>>) {
        let count = usize::try_from(small.spans).unwrap_or(usize::MAX);
        if count < self.spans.len() {
            self.spans.drain(count..).flatten().for_each(release);
        }
        self.small = Some(small);
    }

    /// The cache, or `None` where its parts are not one's whole.
    pub(in crate::cache::file) fn cache(self) -> Option<CacheFile> {
        let Replayed { stated, small, spans, metadata, archive, streams } = self;
        let Stated { container_kind, identity, calendar_end } = stated?;
        let Small {
            extent,
            spans: count,
            scanned_through,
            standard_strings,
            line,
            roles,
            tablespaces,
        } = small?;
        let stream = |(entry, index, windows): (_, IndexTail, _)| {
            Some(StreamIndex { entry, index: index.into_index()?, windows })
        };
        let streams = streams.into_iter().map(stream).collect::<Option<_>>()?;
        if spans.len() as u64 != count {
            return None;
        }
        let index = DumpIndex {
            spans: spans.into_iter().collect::<Option<_>>()?,
            scanned_through,
            archive,
            standard_strings,
            line,
            metadata,
            roles,
            tablespaces,
            diagnostics: Vec::new(),
        };
        Some(CacheFile { container_kind, streams, identity, extent, calendar_end, index })
    }
}

/// Free `span`, its block's statistics inside a statistics scope, as their
/// decode was attributed (`crate::cache::store::drop_attributed`).
fn release(mut span: Span) {
    if let SpanBody::Data(DataBlock::Rows(block)) = &mut span.body {
        let record = Arc::make_mut(&mut block.record);
        let _attributed = StatisticsScope::enter();
        record.statistics = None;
    }
}
