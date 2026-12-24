use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pgdt_core::{BlockHeader, EntryName};
use pgdt_io::{BuiltOver, CompressionIndex, Extent, LocalFileSource};
use pgdt_model::{
    Block, BlockCensus, BlockRecord, BlockStart, DataBlock, DumpIndex, DumpMetadata, FileLine,
    RowSyntax, Span, SpanBody, SpanText, StandardStrings, UnreadBlock, calendar_end,
};

use super::append::{Frames, Payload};
use super::*;
use crate::cache::file::layout::{PREFIX_LEN, head_path};
use crate::cache::file::{CacheFileRef, CacheStatus, CacheStore, StreamIndex, read_cache_file};
use crate::cache::{Unpaired, Unusable};

/// A cache being written in a directory of its own.
struct Writing {
    _dir: tempfile::TempDir,
    path: PathBuf,
    identity: SourceIdentity,
    store: CacheStore,
}

impl Writing {
    async fn begun() -> Writing {
        let dir = tempfile::tempdir().unwrap();
        let dump = dir.path().join("dump.sql");
        std::fs::write(&dump, b"-- a dump\n").unwrap();
        let source = LocalFileSource::open(&dump).unwrap();
        let identity = SourceIdentity::observe(source.dump()).await.unwrap();
        let path = dir.path().join("dump.sql.pgdt");
        let file =
            std::fs::File::options().read(true).write(true).create_new(true).open(&path).unwrap();
        let store = CacheStore::begin(&file, &path).unwrap();
        Writing { _dir: dir, path, identity, store }
    }

    /// Save `index`, under `compression`, answering how many bytes the journal
    /// grew by.
    fn save(&mut self, index: &DumpIndex, compression: Option<&CompressionIndex>) -> u64 {
        let before = self.journal().len();
        let mut cache = CacheFileRef {
            container_kind: ContainerKind::Plain,
            streams: StreamIndex::of_file(compression.cloned()),
            identity: self.identity.clone(),
            extent: Extent::Exact(1000),
            calendar_end: calendar_end(),
            index,
        };
        self.store.save(&mut cache).unwrap();
        self.journal().len().saturating_sub(before) as u64
    }

    fn journal(&self) -> Vec<u8> {
        std::fs::read(head_path(&self.path)).unwrap()
    }

    /// The map the cache comes to.
    fn read(&self) -> DumpIndex {
        read(&self.path).unwrap()
    }
}

// A test's value, compared and dropped.
#[allow(clippy::result_large_err)]
fn read(path: &Path) -> Result<DumpIndex, CacheStatus> {
    read_cache_file(path).unwrap().map(|cache| cache.index)
}

fn span(start: u64, end: u64, body: SpanBody) -> Span {
    Span { start, end, database: None, text: None, toc: None, toc_owned: false, body }
}

fn header(table: &str) -> BlockHeader {
    BlockHeader { schema: None, table: table.to_string(), columns: vec!["id".to_string()] }
}

/// A block of `table` at `start`, its record told by its row count, and long
/// enough that writing it again would show.
fn rows(table: &str, start: u64, end: u64, row_count: u64) -> Span {
    let census = BlockCensus { shapes: vec![Default::default(); 500], ..Default::default() };
    let record = BlockRecord { row_count, census: Some(census), ..BlockRecord::default() };
    let at = BlockStart {
        entry: None,
        header_offset: start,
        line: FileLine::FIRST,
        data_offset: start + 1,
    };
    let block = Block {
        syntax: RowSyntax::Copy,
        header: header(table),
        partition_root: None,
        address: at.ending(end - 1, end),
        record: Arc::new(record),
    };
    span(start, end, SpanBody::Data(DataBlock::Rows(block)))
}

/// An archive's block no pass has read, its place not found: at the map's end,
/// where every other such is.
fn unread(place: u32) -> Span {
    let table = format!("t{place}");
    let entry =
        EntryName { place, dump_id: place + 100, kind: "TABLE DATA".into(), table: Some(table) };
    let start = BlockStart {
        entry: Some(Arc::new(entry)),
        header_offset: 0,
        line: FileLine::FIRST,
        data_offset: 0,
    };
    let block = UnreadBlock {
        syntax: RowSyntax::Copy,
        header: header(&format!("t{place}")),
        partition_root: None,
        start,
    };
    span(1000, 1000, SpanBody::Data(DataBlock::Unread(block)))
}

