use std::cell::RefCell;

use pgdt_io::{Extent, LocalFileSource};
use pgdt_model::{CACHE_FORMAT_VERSION, DumpIndex, calendar_end};

use super::super::{CacheStatus, ContainerKind, StreamIndex, read_cache_file};
use super::*;
use crate::cache::identity::SourceIdentity;
use crate::cache::{CacheMode, Unusable};

/// A cache's two files, as a kill at a step would leave them.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Left {
    file: Option<Vec<u8>>,
    head: Option<Vec<u8>>,
}

impl Left {
    fn at(path: &Path) -> Left {
        Left { file: std::fs::read(path).ok(), head: std::fs::read(head_path(path)).ok() }
    }

    /// Put these at `path`.
    fn lay(&self, path: &Path) {
        for (at, bytes) in [(path.to_path_buf(), &self.file), (head_path(path), &self.head)] {
            match bytes {
                Some(bytes) => std::fs::write(at, bytes).unwrap(),
                None => drop(std::fs::remove_file(at)),
            }
        }
    }
}

thread_local! {
    /// What each step since a test began listening left, where one does.
    static STEPS: RefCell<Option<Vec<Left>>> = const { RefCell::new(None) };
}

pub(super) fn step(cache: &Path) {
    STEPS.with_borrow_mut(|steps| {
        if let Some(steps) = steps {
            steps.push(Left::at(cache));
        }
    });
}

/// What each step of `run` left, and between two where the cache's file only
/// grew, that file cut halfway through what was written: a kill inside a write,
/// but the header's, one call of a few bytes.
fn steps_of(path: &Path, run: impl FnOnce()) -> Vec<Left> {
    STEPS.set(Some(vec![Left::at(path)]));
    run();
    let steps = STEPS.take().unwrap();
    let mut left = Vec::new();
    for pair in steps.windows(2) {
        left.push(pair[0].clone());
        if let [Left { file: Some(before), .. }, Left { file: Some(after), head }] = pair
            && after.len() > before.len().max(HEADER_LEN as usize)
        {
            let cut = after[..before.len().midpoint(after.len())].to_vec();
            left.push(Left { file: Some(cut), head: head.clone() });
        }
    }
    left.extend(steps.last().cloned());
    left
}

/// A small dump's identity, standing in for any: nothing here compares it.
async fn identity(dir: &Path) -> SourceIdentity {
    let dump = dir.join("dump.sql");
    std::fs::write(&dump, b"-- a dump\n").unwrap();
    SourceIdentity::observe(&LocalFileSource::open(&dump).unwrap()).await.unwrap()
}

/// A map told from another by what it has scanned.
fn scanned_through(scanned_through: u64) -> DumpIndex {
    DumpIndex { scanned_through, ..DumpIndex::default() }
}

fn head<'a>(
    identity: &SourceIdentity,
    compression: Option<CompressionIndex>,
    index: &'a DumpIndex,
) -> CacheFileRef<'a> {
    CacheFileRef {
        container_kind: ContainerKind::Plain,
        streams: StreamIndex::of_file(compression),
        identity: identity.clone(),
        extent: Extent::Exact(10),
        calendar_end: calendar_end(),
        index,
    }
}

/// A gzip index of a few checkpoints, each but the first's window held in
/// memory, and every window's stored form.
fn gzip_index() -> (CompressionIndex, Vec<Vec<u8>>) {
    let text: Vec<u8> = (0..20_000u32)
        .flat_map(|i| format!("{i}\tvalue {}\n", i.wrapping_mul(7919) % 10_007).into_bytes())
        .collect();
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&text).unwrap();
    let compressed = encoder.finish().unwrap();
    let index = pgdt_io::internal::gzip_indexed_in_memory(&compressed, 16 * 1024);
    let index = CompressionIndex::Gzip(index);
    let count = index.window_count().unwrap();
    assert!(count > 3, "{count} checkpoints");
    let stored = (0..count).map(|c| index.stored_window(c).unwrap()).collect();
    (index, stored)
}

