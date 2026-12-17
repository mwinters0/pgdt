//! A cache's file as the store of its windows ([`CacheStore`]): each appended
//! once, the head written beside the file while no parse has finished and
//! inside it once one has (`docs/design/decisions.md`, "D114").

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::hash::{BuildHasher, RandomState};
use std::io::{BufWriter, ErrorKind, Write};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bincode::error::EncodeError;

use pgdt_core::{EntryName, Error, Result};
use pgdt_io::{CompressionIndex, KeptWindow, WindowFile, WindowPlace, WindowProvider};

use super::layout::{HEADER_LEN, HeadAt, Header, Trailer, Version, head_path, prefix, read_prefix};
use super::read::{Heads, find};
use super::{CacheFileRef, Checksummed, OPEN_CACHE, READ_CACHE, WRITE_CACHE};

/// What [`Error::File`] says was being done to the head beside a cache.
const WRITE_HEAD: &str = "write the unfinished cache's map at";
/// What it says where that head was to be removed.
const REMOVE_HEAD: &str = "remove the unfinished cache's map at";

/// **A cache being written**, by the one run that may, and the one owner of its
/// file's end: every window is appended through it and every head written by
/// it, each call having it alone.
///
/// **A window is written once and never moved**, and is whole in the file
/// before a head names it. What the file holds past the last window a head
/// names is nothing's, and the next append writes over it.
///
/// **At every step a kill leaves the last save whole**: a head beside the file
/// is renamed into place, and the one inside is written over only once a later
/// one is beside and has reached the disk ([`CacheStore::open_end`]). Of two,
/// the later is the map.
pub(in crate::cache) struct CacheStore {
    file: File,
    path: PathBuf,
    /// The last head's version.
    version: Version,
    windows: Arc<WindowFile>,
    /// Whether the file ends with a head and its trailer.
    inside: bool,
    /// Whether a head is beside it.
    beside: bool,
    /// Where each stream's windows that no file of a window store held were
    /// put, and what they were read through.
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
            .field("beside", &self.beside)
            .finish_non_exhaustive()
    }
}

impl CacheStore {
    /// The cache at `path`, in `file`, whose map `version` is and whose windows
    /// `windows` holds, written on from there; `None` where it is not there any
    /// longer.
    pub(in crate::cache) fn over(
        file: &File,
        path: &Path,
        version: Version,
        windows: Arc<WindowFile>,
    ) -> Result<Option<CacheStore>> {
        let Ok(Some(heads)) = find(file, path)? else { return Ok(None) };
        if heads.version() != version {
            return Ok(None);
        }
        let Heads { inside, beside } = heads;
        Ok(Some(CacheStore {
            file: file.try_clone().map_err(|e| Error::file(OPEN_CACHE, path, e))?,
            path: path.to_path_buf(),
            version,
            windows,
            inside: inside.is_some(),
            beside: beside.is_some(),
            copied: Vec::new(),
        }))
    }

    /// A cache begun in `file`, at `path`, over whatever is there: an id of its
    /// own, no window and no head. **A head beside goes first**, so no kill
    /// leaves it beside a file it does not name.
    pub(in crate::cache) fn begin(file: &File, path: &Path) -> Result<CacheStore> {
        remove_head(path)?;
        let write = |cause| Error::file(WRITE_CACHE, path, cause);
        // An id tells one cache's two files from another's, and no more.
        let id = RandomState::new().hash_one((std::process::id(), std::time::SystemTime::now()));
        step(path);
        file.set_len(0).map_err(write)?;
        step(path);
        Header { id, head: HeadAt::Nowhere }.write(file).map_err(write)?;
        step(path);
        let kept = file.try_clone().map_err(|e| Error::file(OPEN_CACHE, path, e))?;
        Ok(CacheStore {
            windows: WindowFile::of_cache(kept, path.to_path_buf(), HEADER_LEN),
            file: file.try_clone().map_err(|e| Error::file(OPEN_CACHE, path, e))?,
            path: path.to_path_buf(),
            version: Version { id, save: 0 },
            inside: false,
            beside: false,
            copied: Vec::new(),
        })
    }

