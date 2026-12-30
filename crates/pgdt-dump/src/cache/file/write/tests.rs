use std::cell::RefCell;
use std::sync::atomic::Ordering;

use pgdt_io::{BuiltOver, Extent, LocalFileSource};
use pgdt_model::{DumpIndex, calendar_end};

use super::super::layout::PREFIX_LEN;
use super::super::{
    CacheFile, CacheStatus, ContainerKind, StreamIndex, read_cache, read_cache_file,
};
use super::*;
use crate::cache::identity::SourceIdentity;
use crate::cache::{CacheMode, Unpaired, Unusable};

/// A cache's two files, as a kill at a step would leave them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::cache) struct Left {
    file: Option<Vec<u8>>,
    /// The journal.
    head: Option<Vec<u8>>,
}

impl Left {
    pub(in crate::cache) fn at(path: &Path) -> Left {
        Left { file: std::fs::read(path).ok(), head: std::fs::read(head_path(path)).ok() }
    }

    /// Put these at `path`.
    pub(in crate::cache) fn lay(&self, path: &Path) {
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

pub(in crate::cache) fn step(cache: &Path) {
    STEPS.with_borrow_mut(|steps| {
        if let Some(steps) = steps {
            steps.push(Left::at(cache));
        }
    });
}

/// What each step of `run` left, and between two where one of the files only
/// grew, that file cut halfway through what was written: a kill inside a write,
/// but the header's or a journal's prefix, one call of a few bytes.
pub(in crate::cache) fn steps_of(path: &Path, run: impl FnOnce()) -> Vec<Left> {
    STEPS.set(Some(vec![Left::at(path)]));
    run();
    let steps = STEPS.take().unwrap();
    let cut = |before: &Option<Vec<u8>>, after: &Option<Vec<u8>>, opening: u64| {
        let (before, after) = (before.as_ref()?, after.as_ref()?);
        (after.len() > before.len().max(opening as usize))
            .then(|| after[..before.len().midpoint(after.len())].to_vec())
    };
    let mut left = Vec::new();
    for pair in steps.windows(2) {
        let [before, after] = pair else { unreachable!() };
        left.push(before.clone());
        if let Some(file) = cut(&before.file, &after.file, HEADER_LEN) {
            left.push(Left { file: Some(file), head: after.head.clone() });
        }
        if let Some(head) = cut(&before.head, &after.head, PREFIX_LEN) {
            left.push(Left { file: before.file.clone(), head: Some(head) });
        }
    }
    left.extend(steps.last().cloned());
    left
}

/// A small dump's identity, standing in for any: nothing here compares it.
async fn identity(dir: &Path) -> SourceIdentity {
    let dump = dir.join("dump.sql");
    std::fs::write(&dump, b"-- a dump\n").unwrap();
    SourceIdentity::observe(LocalFileSource::open(&dump).unwrap().dump()).await.unwrap()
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

/// The cache at `path` written on from where it is read to, as a later run
/// writes it, and what that read.
fn later_run(path: &Path) -> (CacheStore, CacheFile) {
    let file = OpenOptions::new().read(true).write(true).open(path).unwrap();
    let (cache, kept) = read_cache(&file, path).unwrap().cache.unwrap();
    let written = Written::all_of(&cache);
    (CacheStore::over(&file, path, kept, written).unwrap(), cache)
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
/// write to either — over a cache begun, begun again over that, saved twice, saved again by a later
/// run, finished, saved again by one more, finished, given a window, finished again and
/// finished once more by a run that saved nothing before. Before the first
/// save there is none yet, and not one a run would refuse, whatever windows it
/// placed. What a run then does over each is go on from it: a finish leaves one
/// file.
#[tokio::test]
async fn a_kill_at_any_step_leaves_a_cache_that_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.gz.pgdt");
    let identity = identity(dir.path()).await;
    let (index, windows) = gzip_index();
    let maps: Vec<DumpIndex> = (0..18).map(scanned_through).collect();
    let mut store = None;
    // What a run saves: the first run's windows are its own to put in the file,
    // and a later one's are read through the cache it loaded.
    let index = RefCell::new(index);

    // What each stage does, and the maps a kill inside it may leave.
    type Stage<'a> = Box<dyn FnOnce(&mut Option<CacheStore>) + 'a>;
    let over = |store: &mut Option<CacheStore>| {
        // A later run's, over what this one left.
        let (later, loaded) = later_run(&path);
        index.replace(loaded.compression().unwrap().clone());
        *store = Some(later);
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
                store.as_mut().unwrap().keep(&b"a window nothing names"[..].into()).unwrap();
            }),
        ),
        (
            "begun again over one no save finished into",
            [None, None],
            Box::new(|store| {
                let file = OpenOptions::new().read(true).write(true).open(&path).unwrap();
                *store = Some(CacheStore::begin(&file, &path).unwrap());
            }),
        ),
        ("saved", [None, Some(1)], Box::new(|store| save(store, 1))),
        ("saved again", [Some(1), Some(2)], Box::new(|store| save(store, 2))),
        (
            "a later run's save over an unfinished cache",
            [Some(2), Some(8)],
            Box::new(|store| {
                over(store);
                save(store, 8);
            }),
        ),
        ("finished", [Some(8), Some(9)], Box::new(|store| finish(store, 9))),
        (
            "a later run's save",
            [Some(9), Some(14)],
            Box::new(|store| {
                over(store);
                save(store, 14);
            }),
        ),
        ("its finish", [Some(14), Some(15)], Box::new(|store| finish(store, 15))),
        (
            "a window over a finished cache",
            [Some(15), Some(15)],
            Box::new(|store| {
                over(store);
                store.as_mut().unwrap().keep(&b"another window nothing names"[..].into()).unwrap();
            }),
        ),
        ("a finish with no save since", [Some(15), Some(16)], Box::new(|store| finish(store, 16))),
        (
            "a finish over a finished cache",
            [Some(16), Some(17)],
            Box::new(|store| {
                over(store);
                finish(store, 17);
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
        let (mut store, cache) = later_run(&path);
        let loaded = cache.compression().cloned();
        store.finish(&mut head(&identity, loaded, &second)).unwrap();
        let again = std::fs::read(&path).unwrap();
        assert_eq!(again.len(), finished.len(), "one head");
        assert_eq!(stored(&again)[..whole.len()], whole);
        assert_eq!(held(&path), Some((2, windows.clone())));
    }
}

/// A cache in a directory of its own, as each of an unfinished parse, another
/// of the same and a finished one leaves it, and the dump it is of.
struct Caches {
    _dir: tempfile::TempDir,
    origin: pgdt_io::Origin,
    path: PathBuf,
    one: Left,
    other: Left,
    whole: Left,
}

async fn caches() -> Caches {
    let dir = tempfile::tempdir().unwrap();
    let identity = identity(dir.path()).await;
    let path = dir.path().join("c.pgdt");
    let index = scanned_through(3);
    let written = |finished: bool| {
        write_cache_file(&path, &mut head(&identity, None, &index), finished).unwrap();
        Left::at(&path)
    };
    let (one, other, whole) = (written(false), written(false), written(true));
    assert!(one.head.is_some() && whole.head.is_none());
    let origin = pgdt_io::Origin::local(dir.path().join("dump.sql"));
    Caches { origin, path, one, other, whole, _dir: dir }
}

/// What opening the cache at `path` is refused with, whether or not its open
/// claims it, the files left as they were.
async fn refused(origin: &pgdt_io::Origin, path: &Path, overwrite: bool) -> String {
    let left = Left::at(path);
    let mut said = Vec::new();
    for claims in [false, true] {
        let mode = CacheMode::enabled(path).with_overwrite_unusable(overwrite);
        let opened = mode.with_claim_at_open(claims).open(origin).await;
        said.push(opened.expect_err("refused").to_string());
        assert_eq!(Left::at(path), left, "left as it was: {said:?}");
    }
    assert_eq!(said[0], said[1]);
    said.remove(0)
}

/// **A cache's file and the head beside it that are not a pair are refused,
/// never read and never begun over** (`docs/design/decisions.md`, "D20"), each
/// shape naming the files to remove and no other: what is left once they are
/// gone is a cache, where the file holds its own map, and nothing otherwise. A
/// run told it may starts cold over any, leaving one file.
#[tokio::test]
async fn a_pair_that_does_not_match_is_refused() {
    let Caches { origin, path, one, other, whole, _dir } = caches().await;
    let pair = |file: &Left, head: &Left| Left { file: file.file.clone(), head: head.head.clone() };
    let mut older = one.clone();
    older.head.as_mut().unwrap()[8] ^= 1;
    let cut = Left { file: None, head: Some(one.head.as_ref().unwrap()[..20].to_vec()) };
    let begun = {
        remove_head(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        CacheStore::begin(&made(&path), &path).unwrap();
        Left::at(&path)
    };
    // What a run killed before its first save leaves is no pair, and no cache.
    for left in [begun.clone(), Left { file: None, ..begun.clone() }] {
        left.lay(&path);
        assert_eq!(read_cache_file(&path).unwrap().unwrap_err(), CacheStatus::Missing, "{left:?}");
    }
    let (file, beside) = (path.display().to_string(), head_path(&path).display().to_string());
    let (file, beside) = (format!("remove {file},"), format!("remove {beside}"));
    let (only_beside, both) = (format!("{beside},"), "remove both,".to_string());
    let alone = format!("{beside} alone,");
    for (what, left, how, removes) in [
        ("the head gone", Left { head: None, ..one.clone() }, Unpaired::NoMap, &file),
        (
            "the head emptied",
            Left { head: Some(Vec::new()), ..one.clone() },
            Unpaired::NoMap,
            &file,
        ),
        ("the file gone", Left { file: None, ..one.clone() }, Unpaired::NoCache, &only_beside),
        (
            "another build's, alone",
            Left { file: None, ..older.clone() },
            Unpaired::NoCache,
            &only_beside,
        ),
        (
            "the file emptied",
            Left { file: Some(Vec::new()), ..one.clone() },
            Unpaired::NoCache,
            &only_beside,
        ),
        ("no save in its own, another's map", pair(&begun, &other), Unpaired::AnothersMap, &both),
        ("another's head", pair(&one, &other), Unpaired::AnothersMap, &both),
        ("another build's head", older.clone(), Unpaired::AnothersMap, &both),
        ("a head cut short", pair(&one, &cut), Unpaired::AnothersMap, &both),
        ("another's, the file finished", pair(&whole, &one), Unpaired::StrayMap, &alone),
        ("another build's, the file finished", pair(&whole, &older), Unpaired::StrayMap, &alone),
        ("one cut short, the file finished", pair(&whole, &cut), Unpaired::StrayMap, &alone),
    ] {
        left.lay(&path);
        let found = read_cache_file(&path).unwrap().expect_err(what);
        assert_eq!(found, CacheStatus::Unusable(Unusable::Unpaired(how)), "{what}");
        let said = refused(&origin, &path, false).await;
        assert!(said.contains(removes.as_str()), "{what}: {said}");

        // As the refusal says, what is left is no longer refused.
        let (file, head) = match how {
            Unpaired::NoCache | Unpaired::StrayMap => (left.file.clone(), None),
            Unpaired::NoMap => (None, left.head.clone()),
            Unpaired::AnothersMap => (None, None),
        };
        Left { file, head }.lay(&path);
        let after = read_cache_file(&path).unwrap().map(|cache| cache.index.scanned_through);
        match how {
            Unpaired::StrayMap => assert_eq!(after, Ok(3), "{what}"),
            _ => assert_eq!(after, Err(CacheStatus::Missing), "{what}"),
        }

        left.lay(&path);
        let mode = CacheMode::enabled(&path).with_overwrite_unusable(true);
        let opened = mode.open(&origin).await.unwrap();
        let map = scanned_through(10);
        opened.writer.finish(&opened.watch, &opened.source, &map).await.unwrap();
        drop(opened);
        assert_eq!(held(&path).unwrap().0, 10, "{what}");
        assert!(!head_path(&path).exists(), "{what}");
    }
}

/// **A file pgdt did not write where a head goes is refused and never
/// replaced**, a run told it may overwrite the cache or not
/// (`docs/design/decisions.md`, "D20"): whatever is at the cache's path, a cache
/// the flag would otherwise replace among them.
#[tokio::test]
async fn a_head_pgdt_did_not_write_is_never_replaced() {
    let Caches { origin, path, one, whole, _dir, .. } = caches().await;
    let notes = Some(b"notes".to_vec());
    let mut older = one.file.clone().unwrap();
    older[8] ^= 1;
    let damaged = whole.file.as_ref().unwrap()[..40].to_vec();
    for (what, file) in [
        ("no cache", None),
        ("an empty file", Some(Vec::new())),
        ("an unfinished cache", one.file.clone()),
        ("a finished one", whole.file.clone()),
        ("another build's", Some(older)),
        ("a damaged one", Some(damaged)),
    ] {
        Left { file, head: notes.clone() }.lay(&path);
        let found = read_cache_file(&path).unwrap().expect_err(what);
        assert_eq!(found, CacheStatus::Unusable(Unusable::NotAHead), "{what}");
        for overwrite in [false, true] {
            let said = refused(&origin, &path, overwrite).await;
            let named = format!("{} is not a pgdt file", head_path(&path).display());
            assert!(said.starts_with(&named), "{what}: {said}");
        }
    }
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

/// **A journal removed from under the run writing it is made again whole by the
/// next save**, over a head inside the file or none; where it cannot be, the
/// save says so and the cache's file is left as it was.
#[tokio::test]
async fn a_journal_removed_while_it_is_written_is_made_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.pgdt");
    let identity = identity(dir.path()).await;
    let maps: Vec<DumpIndex> = (0..7).map(scanned_through).collect();
    let mut store = CacheStore::begin(&made(&path), &path).unwrap();
    for finished in [false, true] {
        if finished {
            store.finish(&mut head(&identity, None, &maps[3])).unwrap();
        }
        for map in [1, 2].map(|map| map + 3 * usize::from(finished)) {
            store.save(&mut head(&identity, None, &maps[map])).unwrap();
            std::fs::remove_file(head_path(&path)).unwrap();
            store.save(&mut head(&identity, None, &maps[map])).unwrap();
            assert_eq!(held(&path).unwrap().0, map as u64);
        }
    }

    let left = std::fs::read(&path).unwrap();
    std::fs::remove_file(head_path(&path)).unwrap();
    std::fs::create_dir(head_path(&path)).unwrap();
    let failed = store.save(&mut head(&identity, None, &maps[6])).expect_err("a directory there");
    let Error::File { doing, path: named, .. } = &failed else { panic!("{failed:?}") };
    assert_eq!((*doing, named), (REMOVE_HEAD, &head_path(&path)));
    assert_eq!(std::fs::read(&path).unwrap(), left);
    assert_eq!(listing(dir.path()), ["c.pgdt", "c.pgdt.head", "dump.sql"]);
}
