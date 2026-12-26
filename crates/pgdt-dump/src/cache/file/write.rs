//! A cache's file as the store of its windows ([`CacheStore`]): each appended
//! once, the map kept in the journal beside the file while no parse has
//! finished and written inside it once one has (`docs/design/decisions.md`,
//! "D114", "D318").

use std::fs::File;
#[cfg(any(test, feature = "test-support"))]
use std::fs::OpenOptions;
use std::hash::{BuildHasher, RandomState};
use std::io::{BufWriter, ErrorKind, Read as _, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pgdt_core::{EntryName, Error, Result};
use pgdt_io::{
    CompressionIndex, KeptWindow, PlacedWindow, WindowFile, WindowPlace, WindowProvider,
};

use super::journal::{Encoding, Journal, Written, encode};
use super::layout::{
    CRC_LEN, HEADER_LEN, HeadAt, Header, Trailer, Upon, Version, head_path, read_prefix,
};
use super::read::Kept;
use super::{CacheFileRef, Checksummed, OPEN_CACHE, READ_CACHE, WRITE_CACHE};

/// What [`Error::File`] says was being done to the journal beside a cache.
const WRITE_HEAD: &str = "write the unfinished cache's map at";
/// What it says where that journal was to be removed.
const REMOVE_HEAD: &str = "remove the unfinished cache's map at";

/// **A cache being written**, by the one run that may, and the one owner of its
/// file's end and its journal's: every window and every save is appended
/// through it, each call having it alone.
///
/// **A window is written once and never moved**, and is whole in the file
/// before a save names it. What the file holds past the last window a save
/// names is nothing's, and the next append writes over it.
///
/// **At every step a kill leaves the last save whole**: one in the journal
/// stands whatever part of another follows it, and the head inside the file is
/// cut off only once the journal comes to the map without it and has reached
/// the disk ([`CacheStore::open_end`]). Of the two, the later is the map.
pub(in crate::cache) struct CacheStore {
    file: File,
    path: PathBuf,
    /// The last save's version.
    version: Version,
    windows: Arc<WindowFile>,
    /// The save of the head the file ends with, where it ends with one.
    inside: Option<u64>,
    /// The journal beside it: from the cache's start, or over a head inside
    /// from the first window or save since.
    journal: Option<Journal>,
    /// What of the map they hold.
    written: Written,
    /// Where each stream's windows that were not in this file were put, and
    /// what they were read through.
    copied: Vec<Copied>,
}

/// One stream's windows a save put in the file, so the next puts none of them
/// there again.
struct Copied {
    entry: Option<Arc<EntryName>>,
    from: Arc<dyn WindowProvider>,
    places: Vec<Option<WindowPlace>>,
}

impl std::fmt::Debug for CacheStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CacheStore")
            .field("path", &self.path)
            .field("version", &self.version)
            .field("inside", &self.inside)
            .field("journal", &self.journal.is_some())
            .finish_non_exhaustive()
    }
}

impl CacheStore {
    /// The cache at `path`, in `file`, written on from where it was read to,
    /// `kept`, which holds what is `written`.
    pub(in crate::cache) fn over(
        file: &File,
        path: &Path,
        kept: Kept,
        written: Written,
    ) -> Result<CacheStore> {
        let Kept { windows, version, inside, journal } = kept;
        let at = head_path(path);
        let journal = match journal.map(|kept| Journal::over(&at, kept.base, kept.end)).transpose()
        {
            // Gone since: the next save makes another.
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            journal => journal.map_err(|e| Error::file(WRITE_HEAD, &at, e))?,
        };
        Ok(CacheStore {
            file: file.try_clone().map_err(|e| Error::file(OPEN_CACHE, path, e))?,
            path: path.to_path_buf(),
            version,
            windows,
            inside,
            journal,
            written,
            copied: Vec::new(),
        })
    }

