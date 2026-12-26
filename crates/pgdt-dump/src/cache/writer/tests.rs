use std::io::Error as IoError;

use super::*;
use crate::cache::file::{Left, read_cache_file, steps_of};
use crate::cache::{CacheStatus, Held, Opened, StrictIdentity, Unpaired, Unusable};

/// A one-comment dump in its own directory, and the path of the cache beside
/// it.
fn sandbox() -> (tempfile::TempDir, pgdt_io::Origin, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql");
    std::fs::write(&dump, b"-- a dump\n").unwrap();
    let cache = super::super::colocated_path(&dump);
    (dir, pgdt_io::Origin::local(dump), cache)
}

async fn save_through(opened: &Opened, index: &DumpIndex) {
    opened.writer.save(&opened.watch, &opened.source, index).await.unwrap();
}

/// A map told from [`DumpIndex::default`] by what it has scanned.
fn scanned_through(scanned_through: u64) -> DumpIndex {
    DumpIndex { scanned_through, ..DumpIndex::default() }
}

/// What the cache at `path` says it has scanned through.
fn saved(path: &Path) -> u64 {
    read_cache_file(path).unwrap().expect("a cache is there").index.scanned_through
}

/// Whether `opened` is refused, and by which writer.
fn refused<T>(result: Result<T>) -> Option<OtherWriter> {
    match result {
        Ok(_) => None,
        Err(Error::CacheWrittenElsewhere { other, .. }) => Some(other),
        Err(e) => panic!("another refusal: {e}"),
    }
}

/// **A second open claiming a held cache is refused at its open, and one that
/// claims nothing goes on and saves nothing**, before the holder's first save
/// and after it; the lock goes with its holder.
#[tokio::test]
async fn a_held_cache_refuses_a_claim_and_takes_no_other_save() {
    let (_dir, origin, path) = sandbox();
    let mode = CacheMode::enabled(&path);
    let claiming = mode.clone().with_claim_at_open(true);

    let holder = claiming.open(&origin).await.unwrap();
    assert_eq!(holder.cache, Held::Missing, "the file made to be locked is no cache");
    assert_eq!(refused(claiming.open(&origin).await), Some(OtherWriter::Writing));
    let early = mode.open(&origin).await.unwrap();
    assert_eq!(early.cache, Held::Missing);
    assert_eq!(refused(early.writer.require()), Some(OtherWriter::Writing));
    save_through(&early, &scanned_through(1)).await;
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 0, "nothing was saved");

    for save in [2, 3] {
        save_through(&holder, &scanned_through(save)).await;
        assert_eq!(saved(&path), save);
        assert_eq!(refused(claiming.open(&origin).await), Some(OtherWriter::Writing));
        let late = mode.open(&origin).await.unwrap();
        save_through(&late, &scanned_through(1)).await;
        assert_eq!(saved(&path), save, "the holder's save stands");
    }

    drop(holder);
    // A run that has forgone its saves takes none back.
    save_through(&early, &scanned_through(1)).await;
    assert_eq!(saved(&path), 3);
    save_through(&claiming.open(&origin).await.unwrap(), &scanned_through(4)).await;
    assert_eq!(saved(&path), 4);
}

/// **A cache another run wrote, and finished, since this one read it is not
/// saved over**: the map this one built forward from is the older. One the
/// user removed meanwhile is made again.
#[tokio::test]
async fn a_cache_written_since_it_was_read_is_kept() {
    let (_dir, origin, path) = sandbox();
    let mode = CacheMode::enabled(&path);
    for before in [None, Some(1)] {
        let stale = mode.open(&origin).await.unwrap();
        assert_eq!(matches!(stale.cache, Held::Loaded(_)), before.is_some());
        save_through(&mode.open(&origin).await.unwrap(), &scanned_through(2)).await;
        assert_eq!(refused(stale.writer.require()), Some(OtherWriter::Wrote));
        save_through(&stale, &scanned_through(1)).await;
        assert_eq!(saved(&path), 2, "{before:?}");
    }
    let removed = mode.open(&origin).await.unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(path.with_file_name("dump.sql.pgdt.head")).unwrap();
    save_through(&removed, &scanned_through(1)).await;
    assert_eq!(saved(&path), 1);
}

