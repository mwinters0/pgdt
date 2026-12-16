//! The window store: where a first pass keeps the windows it places, each
//! appended in its stored form (`stored.rs`) as it is placed and read back
//! positionally, as a loaded cache's window section is — a file of its own with
//! no name, made in the directory [`open`](crate::open)'s caller names
//! (`docs/design/decisions.md`, "D115").

use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use pgdt_core::{Error, Result};

use super::stored;

/// What a failure of the spill file was doing, each naming the codec whose
/// pass made it and then the directory it was made in: the file has no name
/// of its own, and the directory is the one a user can act on — the cache's,
/// or the temp directory.
pub(crate) struct Spilling {
    pub(crate) make: &'static str,
    pub(crate) write: &'static str,
    pub(crate) read: &'static str,
}

/// Every window a pass has placed from checkpoint `base` on, stored in its
/// spill file for as long as an index carrying it lives — the one the pass hands
/// over included. A codec's provider reads those before `base` through the
/// index it resumed over.
///
/// **Only where each window sits is resident**, one entry a checkpoint, the
/// index's own term, which no charge bills (`KD26`). The file is made at
/// the first window holding any bytes, so a pass that places none — a file
/// under the spacing, or one resumed into its last unit — makes none, and
/// never at open: `info` and the DataFusion provider open a pass before
/// refusing to scan, and an unwritable directory would refuse them too.
pub(crate) struct WindowStore {
    /// The first checkpoint whose window is held here.
    base: usize,
    /// The directory the spill file is made in.
    dir: PathBuf,
    /// What a failure says it was doing.
    doing: &'static Spilling,
    placed: RwLock<Placed>,
}

/// The spill file and where each window the pass placed sits in it.
#[derive(Default)]
struct Placed {
    /// Made at the first window with any bytes.
    file: Option<File>,
    /// Each placed checkpoint's window: its offset in `file` and its stored
    /// length, zero for an empty one.
    at: Vec<(u64, u32)>,
    /// Where the next window is written.
    end: u64,
}

impl WindowStore {
    /// The windows a pass places from checkpoint `base` on, spilled into
    /// `dir`, a failure saying it was `doing`: none yet.
    pub(crate) fn after(base: usize, dir: &Path, doing: &'static Spilling) -> WindowStore {
        WindowStore { base, dir: dir.to_path_buf(), doing, placed: RwLock::default() }
    }

    /// The first checkpoint whose window is held here.
    pub(crate) fn base(&self) -> usize {
        self.base
    }

    /// Checkpoint `checkpoint` was placed with `window`: compressed to the
    /// store's end, unless it lies before `base` — one the resumed index
    /// already held, placed again.
    ///
    /// # Errors
    ///
    /// A spill file that cannot be made — never answered by holding the
    /// window in memory instead — or a write to it that fails, a disk filling
    /// partway through a pass: [`Error::File`], naming its directory.
    pub(crate) fn place(&self, checkpoint: usize, window: &[u8]) -> Result<()> {
        if checkpoint < self.base {
            return Ok(());
        }
        let mut guard = self.placed.write().unwrap_or_else(|e| e.into_inner());
        let placed = &mut *guard;
        debug_assert_eq!(
            checkpoint,
            self.base + placed.at.len(),
            "checkpoints are placed in order"
        );
        let offset = placed.end;
        let mut len = 0;
        if !window.is_empty() {
            let file = match &mut placed.file {
                Some(file) => file,
                none => none.insert(self.make()?),
            };
            len = stored::write(window, Appending { file, at: offset })
                .map_err(|e| Error::file(self.doing.write, &self.dir, e))?;
        }
        placed.at.push((offset, u32::try_from(len).expect("a stored window is under 4 GiB")));
        placed.end += len;
        Ok(())
    }

    /// The spill file, made in `dir` with no name, so nothing outlives the
    /// descriptors on it (`docs/design/runtime-invariants.md`, "RT24").
    fn make(&self) -> Result<File> {
        tempfile::tempfile_in(&self.dir).map_err(|e| Error::file(self.doing.make, &self.dir, e))
    }

    /// The stored form of checkpoint `checkpoint`'s window, at or past
    /// `base`: nothing for an empty one.
    ///
    /// A failed read back names the spill file's directory inside its
    /// `io::Error`, an [`Error::File`] as the payload ([`Error::into_io`]), so
    /// a codec's window provider stays `io::Result`, as a cache's windows do.
    pub(crate) fn stored(&self, checkpoint: usize) -> std::io::Result<Vec<u8>> {
        let placed = self.placed.read().unwrap_or_else(|e| e.into_inner());
        let &(offset, len) = checkpoint
            .checked_sub(self.base)
            .and_then(|at| placed.at.get(at))
            .ok_or_else(|| std::io::Error::other("a checkpoint the pass has not placed"))?;
        let mut stored = vec![0u8; len as usize];
        if let Some(file) = placed.file.as_ref().filter(|_| len > 0) {
            file.read_exact_at(&mut stored, offset)
                .map_err(|e| Error::file(self.doing.read, &self.dir, e).into_io())?;
        }
        Ok(stored)
    }

    /// The windows of a pass from the file's start, spilled into `file` as
    /// though it had been made in `dir`: a spill file whose writes or reads
    /// fail, on any filesystem.
    #[cfg(test)]
    pub(crate) fn spilling_into(file: File, dir: &Path, doing: &'static Spilling) -> WindowStore {
        let store = Self::after(0, dir, doing);
        store.placed.write().unwrap().file = Some(file);
        store
    }
}

/// The store's file past `at`, where the next window goes: a write failing
/// partway leaves bytes no window is named in, which the next one's write over.
struct Appending<'a> {
    file: &'a File,
    at: u64,
}

impl Write for Appending<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.file.write_at(buf, self.at)?;
        self.at += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