/// **A save writes what has changed since the last, whatever did**, and the
/// journal comes to the map saved: each way a pass changes one, a span at a
/// time, and a block's record again only where that is what changed.
#[tokio::test]
async fn a_save_writes_what_changed_and_the_journal_comes_to_the_map() {
    let mut writing = Writing::begun().await;
    let mut index = DumpIndex {
        spans: vec![span(0, 10, SpanBody::Framing), span(10, 1000, SpanBody::Unscanned)],
        scanned_through: 10,
        ..DumpIndex::default()
    };
    type Change = fn(&mut DumpIndex);
    const RECORD: u64 = 500;
    let changes: [(&str, bool, Change); 14] = [
        ("as it began", false, |_| {}),
        ("nothing", false, |_| {}),
        ("a block joined in place of the unread rest", true, |index| {
            index.spans[1] = rows("a", 10, 100, 1);
            index.spans.push(span(100, 1000, SpanBody::Unscanned));
            (index.scanned_through, index.line) = (100, FileLine::FIRST.after(7));
        }),
        ("another, the one before it ending later", true, |index| {
            index.spans[1].end = 110;
            index.spans[2] = rows("b", 110, 200, 2);
            index.spans.push(span(200, 1000, SpanBody::Unscanned));
            index.scanned_through = 200;
        }),
        ("a name and a setting", false, |index| {
            index.roles.insert("owner".to_string());
            index.standard_strings = StandardStrings::Off;
        }),
        ("the metadata", false, |index| {
            index.metadata = Some(Arc::new(DumpMetadata { databases: Vec::new() }));
        }),
        ("the metadata gone", false, |index| index.metadata = None),
        ("a record changed in place", true, |index| {
            let SpanBody::Data(DataBlock::Rows(block)) = &mut index.spans[1].body else {
                panic!("a block")
            };
            Arc::make_mut(&mut block.record).row_count = 3;
        }),
        ("text attached", false, |index| {
            index.spans[0].text = Some(SpanText { text: "--".to_string(), truncated: false });
        }),
        ("the last span gone", false, |index| drop(index.spans.pop())),
        ("blocks no pass has read, all at one place", false, |index| {
            index.spans.extend([unread(0), unread(1), unread(2)]);
        }),
        ("one gone, those after it each a place down", false, |index| {
            drop(index.spans.remove(3));
        }),
        ("one read, another moved", true, |index| {
            index.spans[3] = rows("t1", 200, 300, 4);
            (index.spans[4].start, index.spans[4].end) = (300, 300);
        }),
        ("two changed places", true, |index| index.spans.swap(1, 2)),
    ];
    for (what, writes_a_record, change) in changes {
        change(&mut index);
        let wrote = writing.save(&index, None);
        assert_eq!(writing.read(), index, "{what}");
        assert_eq!(wrote > RECORD, writes_a_record, "{what}: {wrote} bytes");
    }

    // And a finished cache's head, and what a later run saves over that.
    for _ in 0..2 {
        let mut cache = CacheFileRef {
            container_kind: ContainerKind::Plain,
            streams: Vec::new(),
            identity: writing.identity.clone(),
            extent: Extent::Exact(1000),
            calendar_end: calendar_end(),
            index: &index,
        };
        writing.store.finish(&mut cache).unwrap();
        assert!(!head_path(&writing.path).exists());
        assert_eq!(writing.read(), index);
        std::fs::write(head_path(&writing.path), b"").unwrap();
        index.scanned_through += 1;
        assert!(writing.save(&index, None) < RECORD, "over the head inside");
        assert_eq!(writing.read(), index);
    }
}

/// A journal of three saves, and where each ends.
async fn three_saves() -> (Writing, Vec<(usize, DumpIndex)>) {
    let mut writing = Writing::begun().await;
    let (mut index, mut saves) = (DumpIndex::default(), Vec::new());
    for (at, table) in ["a", "b", "c"].into_iter().enumerate() {
        let start = 100 * at as u64;
        index.spans.push(rows(table, start, start + 100, start));
        index.scanned_through = start + 100;
        writing.save(&index, None);
        saves.push((writing.journal().len(), index.clone()));
    }
    (writing, saves)
}

/// **A journal cut anywhere comes to its last save whole there**, and before
/// the first there is no cache yet.
#[tokio::test]
async fn a_journal_cut_short_comes_to_the_saves_before_the_cut() {
    let (writing, saves) = three_saves().await;
    let whole = writing.journal();
    for cut in PREFIX_LEN as usize..=whole.len() {
        std::fs::write(head_path(&writing.path), &whole[..cut]).unwrap();
        let last = saves.iter().rfind(|(end, _)| *end <= cut);
        let expected = last.map(|(_, index)| index.clone()).ok_or(CacheStatus::Missing);
        assert_eq!(read(&writing.path), expected, "cut at {cut}");
    }
}

