use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::WindowProvider;
use crate::source::compressed::first_pass::PassWindows;
use crate::source::compressed::window::stored;

const SPILLING: Spilling = Spilling { make: "make", write: "write", read: "read" };

/// A cache's file holding nothing, in a directory of its own, and its path.
fn cache_file() -> (tempfile::TempDir, PathBuf, Arc<WindowFile>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.gz.pgdt");
    let mut made = std::fs::OpenOptions::new();
    let file = made.read(true).write(true).create_new(true).open(&path).unwrap();
    (dir, path.clone(), WindowFile::of_cache(file, path, 7))
}

/// A keeper that keeps windows while it is told to.
struct Keeper(Arc<WindowFile>, AtomicBool);

impl WindowKeeper for Keeper {
    fn keep(&self, window: &PlacedWindow<'_>) -> Result<Option<KeptWindow>> {
        self.1.load(Ordering::Relaxed).then(|| self.0.append(window)).transpose()
    }
}

/// **Windows are appended end to end, compressed or as they are handed
/// over, and each reads back by its place alone**: the first at the file's
/// stated end, the next where it ends. One whose bytes are no longer those
/// written is the cache's damage, naming it, and one past the file's end a
/// failed read of it.
#[test]
fn a_window_reads_back_from_where_it_was_appended() {
    let (_dir, path, file) = cache_file();
    let window = b"a window's rows\n".repeat(64);
    let first = file.append(&window[..].into()).unwrap().place;
    let held = stored::held(&window).unwrap();
    assert_eq!((first.offset, first.len as usize), (7, held.len()));
    let second = file.append_stored(&held).unwrap().place;
    assert_eq!((second.offset, second.len, second.crc), (first.end(), first.len, first.crc));
    assert_eq!(file.end(), second.end());
    for place in [first, second] {
        assert_eq!(file.read(place).unwrap(), held);
    }

    file.file.write_at(b"x", second.offset + 9).unwrap();
    assert_eq!(file.read(first).unwrap(), held);
    let damaged = Error::from(file.read(second).unwrap_err());
    assert!(
        matches!(&damaged, Error::CacheWindowDamaged { path: named } if *named == path),
        "{damaged:?}"
    );
    let past = WindowPlace { offset: second.end(), ..second };
    let failed = Error::from(file.read(past).unwrap_err());
    let Error::File { doing, path: named, .. } = &failed else { panic!("{failed:?}") };
    assert_eq!((*doing, named), ("read the cache at", &path));
}

/// **A pass's windows go to its store's keeper for as long as that keeps
/// them, and then to a file of its own**, each read back from whichever it is
/// in, and only those in a file answer where: an empty one is in none.
#[test]
fn a_pass_keeps_itself_what_its_store_s_keeper_does_not() {
    let (dir, _, file) = cache_file();
    let keeper = Arc::new(Keeper(Arc::clone(&file), AtomicBool::new(true)));
    let store = WindowStore::nameless_in(dir.path()).kept_by(Arc::clone(&keeper) as _);
    let windows = PassWindows::fresh(0, &store, &SPILLING);
    assert!(windows.place(0, 0, b"").unwrap());
    assert!(windows.place(1, 10_000, b"the first").unwrap());
    keeper.1.store(false, Ordering::Relaxed);
    assert!(windows.place(2, 20_000, b"the second").unwrap());

    let in_cache = |at: usize| windows.kept_window(at).map(|kept| Arc::ptr_eq(&kept.file, &file));
    assert_eq!([0, 1, 2].map(in_cache), [None, Some(true), Some(false)]);
    for (at, window) in [(1, &b"the first"[..]), (2, b"the second")] {
        let mut read = vec![0u8; window.len()];
        windows.read_window(at, &mut read).unwrap();
        assert_eq!(read, window);
    }
    assert!(windows.stored_window(0).unwrap().is_empty());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "its own has no name");
}