    /// A cache begun in `file`, at `path`, over whatever is there: an id of its
    /// own, no window, and a journal holding no save. **The journal is made ahead
    /// of the header**, so no kill after leaves this header without it: an empty
    /// file, and one beside a journal no save finished into, are each read as no
    /// cache yet.
    ///
    /// deficiency: KD249 — a journal already there is removed before the file
    /// under it is emptied, so a kill between the two, over a cache no save had
    /// finished into, leaves a header with no journal, refused as missing its
    /// map where it was read as no cache; and `Hold`'s drop removes the two in
    /// that order too. Emptying or removing the file first closes both.
    /// **(c) unowned**; promoted by the next change to either.
    /// **The header is on the disk before the first save**, so no power cut
    /// leaves a journal without its cache; one in the first moments may leave the
    /// file without its journal, a pair refused, which a sync of that too would
    /// have every cold run pay for.
    pub(in crate::cache) fn begin(file: &File, path: &Path) -> Result<CacheStore> {
        remove_head(path)?;
        let write = |cause| Error::file(WRITE_CACHE, path, cause);
        // An id tells one cache's two files from another's, and no more.
        let id = RandomState::new().hash_one((std::process::id(), std::time::SystemTime::now()));
        step(path);
        file.set_len(0).map_err(write)?;
        step(path);
        let kept = file.try_clone().map_err(|e| Error::file(OPEN_CACHE, path, e))?;
        let mut store = CacheStore {
            windows: WindowFile::of_cache(kept, path.to_path_buf(), HEADER_LEN),
            file: file.try_clone().map_err(|e| Error::file(OPEN_CACHE, path, e))?,
            path: path.to_path_buf(),
            version: Version { id, save: 0 },
            inside: None,
            journal: None,
            written: Written::default(),
            copied: Vec::new(),
        };
        store.journal()?;
        Header { id, head: HeadAt::Beside }.write(file).map_err(write)?;
        synced(file).map_err(write)?;
        step(path);
        Ok(store)
    }

    /// Remove the journal where it is this cache's, whose file is no longer at
    /// its path: one put there with another's file is that one's.
    pub(in crate::cache) fn remove_own_head(&self) -> Result<()> {
        let at = head_path(&self.path);
        let read = |cause| Error::file(READ_CACHE, &at, cause);
        let journal = match File::open(&at) {
            Ok(journal) => journal,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(read(e)),
        };
        match read_prefix(&journal).map_err(read)? {
            Ok(Some(version)) if version.id == self.version.id => remove_head(&self.path),
            _ => Ok(()),
        }
    }

    /// Append `window`.
    pub(in crate::cache) fn keep(&mut self, window: &PlacedWindow<'_>) -> Result<KeptWindow> {
        self.open_end()?;
        let kept = self.windows.append(window)?;
        step(&self.path);
        Ok(kept)
    }

    /// **Save `cache` in the journal**, what of it is not written there or in
    /// the head its frames go over, each window its indexes name put in the
    /// file first where it is not there.
    pub(in crate::cache) fn save(&mut self, cache: &mut CacheFileRef<'_>) -> Result<()> {
        self.place(cache)?;
        self.append(cache)
    }

    /// **Save `cache` inside the file, a finished parse's one file**, its head
    /// and trailer ending it, which reaches the disk before the journal is
    /// removed: a power cut may cost an unfinished cache its latest saves, and a
    /// finished one nothing.
    ///
    /// Over a file already holding a head, the journal takes the save and that
    /// head first, there being no other whole map while the file's is written
    /// over.
    pub(in crate::cache) fn finish(&mut self, cache: &mut CacheFileRef<'_>) -> Result<()> {
        self.place(cache)?;
        if self.inside.is_some() {
            self.append(cache)?;
            self.open_end()?;
        }
        let (version, at) = (self.next(), self.windows.end());
        let write = |cause| Error::file(WRITE_CACHE, &self.path, cause);
        // What lies past the last window is nothing's.
        self.file.set_len(at).map_err(write)?;
        step(&self.path);
        let mut to = BufWriter::new(Upon { file: &self.file, at });
        let len =
            encode_head(&mut to, version, cache).map_err(|e| named(e, WRITE_CACHE, &self.path))?;
        to.write_all(&Trailer::bytes(version, len)).map_err(write)?;
        to.into_inner().map_err(|e| write(e.into_error()))?;
        step(&self.path);
        synced(&self.file).map_err(write)?;
        Header::moved(&self.file, HeadAt::Inside).map_err(write)?;
        step(&self.path);
        (self.version, self.inside, self.journal) = (version, Some(version.save), None);
        self.written = Written::whole(cache);
        remove_head(&self.path)?;
        step(&self.path);
        Ok(())
    }

    /// Append what of `cache` is not written to the journal, as its next save.
    fn append(&mut self, cache: &CacheFileRef<'_>) -> Result<()> {
        let version = self.next();
        let mut changes = None;
        let (journal, written) = self.journal()?;
        let appended = journal.save(|to| {
            changes = Some(written.rest(cache, version.save, to)?);
            Ok(())
        });
        appended.map_err(|e| self.unsaved(e))?;
        self.written.take(changes.expect("a save was written"), cache.index);
        self.version = version;
        step(&self.path);
        #[cfg(any(test, feature = "test-support"))]
        self.checked(cache);
        Ok(())
    }

    /// Read the save just appended back, where a test asks it of every one
    /// ([`check_saves`]): **a finished map's last save writes it whole**, so
    /// nothing a finished run leaves behind it shows a change a save between missed.
    #[cfg(any(test, feature = "test-support"))]
    fn checked(&self, cache: &CacheFileRef<'_>) {
        use std::sync::atomic::Ordering::Relaxed;
        if !CHECKING.load(Relaxed) {
            return;
        }
        let read = super::read_cache_file(&self.path).unwrap().expect("the cache just saved");
        let saved = pgdt_model::DumpIndex { diagnostics: Vec::new(), ..cache.index.clone() };
        assert!(read.index == saved, "{}: a save is not its map", self.path.display());
        CHECKED.fetch_add(1, Relaxed);
    }