/// **Damage costs the save it is in and those after it, never a wrong map**: a
/// byte changed anywhere past the prefix leaves the saves before it, and where
/// that is none the cache is refused as damaged, or read as none where a
/// frame's length then says it was cut short. Zeros, which a power cut can
/// leave past what reached the disk, cost nothing of what did.
#[tokio::test]
async fn a_damaged_journal_comes_to_the_saves_before_the_damage() {
    let (writing, saves) = three_saves().await;
    let whole = writing.journal();
    let damaged = CacheStatus::Unusable(Unusable::Unreadable);
    for at in PREFIX_LEN as usize..whole.len() {
        let mut bytes = whole.clone();
        bytes[at] ^= 0x10;
        std::fs::write(head_path(&writing.path), &bytes).unwrap();
        let found = read(&writing.path);
        match saves.iter().rfind(|(end, _)| *end <= at) {
            Some((_, index)) => assert_eq!(found.as_ref(), Ok(index), "at {at}"),
            None => assert!(
                found == Err(damaged.clone()) || found == Err(CacheStatus::Missing),
                "at {at}: {found:?}"
            ),
        }
    }
    let zeroed = [&whole[..], &[0; 4096]].concat();
    std::fs::write(head_path(&writing.path), zeroed).unwrap();
    assert_eq!(read(&writing.path).as_ref(), Ok(&saves[2].1));
    let alone = [&whole[..PREFIX_LEN as usize], &[0; 4096]].concat();
    std::fs::write(head_path(&writing.path), &alone).unwrap();
    assert_eq!(read(&writing.path), Err(damaged));
    std::fs::remove_file(&writing.path).unwrap();
    let no_cache = Unusable::Unpaired(Unpaired::NoCache);
    assert_eq!(read(&writing.path), Err(CacheStatus::Unusable(no_cache)));
}

/// Each frame of `journal`: where it begins, its kind and its payload.
fn frames(journal: &[u8]) -> Vec<(usize, Kind, Vec<u8>)> {
    let (mut at, mut frames) = (PREFIX_LEN as usize, Vec::new());
    while at < journal.len() {
        let payload = at + FRAME_HEAD as usize;
        let len = u64::from_le_bytes(journal[at + 1..payload].try_into().unwrap()) as usize;
        let kind = Kind::of(journal[at]).unwrap();
        frames.push((at, kind, journal[payload..payload + len].to_vec()));
        at = payload + len + FRAME_CRC as usize;
    }
    frames
}

fn raw(to: &mut Frames<'_>, kind: Kind, payload: &[u8]) -> Result<(), Encoding> {
    let write = |to: &mut Payload<'_, '_>| Ok(std::io::Write::write_all(to, payload)?);
    to.frame(kind, write)
}

/// **The frames of a save may come in any order**, as several readers would
/// write them, and one of a key over again, the later standing; one written
/// after others than it is put behind is no frame there.
#[tokio::test]
async fn the_frames_of_a_save_may_come_in_any_order() {
    let mut writing = Writing::begun().await;
    let (index, stored) = gzip_index();
    assert!(stored > 3);
    let map = DumpIndex {
        spans: vec![span(0, 10, SpanBody::Framing), rows("a", 10, 100, 1), rows("b", 100, 200, 2)],
        scanned_through: 200,
        metadata: Some(Arc::new(DumpMetadata { databases: Vec::new() })),
        roles: BTreeSet::from(["owner".to_string()]),
        ..DumpIndex::default()
    };
    writing.save(&map, Some(&index));
    let journal = writing.journal();
    let frames = frames(&journal);
    let (save, rest) = frames.split_last().unwrap();
    assert!(save.1 == Kind::Save && rest.len() >= 6, "{} frames", rest.len());

    let at = head_path(&writing.path);
    let id = u64::from_le_bytes(journal[12..20].try_into().unwrap());
    let rewritten = |order: &[usize], superseded: bool| {
        std::fs::remove_file(&at).unwrap();
        let mut journal = Journal::made(&at, id, 0).unwrap();
        let wrote = journal.save(|to| {
            if superseded {
                to.of(Kind::Span, &(1u64, span(0, 1, SpanBody::Framing)))?;
            }
            for &frame in order {
                raw(to, rest[frame].1, &rest[frame].2)?;
            }
            raw(to, save.1, &save.2)
        });
        assert!(wrote.is_ok());
    };
    for turn in 0..rest.len() {
        let mut order: Vec<usize> = (0..rest.len()).collect();
        order.rotate_left(turn);
        for order in [order.clone(), order.into_iter().rev().collect()] {
            rewritten(&order, turn % 2 == 0);
            let cache = read_cache_file(&writing.path).unwrap().unwrap();
            assert_eq!(cache.index, map, "{order:?}");
            assert_eq!(cache.compression(), Some(&index), "{order:?}");
        }
    }

    // Two whole frames changed about, each CRC-32 its own still.
    let (one, other, end) = (rest[0].0, rest[1].0, rest[2].0);
    let moved =
        [&journal[..one], &journal[other..end], &journal[one..other], &journal[end..]].concat();
    std::fs::write(&at, moved).unwrap();
    let damaged = CacheStatus::Unusable(Unusable::Unreadable);
    assert_eq!(read(&writing.path), Err(damaged));
}

