//! Where a first pass keeps its windows, whatever its codec: those it places
//! in its window store, and those of the index it resumed over through that
//! index's own provider.

use std::sync::{Arc, RwLock};

use pgdt_core::Result;

use super::super::WindowProvider;
use super::super::window::{KeptWindow, Spilling, WindowFile, WindowStore};

/// Every window a pass has placed from checkpoint `base` on, kept in its
/// store's file for as long as an index carrying it lives — the one the pass
/// hands over included — and before them those of the index it was resumed
/// over, read through that index's own provider: what a saved index's windows
/// are read through.
///
/// **Only where each window sits is resident**, one entry a checkpoint, the
/// index's own term, which no charge bills (`KD26`). The keeper is first
/// asked, or the pass's own file made, at the first window holding any bytes,
/// so a pass that places none — a file under the spacing, or one resumed into
/// its last unit — asks for none, and never at open: `info` and the DataFusion
/// provider open a pass before refusing to scan, and an unwritable directory
/// would refuse them too.
pub(crate) struct PassWindows {
    /// The resumed index's provider, for the checkpoints before `base`.
    earlier: Option<Arc<dyn WindowProvider>>,
    /// The first checkpoint whose window is held here.
    base: usize,
    store: WindowStore,
    /// What a failure of the pass's own file says it was doing.
    doing: &'static Spilling,
    placed: RwLock<Placed>,
}

/// The windows the pass placed.
#[derive(Default)]
struct Placed {
    /// The pass's own file, made at the first window its store's keeper did
    /// not keep.
    own: Option<Arc<WindowFile>>,
    /// Each placed checkpoint's window, `None` for an empty one.
    at: Vec<Option<KeptWindow>>,
}

impl PassWindows {
    /// The windows of a pass from the file's start, kept in `store`, a
    /// failure of its own file saying it was `doing`: none yet.
    pub(crate) fn fresh(store: &WindowStore, doing: &'static Spilling) -> PassWindows {
        Self::after(None, 0, store, doing)
    }

    /// The windows of a pass resumed over an index of `base` checkpoints,
    /// whose own are read through `earlier`, kept in `store`.
    pub(crate) fn after(
        earlier: Option<Arc<dyn WindowProvider>>,
        base: usize,
        store: &WindowStore,
        doing: &'static Spilling,
    ) -> PassWindows {
        PassWindows { earlier, base, store: store.clone(), doing, placed: RwLock::default() }
    }

    /// Checkpoint `checkpoint` was placed with `window`: appended to the
    /// store's file, unless it lies before `base` — one the resumed index
    /// already held, placed again.
    ///
    /// **The append is made with no lock of this pass's held**, a keeper
    /// holding its own over a save that reads these windows; one pass places
    /// them, in order.
    ///
    /// # Errors
    ///
    /// The keeper's; a file with no name that cannot be made — never answered
    /// by holding the window in memory instead — or a write to either that
    /// fails.
    pub(crate) fn place(&self, checkpoint: usize, window: &[u8]) -> Result<()> {
        if checkpoint < self.base {
            return Ok(());
        }
        let kept = match window.is_empty() {
            true => None,
            false => Some(match self.store.offer(window)? {
                Some(kept) => kept,
                None => self.own()?.append(window)?,
            }),
        };
        let mut placed = self.placed.write().unwrap_or_else(|e| e.into_inner());
        debug_assert_eq!(
            checkpoint,
            self.base + placed.at.len(),
            "checkpoints are placed in order"
        );
        placed.at.push(kept);
        Ok(())
    }

    /// The pass's own file, made where it has none.
    fn own(&self) -> Result<Arc<WindowFile>> {
        let mut placed = self.placed.write().unwrap_or_else(|e| e.into_inner());
        if let Some(own) = &placed.own {
            return Ok(Arc::clone(own));
        }
        let made = self.store.make(self.doing)?;
        Ok(Arc::clone(placed.own.insert(made)))
    }

    /// The window of `checkpoint`, at or past `base`, where the pass placed it.
    fn at(&self, checkpoint: usize) -> Option<Option<KeptWindow>> {
        let placed = self.placed.read().unwrap_or_else(|e| e.into_inner());
        placed.at.get(checkpoint - self.base).cloned()
    }

    /// The windows of a pass from the file's start, its own file `file` as
    /// though it had been made in `dir`: one whose writes or reads fail, on
    /// any filesystem.
    #[cfg(test)]
    pub(crate) fn spilling_into(
        file: std::fs::File,
        dir: &std::path::Path,
        doing: &'static Spilling,
    ) -> PassWindows {
        let windows = Self::fresh(&WindowStore::nameless_in(dir), doing);
        windows.placed.write().unwrap().own = Some(WindowFile::nameless(file, dir, doing));
        windows
    }
}

impl WindowProvider for PassWindows {
    fn stored_window(&self, checkpoint: usize) -> std::io::Result<Vec<u8>> {
        if checkpoint < self.base {
            let earlier = self
                .earlier
                .as_ref()
                .ok_or_else(|| std::io::Error::other("a resumed index's window has no provider"))?;
            return earlier.stored_window(checkpoint);
        }
        let placed = self
            .at(checkpoint)
            .ok_or_else(|| std::io::Error::other("a checkpoint the pass has not placed"))?;
        placed.map_or(Ok(Vec::new()), |kept| kept.file.read(kept.place))
    }

    fn kept_window(&self, checkpoint: usize) -> Option<KeptWindow> {
        match checkpoint < self.base {
            true => self.earlier.as_ref()?.kept_window(checkpoint),
            false => self.at(checkpoint)?,
        }
    }
}