    /// Remove the head beside where it is this cache's, whose file is no longer
    /// at its path: one put there with another's file is that one's.
    pub(in crate::cache) fn remove_own_head(&self) -> Result<()> {
        let at = head_path(&self.path);
        let read = |cause| Error::file(READ_CACHE, &at, cause);
        let head = match File::open(&at) {
            Ok(head) => head,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(read(e)),
        };
        match read_prefix(&head).map_err(read)? {
            Ok(Some(version)) if version.id == self.version.id => remove_head(&self.path),
            _ => Ok(()),
        }
    }

    /// Append `window`.
    pub(in crate::cache) fn keep(&mut self, window: &[u8]) -> Result<KeptWindow> {
        self.open_end()?;
        let kept = self.windows.append(window)?;
        step(&self.path);
        Ok(kept)
    }

    /// **Save `cache` beside the file**, each window its indexes name put in the
    /// file first where it is not there. The file is left as it is but for
    /// them, so the map is written in one rename.
    pub(in crate::cache) fn save(&mut self, cache: &mut CacheFileRef<'_>) -> Result<()> {
        self.place(cache)?;
        let version = self.next();
        self.write_beside(version, |to| encode_head(to, version, cache))?;
        // Where a head is still inside, it says so until that one goes.
        if !self.inside {
            Header::moved(&self.file, HeadAt::Beside).map_err(|e| self.failed(e))?;
        }
        step(&self.path);
        Ok(())
    }

    /// **Save `cache` inside the file, a finished parse's one file**, its head
    /// and trailer ending it, which reaches the disk before the head beside is
    /// removed: a power cut may cost an unfinished cache its latest save, and a
    /// finished one nothing.
    ///
    /// Over a file already holding a head, the new one is written beside first,
    /// there being no other whole head while the file's is written over.
    pub(in crate::cache) fn finish(&mut self, cache: &mut CacheFileRef<'_>) -> Result<()> {
        self.place(cache)?;
        if self.inside {
            let version = self.next();
            self.write_beside(version, |to| encode_head(to, version, cache))?;
            self.open_end()?;
        }
        let (version, at) = (self.next(), self.windows.end());
        let write = |cause| Error::file(WRITE_CACHE, &self.path, cause);
        // What lies past the last window is nothing's.
        self.file.set_len(at).map_err(write)?;
        step(&self.path);
        let mut to = BufWriter::new(Upon { file: &self.file, at });
        let len =
            encode_head(&mut to, version, cache).map_err(|e| e.named(WRITE_CACHE, &self.path))?;
        to.write_all(&Trailer::bytes(version, len)).map_err(write)?;
        to.into_inner().map_err(|e| write(e.into_error()))?;
        step(&self.path);
        synced(&self.file).map_err(write)?;
        Header::moved(&self.file, HeadAt::Inside).map_err(write)?;
        step(&self.path);
        (self.version, self.inside) = (version, true);
        if self.beside {
            remove_head(&self.path)?;
            self.beside = false;
            step(&self.path);
        }
        Ok(())
    }

    /// **Make the file's end the last window's again**, which a head inside it
    /// takes: the head beside is then the map, the one inside copied there
    /// where there is none, and has reached the disk before that one is cut
    /// off.
    fn open_end(&mut self) -> Result<()> {
        if !self.inside {
            return Ok(());
        }
        if !self.beside {
            self.copy_beside()?;
        }
        let at = head_path(&self.path);
        File::open(&at)
            .and_then(|head| synced(&head))
            .map_err(|e| Error::file(WRITE_HEAD, &at, e))?;
        // The rename that named it, as far as the filesystem syncs one: some
        // refuse a directory.
        let dir = at.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let _ = File::open(dir).and_then(|dir| dir.sync_all());
        Header::moved(&self.file, HeadAt::Beside).map_err(|e| self.failed(e))?;
        step(&self.path);
        self.file.set_len(self.windows.end()).map_err(|e| self.failed(e))?;
        step(&self.path);
        self.inside = false;
        Ok(())
    }

    /// The head inside the file, copied beside it, its version its own.
    fn copy_beside(&mut self) -> Result<()> {
        let read = |cause| Error::file(READ_CACHE, &self.path, cause);
        let len = self.file.metadata().map_err(read)?.len();
        let trailer = Trailer::read(&self.file, len).map_err(read)?;
        let trailer = trailer.ok_or_else(|| read(ErrorKind::UnexpectedEof.into()))?;
        let file = self.file.try_clone().map_err(read)?;
        let mut left = Upon { file: &file, at: trailer.at }.upto(trailer.at + trailer.len);
        self.write_beside(trailer.version, |to| std::io::copy(&mut left, to).map_err(Encoding::Io))
    }