/// A gzip index of a few checkpoints, its windows held in memory, and how many
/// there are.
fn gzip_index() -> (CompressionIndex, usize) {
    let text: Vec<u8> = (0..20_000u32)
        .flat_map(|i| format!("{i}\tvalue {}\n", i.wrapping_mul(7919) % 10_007).into_bytes())
        .collect();
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut encoder, &text).unwrap();
    let compressed = encoder.finish().unwrap();
    let index = pgdt_io::internal::gzip_indexed_in_memory(&compressed, 16 * 1024);
    let index = CompressionIndex::Gzip(index);
    let count = index.window_count().unwrap();
    (index, count)
}

/// **A journal whose latest save names windows the cache's file was cut short of
/// comes to the saves before it**, which a run goes on from; and where no save
/// is before it the cache is refused as damaged.
#[tokio::test]
async fn a_save_naming_windows_the_file_does_not_hold_is_not_taken() {
    let mut writing = Writing::begun().await;
    let (compression, _) = gzip_index();
    let mut index = DumpIndex { scanned_through: 1, ..DumpIndex::default() };
    writing.save(&index, None);
    let before = index.clone();
    index.scanned_through = 2;
    writing.save(&index, Some(&compression));
    index.scanned_through = 3;
    writing.save(&index, Some(&compression));
    let file = std::fs::File::options().read(true).write(true).open(&writing.path).unwrap();
    file.set_len(file.metadata().unwrap().len() - 1).unwrap();
    assert_eq!(read(&writing.path).as_ref(), Ok(&before));

    let (cache, kept) =
        crate::cache::file::read_cache(&file, &writing.path).unwrap().cache.unwrap();
    let written = Written::all_of(&cache);
    writing.store = CacheStore::over(&file, &writing.path, kept, written).unwrap();
    writing.save(&index, Some(&compression));
    let cache = read_cache_file(&writing.path).unwrap().unwrap();
    assert_eq!(cache.index, index);
    let held = cache.compression().unwrap();
    assert_eq!(held, &compression);
    for window in 0..held.window_count().unwrap() {
        assert_eq!(held.stored_window(window).unwrap(), compression.stored_window(window).unwrap());
    }

    let mut writing = Writing::begun().await;
    writing.save(&index, Some(&compression));
    let file = std::fs::File::options().write(true).open(&writing.path).unwrap();
    file.set_len(file.metadata().unwrap().len() - 1).unwrap();
    let damaged = CacheStatus::Unusable(Unusable::Unreadable);
    assert_eq!(read(&writing.path), Err(damaged));
}

/// **A save that fails partway is no save, and the next is written over it**: a
/// frame held whole nowhere leaves its length unstated until it ends.
#[tokio::test]
async fn a_save_that_fails_leaves_the_last() {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("c.pgdt.head");
    let mut journal = Journal::made(&at, 7, 0).unwrap();
    assert!(journal.save(|to| raw(to, Kind::Save, &[1; 8])).is_ok());
    let saved = std::fs::read(&at).unwrap();
    let long = vec![5; 300_000];
    let failed = journal.save(|to| {
        raw(to, Kind::Metadata, &long)?;
        to.frame(Kind::Span, |to| {
            std::io::Write::write_all(to, &long)?;
            Err(std::io::Error::from(std::io::ErrorKind::StorageFull).into())
        })
    });
    assert!(failed.is_err());
    let left = std::fs::read(&at).unwrap();
    assert!(left.len() > long.len() && left.starts_with(&saved));
    let found = |at: &Path| {
        let version = crate::cache::file::layout::Version { id: 7, save: 0 };
        Found::whole(std::fs::File::open(at).unwrap(), version).unwrap()
    };
    assert_eq!(found(&at).rest, Rest::CutShort);
    assert_eq!(found(&at).end().unwrap().0, saved.len() as u64);

    assert!(journal.save(|to| raw(to, Kind::Save, &[2; 8])).is_ok());
    let left = std::fs::read(&at).unwrap();
    assert_eq!(left.len() - saved.len(), saved.len() - PREFIX_LEN as usize);
    assert_eq!(found(&at).rest, Rest::Nothing);
    assert_eq!(found(&at).version().unwrap().save, u64::from_le_bytes([2; 8]));
}