    /// The journal, and what of the map it and any head its frames go over
    /// hold: made where there is none at its path, over the head inside the
    /// file. **Where that is not the last save, the one before it having gone
    /// from under the run, the next writes the whole map.**
    fn journal(&mut self) -> Result<(&mut Journal, &Written)> {
        let at = head_path(&self.path);
        let write = |cause| Error::file(WRITE_HEAD, &at, cause);
        let held = match self.journal.take() {
            Some(journal) if names(&at, journal.file()).map_err(write)? => Some(journal),
            _ => None,
        };
        let journal = match held {
            Some(journal) => journal,
            None => {
                let base = self.inside.unwrap_or(0);
                if self.version.save != base {
                    self.written = Written::default();
                }
                remove_head(&self.path)?;
                let journal = Journal::made(&at, self.version.id, base).map_err(write)?;
                step(&self.path);
                journal
            }
        };
        Ok((self.journal.insert(journal), &self.written))
    }

    /// The journal on the disk, and its name as far as the filesystem syncs
    /// one: some refuse a directory.
    fn sync_journal(&mut self) -> Result<()> {
        let at = head_path(&self.path);
        let (journal, _) = self.journal()?;
        synced(journal.file()).map_err(|e| Error::file(WRITE_HEAD, &at, e))?;
        let dir = at.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let _ = File::open(dir).and_then(|dir| dir.sync_all());
        Ok(())
    }

    /// **Make the file's end the last window's again**, which a head inside it
    /// takes: the journal then holds the map without it, that head copied
    /// there where its frames go over it, and has reached the disk before it is
    /// cut off.
    fn open_end(&mut self) -> Result<()> {
        if self.inside.is_none() {
            return Ok(());
        }
        let (journal, _) = self.journal()?;
        if journal.base != 0 && !journal.holds_base {
            self.take_base()?;
        }
        self.sync_journal()?;
        Header::moved(&self.file, HeadAt::Beside).map_err(|e| self.failed(e))?;
        step(&self.path);
        self.file.set_len(self.windows.end()).map_err(|e| self.failed(e))?;
        step(&self.path);
        self.inside = None;
        Ok(())
    }

    /// The head inside the file copied into the journal, its frames going over
    /// it there.
    fn take_base(&mut self) -> Result<()> {
        let read = |cause| Error::file(READ_CACHE, &self.path, cause);
        let len = self.file.metadata().map_err(read)?.len();
        let trailer = Trailer::read(&self.file, len).map_err(read)?;
        let trailer = trailer.ok_or_else(|| read(ErrorKind::UnexpectedEof.into()))?;
        let mut head = Upon { file: &self.file, at: trailer.at }.take(trailer.len);
        let journal = self.journal.as_mut().expect("a journal to copy it into");
        let taken = journal.take_base(&mut head);
        taken.map_err(|e| self.unsaved(e))?;
        step(&self.path);
        Ok(())
    }

    /// Put each window `cache`'s streams name in the file where it is not there,
    /// and state where each is.
    ///
    /// **A window a first pass placed is there already** ([`CacheStore::keep`]),
    /// and so is one this cache was loaded with. Any other is copied in its
    /// stored form, once: one a pass kept in a file of its own, one of a cache
    /// since removed, and a seek table's, which no pass places.
    fn place(&mut self, cache: &mut CacheFileRef<'_>) -> Result<()> {
        for stream in &mut cache.streams {
            stream.windows = self.places(&stream.entry, &stream.index)?;
        }
        Ok(())
    }

    /// Where each of `index`'s windows is in the file, `entry`'s stream's.
    fn places(
        &mut self,
        entry: &Option<Arc<EntryName>>,
        index: &CompressionIndex,
    ) -> Result<Vec<WindowPlace>> {
        let (Some(count), Some(from)) = (index.window_count(), index.window_provider()) else {
            return Ok(vec![WindowPlace::default(); index.window_count().unwrap_or(0)]);
        };
        let same = |copied: &Copied| {
            let provider = |from: &Arc<dyn WindowProvider>| Arc::as_ptr(from).cast::<()>();
            copied.entry == *entry && provider(&copied.from) == provider(from)
        };
        let held = self.copied.iter().position(same);
        let mut copied = held.map(|at| self.copied.swap_remove(at).places).unwrap_or_default();
        copied.resize(count, None);
        let mut places = Vec::with_capacity(count);
        for (checkpoint, copied) in copied.iter_mut().enumerate() {
            places.push(match (index.window_len(checkpoint), from.kept_window(checkpoint)) {
                (None | Some(0), _) => WindowPlace::default(),
                (_, Some(kept)) if Arc::ptr_eq(&kept.file, &self.windows) => kept.place,
                _ => match copied {
                    Some(place) => *place,
                    None => {
                        let stored = index.stored_window(checkpoint)?;
                        self.open_end()?;
                        let place = self.windows.append_stored(&stored)?.place;
                        step(&self.path);
                        *copied.insert(place)
                    }
                },
            });
        }
        if copied.iter().any(Option::is_some) {
            // One stream's, whatever its last save read it through.
            self.copied.retain(|copied| copied.entry != *entry);
            let (entry, from) = (entry.clone(), Arc::clone(from));
            self.copied.push(Copied { entry, from, places: copied });
        }
        Ok(places)
    }