/// **A run that saved nothing leaves nothing**: the empty file it made to
/// lock goes with it, a file it found stays as it was, and a cache it saved
/// stays. An empty file a kill left is read as no cache and claimed as one.
#[tokio::test]
async fn a_run_that_saves_nothing_leaves_nothing() {
    let (_dir, origin, path) = sandbox();
    let claiming = CacheMode::enabled(&path).with_claim_at_open(true);
    let opened = claiming.open(&origin).await.unwrap();
    assert!(path.exists(), "the file the lock is on");
    drop(opened);
    assert!(!path.exists());

    std::fs::write(&path, b"").unwrap();
    assert!(matches!(read_cache_file(&path), Ok(Err(CacheStatus::Missing))));
    drop(claiming.open(&origin).await.unwrap());
    assert!(path.exists(), "a file it did not make is left");
    let opened = claiming.open(&origin).await.unwrap();
    save_through(&opened, &scanned_through(1)).await;
    drop(opened);
    assert_eq!(saved(&path), 1);
}

/// **A cache no save finished into is removed so that a kill at any step leaves
/// none**, never a file whose map is missing, what still reads its windows
/// reading them after; and a journal another run has put there meanwhile, its
/// lock held or not, is left.
#[test]
fn a_kill_as_a_cache_is_removed_leaves_no_cache() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.pgdt");
    let begun = |path: &Path| {
        let Ok(Asked::Held(mut hold, None)) = ask(path, None, File::try_lock) else {
            panic!("nothing holds it")
        };
        assert!(hold.made);
        hold.store = Some(Box::new(CacheStore::begin(&hold.file, path).unwrap()));
        hold
    };
    let mut hold = begun(&path);
    let window = b"a window nothing names";
    let kept = hold.store.as_mut().unwrap().keep(&window[..].into()).unwrap();
    let stored = kept.file.read(kept.place).unwrap();
    let left = steps_of(&path, || drop(hold));
    assert!(left.len() > 4, "{} steps", left.len());
    let copy = dir.path().join("killed.pgdt");
    for (at, left) in left.iter().enumerate() {
        left.lay(&copy);
        let found = read_cache_file(&copy).unwrap();
        assert!(matches!(found, Err(CacheStatus::Missing)), "step {at}: {found:?}");
    }
    assert_eq!(*left.last().unwrap(), Left::at(&dir.path().join("nothing here")));
    assert_eq!(kept.file.read(kept.place).unwrap(), stored);

    let ours = begun(&path);
    let store = ours.store.as_ref().unwrap();
    std::fs::remove_file(&path).unwrap();
    let theirs = begun(&path);
    let theirs_left = Left::at(&path);
    remove_journal_left(store, &path);
    assert_eq!(Left::at(&path), theirs_left, "their lock held");
    let _ = theirs.file.unlock();
    remove_journal_left(store, &path);
    assert_eq!(Left::at(&path), theirs_left, "their lock released");
}

/// **Nothing but a regular file is an empty cache**: a device reads as empty
/// and is refused as no pgdt cache, so no save replaces it.
#[test]
fn a_device_is_no_empty_cache() {
    assert!(matches!(
        read_cache_file(Path::new("/dev/null")),
        Ok(Err(CacheStatus::Unusable(Unusable::NotACache)))
    ));
}