/// A file made at `path`, to begin a cache in.
fn made(path: &Path) -> File {
    OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap()
}

/// What the cache at `path` has scanned through, and its windows' stored forms
/// where it is compressed; `None` where there is none yet.
fn held(path: &Path) -> Option<(u64, Vec<Vec<u8>>)> {
    let cache = match read_cache_file(path).unwrap() {
        Ok(cache) => cache,
        Err(CacheStatus::Missing) => return None,
        Err(status) => panic!("{status:?}"),
    };
    let windows = cache.compression().map(|index| {
        (0..index.window_count().unwrap()).map(|c| index.stored_window(c).unwrap()).collect()
    });
    Some((cache.index.scanned_through, windows.unwrap_or_default()))
}

/// Every name in `dir`, sorted.
fn listing(dir: &Path) -> Vec<String> {
    let names = std::fs::read_dir(dir).unwrap();
    let mut names: Vec<_> =
        names.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

/// **A kill at any step leaves a cache that loads, as one save or the next left
/// it**: no test races a signal (`docs/design/decisions.md`, "D73"), so what the
/// files hold is read at each step between two writes, and halfway through each
/// write to the cache's file — over a cache begun, saved twice, finished, saved
/// again by a later run, given a window, finished again and finished once more
/// by a run that saved nothing before. Before the first
/// save there is none yet, and not one a run would refuse, whatever windows it
/// placed. What a run then does over each is go on from it: a finish leaves one
/// file.
#[tokio::test]
async fn a_kill_at_any_step_leaves_a_cache_that_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.gz.pgdt");
    let identity = identity(dir.path()).await;
    let (index, windows) = gzip_index();
    let maps: Vec<DumpIndex> = (0..8).map(scanned_through).collect();
    let mut store = None;
    // What a run saves: the first run's windows are its own to put in the file,
    // and a later one's are read through the cache it loaded.
    let index = RefCell::new(index);

    // What each stage does, and the maps a kill inside it may leave.
    type Stage<'a> = Box<dyn FnOnce(&mut Option<CacheStore>) + 'a>;
    let over = |store: &mut Option<CacheStore>| {
        // A later run's, over what this one left.
        let file = OpenOptions::new().read(true).write(true).open(&path).unwrap();
        let read = super::super::read_cache(&file, &path).unwrap();
        let super::super::Sight::Cache(version) = read.sight else { panic!("{:?}", read.sight) };
        let (loaded, kept) = read.cache.unwrap();
        index.replace(loaded.compression().unwrap().clone());
        *store = CacheStore::over(&file, &path, version, kept).unwrap();
        assert!(store.is_some());
    };
    let save = |store: &mut Option<CacheStore>, map: usize| {
        let mut cache = head(&identity, Some(index.borrow().clone()), &maps[map]);
        store.as_mut().unwrap().save(&mut cache).unwrap();
    };
    let finish = |store: &mut Option<CacheStore>, map: usize| {
        let mut cache = head(&identity, Some(index.borrow().clone()), &maps[map]);
        store.as_mut().unwrap().finish(&mut cache).unwrap();
    };
    let stages: Vec<(&str, [Option<u64>; 2], Stage<'_>)> = vec![
        (
            "begun",
            [None, None],
            Box::new(|store| {
                *store = Some(CacheStore::begin(&made(&path), &path).unwrap());
                store.as_mut().unwrap().keep(b"a window nothing names").unwrap();
            }),
        ),
        ("saved", [None, Some(1)], Box::new(|store| save(store, 1))),
        ("saved again", [Some(1), Some(2)], Box::new(|store| save(store, 2))),
        ("finished", [Some(2), Some(3)], Box::new(|store| finish(store, 3))),
        (
            "a later run's save",
            [Some(3), Some(4)],
            Box::new(|store| {
                over(store);
                save(store, 4);
            }),
        ),
        ("its finish", [Some(4), Some(5)], Box::new(|store| finish(store, 5))),
        (
            "a window over a finished cache",
            [Some(5), Some(5)],
            Box::new(|store| {
                over(store);
                store.as_mut().unwrap().keep(b"another window nothing names").unwrap();
            }),
        ),
        ("a finish with no save since", [Some(5), Some(6)], Box::new(|store| finish(store, 6))),
        (
            "a finish over a finished cache",
            [Some(6), Some(7)],
            Box::new(|store| {
                over(store);
                finish(store, 7);
            }),
        ),
    ];
    let elsewhere = tempfile::tempdir().unwrap();
    let copy = elsewhere.path().join("killed.pgdt");
    for (stage, [before, after], run) in stages {
        let left = steps_of(&path, || run(&mut store));
        assert!(left.len() > 2, "{stage}: {} steps", left.len());
        let mut reached = Vec::new();
        for (at, left) in left.iter().enumerate() {
            left.lay(&copy);
            let held_there = held(&copy);
            let map = held_there.as_ref().map(|(map, _)| *map);
            assert!(map == before || map == after, "{stage}, step {at}: {map:?}");
            reached.push(map);
            if let Some((_, held)) = held_there {
                assert_eq!(held, windows, "{stage}, step {at}");
            }
        }
        // Once the next save is there it stays.
        assert!(reached.is_sorted(), "{stage}: {reached:?}");
        assert_eq!(*reached.last().unwrap(), after, "{stage}");
    }
    assert_eq!(listing(dir.path()), ["dump.sql", "dump.sql.gz.pgdt"], "one file at its end");
}

