use std::io::{Error as IoError, Write as _};

use super::*;
use crate::cache::file::read_cache_file;
use crate::cache::{CacheStatus, Held, Opened, StrictIdentity};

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
    opened.writer.save(&opened.watch, opened.source.as_ref(), index).await.unwrap();
}

/// A map told from [`DumpIndex::default`] by what it has scanned.
fn scanned_through(scanned_through: u64) -> DumpIndex {
    DumpIndex { scanned_through, ..DumpIndex::default() }
}

/// What the cache at `path` says it has scanned through.
fn held(path: &Path) -> u64 {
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
/// and after it, the file at the path being another by then; the lock goes
/// with its holder.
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
        assert_eq!(held(&path), save);
        assert_eq!(refused(claiming.open(&origin).await), Some(OtherWriter::Writing));
        let late = mode.open(&origin).await.unwrap();
        save_through(&late, &scanned_through(1)).await;
        assert_eq!(held(&path), save, "the holder's save stands");
    }

    drop(holder);
    // A run that has forgone its saves takes none back.
    save_through(&early, &scanned_through(1)).await;
    assert_eq!(held(&path), 3);
    save_through(&claiming.open(&origin).await.unwrap(), &scanned_through(4)).await;
    assert_eq!(held(&path), 4);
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
        assert_eq!(held(&path), 2, "{before:?}");
    }
    let removed = mode.open(&origin).await.unwrap();
    std::fs::remove_file(&path).unwrap();
    save_through(&removed, &scanned_through(1)).await;
    assert_eq!(held(&path), 1);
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
    assert_eq!(held(&path), 1);
}

/// **Nothing but a regular file is an empty cache**: a device reads as empty
/// and is refused as no pgdt cache, so no save replaces it.
#[test]
fn a_device_is_no_empty_cache() {
    assert!(matches!(
        read_cache_file(Path::new("/dev/null")),
        Ok(Err(CacheStatus::Unusable(pgdt_core::Unusable::NotACache)))
    ));
}

/// **A lock granted on a file the path no longer names is asked for again**:
/// the holder replaced it by a save, or removed the one it made, between this
/// run's opening it and its lock.
#[test]
fn a_lock_on_a_replaced_file_is_asked_for_again() {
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
        let Asked::Locked(lock, as_found) = asked.unwrap() else { panic!("nothing holds it") };
        assert_eq!((asks.get(), as_found), (2, false));
        assert_eq!(lock.file.metadata().unwrap().len(), if replaced { 14 } else { 0 });
        assert_eq!(lock.made, !replaced);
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
    let Ok(Asked::Refused(cause)) = asked else { panic!("not refused: {asked:?}") };
    assert_eq!((asks.get(), cause.kind()), (2, ErrorKind::Unsupported));
    let denied = |_: &File| Err(TryLockError::Error(IoError::from(ErrorKind::PermissionDenied)));
    assert!(matches!(ask(&path, None, denied), Ok(Asked::Taken)));

    let source = pgdt_io::LocalFileSource::open(origin.local_path().unwrap()).unwrap();
    let watch = SourceWatch::open(&source, StrictIdentity::ADVISORY).await.unwrap();
    let writer = || CacheWriter {
        path: Some(path.clone()),
        claim: Mutex::new(unlocked(&path, &IoError::from(ErrorKind::Unsupported))),
    };
    let (one, other) = (writer(), writer());
    for (n, writer) in [(1, &one), (2, &other), (3, &one)] {
        writer.require().unwrap();
        writer.save(&watch, &source, &scanned_through(n)).await.unwrap();
        assert_eq!(held(&path), n);
    }
}

/// **A save whose new file takes no lock leaves the run going on without
/// one**, rather than believing it still holds the one that went with the
/// file it replaced.
#[test]
fn a_save_that_loses_the_lock_goes_on_without_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.pgdt");
    let writer = CacheWriter::opening(&CacheMode::enabled(&path).with_claim_at_open(true)).unwrap();
    let mut file = File::create(dir.path().join("saved")).unwrap();
    file.write_all(b"a cache").unwrap();
    std::fs::rename(dir.path().join("saved"), &path).unwrap();
    let locked = Err(IoError::from(ErrorKind::Unsupported));
    writer.keep(&path, Saved { file, locked });
    assert!(matches!(*writer.claim.lock().unwrap(), Claim::Unlocked));
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"a cache",
        "the replaced file's lock removed nothing"
    );
}

/// **A cache this run may not write is locked through a descriptor that only
/// reads**, a save replacing it, and one where none can be made is the read's
/// or the source's failure to name: the open refuses nothing for it, and the
/// pass that would write it does.
#[tokio::test]
async fn a_cache_that_cannot_be_opened_is_said_by_what_needs_it() {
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
    let claiming = CacheMode::enabled(&path).with_claim_at_open(true);
    let writer = CacheWriter::opening(&claiming).unwrap();
    assert!(matches!(*writer.claim.lock().unwrap(), Claim::Held(_)));
}

/// **The cache is read through the file the lock is asked for on**: one put
/// at the path after the writer found its file is not the one read, so this
/// run saves nothing over it.
#[tokio::test]
async fn a_cache_is_read_through_the_file_to_be_locked() {
    let (_dir, origin, path) = sandbox();
    let mode = CacheMode::enabled(&path);
    save_through(&mode.open(&origin).await.unwrap(), &scanned_through(1)).await;
    let writer = CacheWriter::opening(&mode).unwrap();
    save_through(&mode.open(&origin).await.unwrap(), &scanned_through(2)).await;
    let read = writer.read(&path).unwrap().expect("a cache is there");
    assert_eq!(read.index.scanned_through, 1);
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
    let reading = match &*writer.claim.lock().unwrap() {
        Claim::Held(lock) => lock.file.try_clone().unwrap(),
        other => panic!("nothing else holds it: {other:?}"),
    };
    assert_eq!(refused(CacheWriter::opening(&claiming)), Some(OtherWriter::Writing));
    drop(writer);
    assert_eq!(refused(CacheWriter::opening(&claiming)), None);
    drop(reading);
}