/// **A lock granted on a file the path no longer names is asked for again**:
/// the holder removed the one it made, or the user put another there, between
/// this run's opening it and its lock.
#[test]
fn a_lock_on_a_file_since_replaced_is_asked_for_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.pgdt");
    for replaced in [true, false] {
        std::fs::write(&path, b"the first").unwrap();
        let asks = std::cell::Cell::new(0);
        let asked = ask(&path, None, |file| {
            asks.set(asks.get() + 1);
            if asks.get() == 1 {
                std::fs::remove_file(&path).unwrap();
                if replaced {
                    std::fs::write(&path, b"the second one").unwrap();
                }
            }
            file.try_lock()
        });
        let Asked::Held(hold, None) = asked.unwrap() else { panic!("nothing holds it") };
        assert_eq!(asks.get(), 2);
        assert_eq!(hold.file.metadata().unwrap().len(), if replaced { 14 } else { 0 });
        assert_eq!(hold.made, !replaced);
    }
}

/// **A filesystem that takes no lock refuses no run**: the claim is none's,
/// and the writer saves as it would under one. An interrupted call is made
/// again, and a refusal of permission is another's lock, SMB's word for one
/// (RT37).
#[tokio::test]
async fn a_filesystem_that_takes_no_lock_is_written_without_one() {
    let (_dir, origin, path) = sandbox();
    let asks = std::cell::Cell::new(0);
    let asked = ask(&path, None, |_| {
        asks.set(asks.get() + 1);
        Err(TryLockError::Error(match asks.get() {
            1 => IoError::from(ErrorKind::Interrupted),
            _ => IoError::from(ErrorKind::Unsupported),
        }))
    });
    let Ok(Asked::Held(hold, Some(cause))) = asked else { panic!("not refused: {asked:?}") };
    assert_eq!((asks.get(), cause.kind(), hold.locked), (2, ErrorKind::Unsupported, false));
    let denied = |_: &File| Err(TryLockError::Error(IoError::from(ErrorKind::PermissionDenied)));
    assert!(matches!(ask(&path, None, denied), Ok(Asked::Taken)));

    // Each of two writers there saves, and what is left is one's whole save or a
    // pair refused, never one's map read with the other's file.
    let source = pgdt_io::LocalFileSource::open(origin.local_path().unwrap()).unwrap();
    let source = pgdt_io::OwnedSource::from(source);
    let watch = SourceWatch::open(source.dump(), StrictIdentity::ADVISORY).await.unwrap();
    let writer = || {
        let Ok(Asked::Held(hold, _)) =
            ask(&path, None, |_| Err(TryLockError::Error(IoError::from(ErrorKind::Unsupported))))
        else {
            panic!("a file is there to write")
        };
        let state = State { claim: Claim::Held(hold), seen: Sight::Nothing, base: None };
        CacheWriter { shared: Some(Arc::new(Shared { path: path.clone(), state: state.into() })) }
    };
    let (one, other) = (writer(), writer());
    for (n, writer) in [(1, &one), (2, &other), (3, &one)] {
        writer.require().unwrap();
        writer.save(&watch, &source, &scanned_through(n)).await.unwrap();
        match read_cache_file(&path).unwrap() {
            Ok(cache) => assert_eq!(cache.index.scanned_through, n),
            Err(status) => {
                let another_s = Unusable::Unpaired(Unpaired::AnothersMap);
                assert_eq!((n, status), (3, CacheStatus::Unusable(another_s)));
            }
        }
    }
}

/// **A cache this run may not write, or cannot make, is the read's or the
/// source's failure to name**: the open refuses nothing for it, and the pass
/// that would write it does, saying which.
#[tokio::test]
async fn a_cache_that_cannot_be_written_is_said_by_what_needs_it() {
    let (dir, _, _) = sandbox();
    let nowhere =
        CacheMode::enabled(dir.path().join("gone/dump.sql.pgdt")).with_claim_at_open(true);
    let writer = CacheWriter::opening(&nowhere).unwrap();
    let refused = writer.require().unwrap_err();
    assert!(refused.to_string().starts_with("cannot create the cache at "), "{refused}");

    let path = dir.path().join("read_only.pgdt");
    std::fs::write(&path, b"a cache").unwrap();
    let mut permissions = std::fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&path, permissions).unwrap();
    if OpenOptions::new().write(true).open(&path).is_ok() {
        // Nothing is kept from being written to whom permissions do not bind.
        return;
    }
    for claims in [true, false] {
        let mode = CacheMode::enabled(&path).with_claim_at_open(claims);
        let writer = CacheWriter::opening(&mode).unwrap();
        let refused = writer.require().unwrap_err();
        assert!(refused.to_string().starts_with("cannot write the cache at "), "{refused}");
    }
    assert_eq!(std::fs::read(&path).unwrap(), b"a cache");
}