/// **A window is written once, whatever saves follow, and a finished cache holds
/// its windows and one head**: those an index holds elsewhere are put in the
/// file by the first save that names them, a later save and a finish moving
/// none, and a run over the finished cache neither, though it finishes it again.
#[tokio::test]
async fn a_window_is_written_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.gz.pgdt");
    let identity = identity(dir.path()).await;
    let (index, windows) = gzip_index();
    let (first, second) = (scanned_through(1), scanned_through(2));
    let file = made(&path);
    let mut store = CacheStore::begin(&file, &path).unwrap();
    let whole = [&windows.concat()[..]].concat();
    let stored = |bytes: &[u8]| bytes[HEADER_LEN as usize..].to_vec();
    for map in [&first, &second] {
        store.save(&mut head(&identity, Some(index.clone()), map)).unwrap();
        assert_eq!(stored(&std::fs::read(&path).unwrap()), whole, "the windows, once");
    }
    store.finish(&mut head(&identity, Some(index.clone()), &second)).unwrap();
    let finished = std::fs::read(&path).unwrap();
    assert_eq!(stored(&finished)[..whole.len()], whole);
    drop(store);

    for _ in 0..2 {
        let read = super::super::read_cache(&file, &path).unwrap();
        let super::super::Sight::Cache(version) = read.sight else { panic!("{:?}", read.sight) };
        let (cache, kept) = read.cache.unwrap();
        let mut store = CacheStore::over(&file, &path, version, kept).unwrap().unwrap();
        let loaded = cache.compression().cloned();
        store.finish(&mut head(&identity, loaded, &second)).unwrap();
        let again = std::fs::read(&path).unwrap();
        assert_eq!(again.len(), finished.len(), "one head");
        assert_eq!(stored(&again)[..whole.len()], whole);
        assert_eq!(held(&path), Some((2, windows.clone())));
    }
}

