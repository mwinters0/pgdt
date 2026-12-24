//! The window store: where a first pass keeps the windows it places
//! ([`WindowStore`]), each appended once in its stored form (`stored.rs`) to a
//! file its windows are read back from positionally ([`WindowFile`]) — the
//! caller's, through its [`WindowKeeper`], or else one of the pass's own with
//! no name (`docs/design/decisions.md`, "D115").

use std::fs::File;
use std::io::Write;
use std::num::NonZeroU64;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use pgdt_core::{Error, Result};

use super::super::budget::CheckpointBudget;
use super::super::spacing::CHECKPOINT_SPACING;
use super::stored::PlacedWindow;

/// What [`Error::File`] says was being done to a caller's file a window was
/// being appended to.
const WRITE_WINDOW: &str = "write a first pass's window to the cache at";
/// What it says where one was being read back.
const READ_WINDOW: &str = "read the cache at";

/// What a failure of a pass's own file was doing, each naming the codec whose
/// pass made it and then the directory it was made in: the file has no name
/// of its own, and the directory is the one a user can act on.
#[derive(Debug)]
pub(crate) struct Spilling {
    pub(crate) make: &'static str,
    pub(crate) write: &'static str,
    pub(crate) read: &'static str,
}

/// **Where a first pass keeps the windows it places**, handed to
/// [`open`](crate::open): the file of whoever will save the index, asked for
/// at each window ([`WindowStore::kept_by`]), and where there is none, or it
/// answers that there is none now, a file with no name the pass makes in a
/// directory — and the budget it places them within
/// ([`WindowStore::budgeted`]). [`WindowStore::default`] is the OS temp
/// directory and no keeper, at the default budget.
#[derive(Clone)]
pub struct WindowStore {
    dir: PathBuf,
    keeper: Option<Arc<dyn WindowKeeper>>,
    budget: CheckpointBudget,
    spacing: NonZeroU64,
}

impl WindowStore {
    /// Windows kept in a file with no name, made in `dir` at the first
    /// window holding any bytes that its budget affords.
    pub fn nameless_in(dir: impl Into<PathBuf>) -> WindowStore {
        let (budget, spacing) = (CheckpointBudget::DEFAULT, CHECKPOINT_SPACING);
        WindowStore { dir: dir.into(), keeper: None, budget, spacing }
    }

    /// Each window offered to `keeper` first.
    pub fn kept_by(self, keeper: Arc<dyn WindowKeeper>) -> WindowStore {
        WindowStore { keeper: Some(keeper), ..self }
    }

    /// A fresh pass's checkpoints placed within `budget`; one resumed goes on
    /// within the one its index was placed within.
    pub fn budgeted(self, budget: CheckpointBudget) -> WindowStore {
        WindowStore { budget, ..self }
    }

    /// The store, its budget past any window's: a test's, whose spacing is a
    /// few windows.
    #[cfg(test)]
    pub(crate) fn unbudgeted(self) -> WindowStore {
        self.budgeted(CheckpointBudget::basis_points(u32::MAX))
    }

    /// The store, a fresh pass's checkpoints placed `spacing` apart rather than
    /// at the shipped spacing: a test's, whose entry spans a few.
    #[cfg(any(test, feature = "test-support"))]
    pub fn spaced(self, spacing: NonZeroU64) -> WindowStore {
        WindowStore { spacing, ..self }
    }

    /// How far apart a fresh pass places its checkpoints.
    pub(crate) fn spacing(&self) -> NonZeroU64 {
        self.spacing
    }

    /// The budget a fresh pass places its checkpoints within.
    pub fn budget(&self) -> CheckpointBudget {
        self.budget
    }

    /// The directory a file with no name is made in.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// `window` as the keeper kept it, or `None` where none did.
    pub(crate) fn offer(&self, window: &PlacedWindow<'_>) -> Result<Option<KeptWindow>> {
        self.keeper.as_ref().map_or(Ok(None), |keeper| keeper.keep(window))
    }

    /// The file with no name, made in this store's directory, so nothing
    /// outlives the descriptors on it (`docs/design/runtime-invariants.md`,
    /// "RT24"), a failure saying it was `doing`.
    pub(crate) fn make(&self, doing: &'static Spilling) -> Result<Arc<WindowFile>> {
        let file =
            tempfile::tempfile_in(&self.dir).map_err(|e| Error::file(doing.make, &self.dir, e))?;
        Ok(WindowFile::nameless(file, &self.dir, doing))
    }
}

impl Default for WindowStore {
    fn default() -> Self {
        Self::nameless_in(std::env::temp_dir())
    }
}

impl std::fmt::Debug for WindowStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kept = self.keeper.is_some();
        f.debug_struct("WindowStore")
            .field("dir", &self.dir)
            .field("kept", &kept)
            .field("budget", &self.budget)
            .field("spacing", &self.spacing)
            .finish()
    }
}