    /// Write the head `encode` writes, `version`'s, beside the file: into a file
    /// of its own renamed over the last one's, so either is whole.
    fn write_beside(
        &mut self,
        version: Version,
        encode: impl FnOnce(&mut BufWriter<File>) -> std::result::Result<u64, Encoding>,
    ) -> Result<()> {
        let at = head_path(&self.path);
        let new = beside(&at);
        let write = |cause| Error::file(WRITE_HEAD, &at, cause);
        let file = OpenOptions::new().write(true).create_new(true).open(&new).map_err(write)?;
        let written = (|| {
            let mut to = BufWriter::new(file);
            to.write_all(&prefix(version)).map_err(write)?;
            encode(&mut to).map_err(|e| e.named(WRITE_HEAD, &at))?;
            to.into_inner().map_err(|e| write(e.into_error()))?;
            step(&self.path);
            std::fs::rename(&new, &at).map_err(write)
        })();
        if written.is_err() {
            // Best-effort: the error being returned is the one worth reporting.
            let _ = std::fs::remove_file(&new);
            return written;
        }
        (self.version, self.beside) = (version, true);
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

    /// The next head's version.
    fn next(&self) -> Version {
        Version { save: self.version.save + 1, ..self.version }
    }

    fn failed(&self, cause: std::io::Error) -> Error {
        Error::file(WRITE_CACHE, &self.path, cause)
    }
}

/// Write `cache` to a file of its own at `path`, in place of any there: as a
/// finished parse leaves it, or with its head beside it. A test's, which holds
/// no lock.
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

/// Remove the head beside the cache at `path`, if there is one.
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
/// land: what a test reads the cache as one would leave it at.
#[cfg(not(test))]
fn step(_cache: &Path) {}
#[cfg(test)]
use self::tests::step;

/// Why a head was not written whole.
enum Encoding {
    Io(std::io::Error),
    Encoder(EncodeError),
}

impl Encoding {
    /// As the failure of what was being `doing` to the file at `path`.
    fn named(self, doing: &'static str, path: &Path) -> Error {
        match self {
            Self::Io(cause) => Error::file(doing, path, cause),
            Self::Encoder(cause) => Error::cache_encode(cause),
        }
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
    bincode::serde::encode_into_std_write(cache, &mut hashed, bincode::config::standard())
        .map_err(|e| match e {
            EncodeError::Io { inner, .. } => Encoding::Io(inner),
            other => Encoding::Encoder(other),
        })?;
    let (encoded, crc) = hashed.finish();
    to.write_all(&crc.to_le_bytes()).map_err(Encoding::Io)?;
    Ok(encoded + 4)
}

/// `file` from `at` on, written and read in order, its cursor left alone.
struct Upon<'a> {
    file: &'a File,
    at: u64,
}

impl<'a> Upon<'a> {
    /// What it reads, ending at `end`.
    fn upto(self, end: u64) -> std::io::Take<Self> {
        let len = end - self.at;
        std::io::Read::take(self, len)
    }
}

impl Write for Upon<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.file.write_at(buf, self.at)?;
        self.at += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl std::io::Read for Upon<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.file.read_at(buf, self.at)?;
        self.at += read as u64;
        Ok(read)
    }
}

/// The file a head is written into before it is renamed over `path`: in
/// `path`'s own directory, so the rename never crosses a filesystem, and named
/// `<head's file name>.<pid>-<n>.tmp`, unique to this process and this save,
/// so two saves of one cache, where its filesystem takes no lock, never write
/// into one file.
fn beside(path: &Path) -> PathBuf {
    static SAVES: AtomicU64 = AtomicU64::new(0);
    let mut name: OsString = path.file_name().map(ToOwned::to_owned).unwrap_or_default();
    name.push(format!(".{}-{}.tmp", std::process::id(), SAVES.fetch_add(1, Ordering::Relaxed)));
    path.with_file_name(name)
}

#[cfg(test)]
mod tests;