/// **A cache's file and the head beside it that are not a pair are refused,
/// never read and never begun over** (`docs/design/decisions.md`, "D20"): the
/// head gone, the file gone, and either another cache's, a finished one's among
/// them — and started cold over where a run is told it may, leaving one file.
#[tokio::test]
async fn a_pair_that_does_not_match_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let identity = identity(dir.path()).await;
    let origin = pgdt_io::Origin::local(dir.path().join("dump.sql"));
    let path = dir.path().join("c.pgdt");
    let index = scanned_through(3);
    let written = |finished: bool| {
        write_cache_file(&path, &mut head(&identity, None, &index), finished).unwrap();
        Left::at(&path)
    };
    let (one, other, whole) = (written(false), written(false), written(true));
    assert!(one.head.is_some() && whole.head.is_none());
    let pair = |file: &Left, head: &Left| Left { file: file.file.clone(), head: head.head.clone() };
    for (what, left) in [
        ("the head gone", Left { head: None, ..one.clone() }),
        ("the file gone", Left { file: None, ..one.clone() }),
        ("the file emptied", Left { file: Some(Vec::new()), ..one.clone() }),
        ("another's head", pair(&one, &other)),
        ("another's head beside a finished file", pair(&whole, &one)),
        ("a head that is no pgdt file", Left { head: Some(b"notes".to_vec()), ..one.clone() }),
    ] {
        left.lay(&path);
        let found = read_cache_file(&path).unwrap().expect_err(what);
        assert_eq!(found, CacheStatus::Unusable(Unusable::Unpaired), "{what}");
        for claims in [false, true] {
            let mode = CacheMode::enabled(&path).with_claim_at_open(claims);
            let refused = mode.open(&origin).await.expect_err(what).to_string();
            assert!(refused.contains("one of two files"), "{what}: {refused}");
            assert_eq!(Left::at(&path), left, "{what}: left as it was");
        }

        let mode = CacheMode::enabled(&path).with_overwrite_unusable(true);
        let opened = mode.open(&origin).await.unwrap();
        let map = scanned_through(10);
        opened.writer.finish(&opened.watch, opened.source.as_ref(), &map).await.unwrap();
        drop(opened);
        assert_eq!(held(&path).unwrap().0, 10, "{what}");
        assert!(!head_path(&path).exists(), "{what}");
    }
    // Another build's head is that, and not a pair of ours.
    let mut older = one.clone();
    older.head.as_mut().unwrap()[8] ^= 1;
    older.lay(&path);
    let found = CACHE_FORMAT_VERSION ^ 1;
    assert_eq!(
        read_cache_file(&path).unwrap().unwrap_err(),
        CacheStatus::Unusable(Unusable::UnsupportedVersion { found })
    );
}

/// **A cache read while a run writes it is one of its saves, whole**: a reader
/// takes no lock, and meets the file between a head's moving out of it and
/// another's being written in, over and over.
#[tokio::test]
async fn a_cache_read_while_it_is_written_is_one_of_its_saves() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.gz.pgdt");
    let identity = identity(dir.path()).await;
    let (index, windows) = gzip_index();
    let mut store = CacheStore::begin(&made(&path), &path).unwrap();
    store.save(&mut head(&identity, Some(index.clone()), &scanned_through(0))).unwrap();
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        let reading = scope.spawn(|| {
            let (mut last, mut read) = (0, 0);
            while !done.load(Ordering::Relaxed) {
                let (map, held) = held(&path).expect("a save has finished");
                assert!(map >= last, "{map} after {last}");
                assert_eq!(held, windows);
                (last, read) = (map, read + 1);
            }
            read
        });
        for save in 1..400 {
            let map = scanned_through(save);
            let mut cache = head(&identity, Some(index.clone()), &map);
            match save % 3 {
                0 => store.save(&mut cache).unwrap(),
                _ => store.finish(&mut cache).unwrap(),
            }
        }
        done.store(true, Ordering::Relaxed);
        assert!(reading.join().unwrap() > 0);
    });
}

/// **A save that fails leaves the last one, and nothing beside it**: its head's
/// own file cannot be renamed over a directory.
#[tokio::test]
async fn a_failed_save_leaves_no_file_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.pgdt");
    let identity = identity(dir.path()).await;
    let index = scanned_through(1);
    let mut store = CacheStore::begin(&made(&path), &path).unwrap();
    std::fs::create_dir(head_path(&path)).unwrap();
    let failed = store.save(&mut head(&identity, None, &index)).expect_err("a directory there");
    let Error::File { doing, path: named, .. } = &failed else { panic!("{failed:?}") };
    assert_eq!((*doing, named), (WRITE_HEAD, &head_path(&path)));
    assert_eq!(listing(dir.path()), ["c.pgdt", "c.pgdt.head", "dump.sql"]);
}