/// **A cache the user removes while a run writes it is begun again by the next
/// save**, rather than written on where nothing names it; another put there
/// meanwhile is kept, and the run goes on without.
#[tokio::test]
async fn a_cache_removed_while_it_is_written_is_begun_again() {
    let (dir, origin, path) = sandbox();
    let claiming = CacheMode::enabled(&path).with_claim_at_open(true);
    let opened = claiming.open(&origin).await.unwrap();
    save_through(&opened, &scanned_through(1)).await;
    std::fs::remove_file(&path).unwrap();
    save_through(&opened, &scanned_through(2)).await;
    assert_eq!(saved(&path), 2);
    assert_eq!(refused(claiming.open(&origin).await), Some(OtherWriter::Writing), "locked too");

    let other = dir.path().join("other.pgdt");
    let another = CacheMode::enabled(&other).open(&origin).await.unwrap();
    let map = scanned_through(10);
    another.writer.finish(&another.watch, &another.source, &map).await.unwrap();
    std::fs::rename(&other, &path).unwrap();
    save_through(&opened, &scanned_through(3)).await;
    assert_eq!(saved(&path), 10, "the one put there");
    drop(opened);

    // One put there with its own map beside it keeps both.
    std::fs::remove_file(&path).unwrap();
    let opened = claiming.open(&origin).await.unwrap();
    save_through(&opened, &scanned_through(4)).await;
    save_through(&CacheMode::enabled(&other).open(&origin).await.unwrap(), &scanned_through(5))
        .await;
    std::fs::rename(&other, &path).unwrap();
    std::fs::rename(dir.path().join("other.pgdt.head"), dir.path().join("dump.sql.pgdt.head"))
        .unwrap();
    save_through(&opened, &scanned_through(6)).await;
    assert_eq!(saved(&path), 5, "the pair put there");
}

/// **The cache is read through the file the lock is asked for on, and one
/// saved since is kept**: a save after the read is another map than this run
/// builds forward from.
#[tokio::test]
async fn a_cache_is_read_through_the_file_to_be_locked() {
    let (_dir, origin, path) = sandbox();
    let mode = CacheMode::enabled(&path);
    save_through(&mode.open(&origin).await.unwrap(), &scanned_through(1)).await;
    let writer = CacheWriter::opening(&mode).unwrap();
    let read = writer.read().unwrap().expect("a cache is there");
    assert_eq!(read.index.scanned_through, 1);
    save_through(&mode.open(&origin).await.unwrap(), &scanned_through(2)).await;
    assert_eq!(refused(writer.require()), Some(OtherWriter::Wrote));
}

/// **The lock ends with its writer, whatever still reads the file**: a source
/// holds the cache it reads windows of open past the pass, by the open file
/// the lock is on.
#[test]
fn a_lock_ends_with_its_writer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.pgdt");
    std::fs::write(&path, b"a cache").unwrap();
    let claiming = CacheMode::enabled(&path).with_claim_at_open(true);
    let writer = CacheWriter::opening(&claiming).unwrap();
    let reading = match &writer.shared.as_ref().unwrap().state().claim {
        Claim::Held(hold) => hold.file.try_clone().unwrap(),
        other => panic!("nothing else holds it: {other:?}"),
    };
    assert_eq!(refused(CacheWriter::opening(&claiming)), Some(OtherWriter::Writing));
    drop(writer);
    assert_eq!(refused(CacheWriter::opening(&claiming)), None);
    drop(reading);
}