/// Whoever saves an index and keeps its windows in a file of its own: a
/// cache. **Called with no lock of the pass's held**, so an implementor may
/// hold its own over a save that reads the pass's windows.
pub trait WindowKeeper: Send + Sync {
    /// Append `window`, which is never empty, to this keeper's file
    /// ([`WindowFile::append`]), or `None` where it keeps none now, the pass
    /// then keeping it itself.
    fn keep(&self, window: &PlacedWindow<'_>) -> Result<Option<KeptWindow>>;
}

/// Where a window's stored form sits in its file, and the CRC-32 of it: what a
/// cache persists of one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct WindowPlace {
    pub offset: u64,
    /// Zero for an empty window, which is stored as nothing.
    pub len: u32,
    pub crc: u32,
}

impl WindowPlace {
    /// Where the stored form ends.
    pub fn end(&self) -> u64 {
        self.offset.saturating_add(u64::from(self.len))
    }
}

/// A window, the file it is in and where.
#[derive(Debug, Clone)]
pub struct KeptWindow {
    pub file: Arc<WindowFile>,
    pub place: WindowPlace,
}

/// **A file windows are appended to**, each once and none rewritten, with one
/// owner of its end: an append holds it from the write's start, and one that
/// fails leaves it where it was, so the next is written over the part.
#[derive(Debug)]
pub struct WindowFile {
    file: File,
    home: Home,
    end: Mutex<u64>,
}

/// Whose file it is, which says what a failure of it names.
#[derive(Debug)]
enum Home {
    /// The cache at this path.
    Cache(PathBuf),
    /// A pass's own, with no name, made in this directory.
    Nameless(PathBuf, &'static Spilling),
}

impl WindowFile {
    /// `file`, the cache's at `path`, whose windows end at `end`.
    pub fn of_cache(file: File, path: PathBuf, end: u64) -> Arc<WindowFile> {
        Arc::new(WindowFile { file, home: Home::Cache(path), end: Mutex::new(end) })
    }

    /// `file`, which has no name and was made in `dir`, holding none.
    pub(crate) fn nameless(file: File, dir: &Path, doing: &'static Spilling) -> Arc<WindowFile> {
        let home = Home::Nameless(dir.to_path_buf(), doing);
        Arc::new(WindowFile { file, home, end: Mutex::new(0) })
    }

    /// Where the last window appended ends, and the next one begins.
    pub fn end(&self) -> u64 {
        *self.end.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Append `window` in its stored form.
    ///
    /// # Errors
    ///
    /// The write's, a disk filling partway through a pass: [`Error::File`],
    /// naming the cache, or the directory of a file with no name.
    pub fn append(self: &Arc<Self>, window: &PlacedWindow<'_>) -> Result<KeptWindow> {
        self.appending(|to| window.write_to(to))
    }

    /// Append a window already in its `stored` form, as it is.
    pub fn append_stored(self: &Arc<Self>, stored: &[u8]) -> Result<KeptWindow> {
        self.appending(|to| to.write_all(stored))
    }

    /// Append what `write` writes.
    fn appending(
        self: &Arc<Self>,
        write: impl FnOnce(&mut Appending<'_>) -> std::io::Result<()>,
    ) -> Result<KeptWindow> {
        let mut end = self.end.lock().unwrap_or_else(|e| e.into_inner());
        let mut to = Appending { file: &self.file, at: *end, crc: crc32fast::Hasher::new() };
        write(&mut to).map_err(|e| match &self.home {
            Home::Cache(path) => Error::file(WRITE_WINDOW, path, e),
            Home::Nameless(dir, doing) => Error::file(doing.write, dir, e),
        })?;
        let len = u32::try_from(to.at - *end).expect("a stored window is under 4 GiB");
        let place = WindowPlace { offset: *end, len, crc: to.crc.finalize() };
        *end = place.end();
        Ok(KeptWindow { file: Arc::clone(self), place })
    }

    /// The stored form at `place`, its CRC-32 checked.
    ///
    /// **A failing read names the cache, or the directory of a file with no
    /// name, inside its `io::Error`**, an [`Error::File`] as the payload
    /// ([`Error::into_io`]), so a [`WindowProvider`](super::WindowProvider)
    /// stays `io::Result` and the decode's `?` hands it back. **Bytes whose
    /// CRC-32 disagrees are the cache's damage**, handed back the same way as
    /// [`Error::CacheWindowDamaged`], never decompressed
    /// (`docs/design/decisions.md`, "D20").
    pub fn read(&self, place: WindowPlace) -> std::io::Result<Vec<u8>> {
        let failed = |e| match &self.home {
            Home::Cache(path) => Error::file(READ_WINDOW, path, e).into_io(),
            Home::Nameless(dir, doing) => Error::file(doing.read, dir, e).into_io(),
        };
        let mut stored = vec![0u8; place.len as usize];
        self.file.read_exact_at(&mut stored, place.offset).map_err(failed)?;
        if crc32fast::hash(&stored) == place.crc {
            return Ok(stored);
        }
        Err(match &self.home {
            Home::Cache(path) => Error::CacheWindowDamaged { path: path.clone() }.into_io(),
            Home::Nameless(..) => failed(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "a window read back is not the one written",
            )),
        })
    }
}

/// The file past `at`, where the next window goes, and the CRC-32 of what has
/// been written there.
struct Appending<'a> {
    file: &'a File,
    at: u64,
    crc: crc32fast::Hasher,
}

impl Write for Appending<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.file.write_at(buf, self.at)?;
        self.at += written as u64;
        self.crc.update(&buf[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