    /// The next save's version.
    fn next(&self) -> Version {
        Version { save: self.version.save + 1, ..self.version }
    }

    fn failed(&self, cause: std::io::Error) -> Error {
        Error::file(WRITE_CACHE, &self.path, cause)
    }

    /// The failure of an append to the journal.
    fn unsaved(&self, failed: Encoding) -> Error {
        named(failed, WRITE_HEAD, &head_path(&self.path))
    }
}

/// Write `cache` to a file of its own at `path`, in place of any there: as a
/// finished parse leaves it, or with its journal beside it. A test's, which
/// holds no lock.
#[cfg(any(test, feature = "test-support"))]
pub fn write_cache_file(path: &Path, cache: &mut CacheFileRef<'_>, finished: bool) -> Result<()> {
    // A new file rather than the old one begun again, whose windows `cache`
    // may be read through.
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            return Err(Error::file(WRITE_CACHE, path, e));
        }
        _ => {}
    }
    let made = OpenOptions::new().read(true).write(true).create_new(true).open(path);
    let file = made.map_err(|e| Error::file(WRITE_CACHE, path, e))?;
    let mut store = CacheStore::begin(&file, path)?;
    match finished {
        true => store.finish(cache),
        false => store.save(cache),
    }
}

/// Have every save into a journal from here on, in this process, read back and
/// held to the map it saved, answering how many have been: a test's.
#[cfg(any(test, feature = "test-support"))]
pub fn check_saves() -> &'static std::sync::atomic::AtomicUsize {
    CHECKING.store(true, std::sync::atomic::Ordering::Relaxed);
    &CHECKED
}

#[cfg(any(test, feature = "test-support"))]
static CHECKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(any(test, feature = "test-support"))]
static CHECKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Whether `path` names `file`, rather than nothing or another put there since.
pub(in crate::cache) fn names(path: &Path, file: &File) -> std::io::Result<bool> {
    let held = file.metadata()?;
    match std::fs::metadata(path) {
        Ok(named) => Ok((named.dev(), named.ino()) == (held.dev(), held.ino())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Remove the journal beside the cache at `path`, if there is one.
fn remove_head(path: &Path) -> Result<()> {
    let at = head_path(path);
    match std::fs::remove_file(&at) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(Error::file(REMOVE_HEAD, &at, e)),
        _ => Ok(()),
    }
}

/// `file`'s bytes on the disk, where its filesystem syncs at all.
fn synced(file: &File) -> std::io::Result<()> {
    match file.sync_all() {
        Err(e) if matches!(e.kind(), ErrorKind::InvalidInput | ErrorKind::Unsupported) => Ok(()),
        done => done,
    }
}

/// Between two writes to the files of the cache at the path, where a kill may
/// land: what a test reads the cache as one would leave it at. **A new write
/// owes one on each side**, `a_kill_at_any_step_leaves_a_cache_that_loads`
/// reading the files at every step.
#[cfg(not(test))]
fn step(_cache: &Path) {}
#[cfg(test)]
use self::tests::step;

/// `failed` as the failure of what was being `doing` to the file at `path`.
fn named(failed: Encoding, doing: &'static str, path: &Path) -> Error {
    match failed {
        Encoding::Io(cause) => Error::file(doing, path, cause),
        Encoding::Encoder(cause) => Error::cache_encode(cause),
    }
}

/// Write `cache`'s head, `version`'s, to `to`: its encoding, streamed, and the
/// CRC-32 of the two. Answers how many bytes it came to.
fn encode_head(
    to: &mut impl Write,
    version: Version,
    cache: &CacheFileRef<'_>,
) -> std::result::Result<u64, Encoding> {
    let mut hashed = Checksummed::new(&mut *to, &version.bytes());
    encode(&mut hashed, cache)?;
    let (encoded, crc) = hashed.finish();
    to.write_all(&crc.to_le_bytes())?;
    Ok(encoded + CRC_LEN)
}

#[cfg(test)]
mod tests;
