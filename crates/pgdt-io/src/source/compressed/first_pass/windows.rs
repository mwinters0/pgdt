//! Where a first pass keeps its windows, whatever its codec: those it places
//! in its window store, and those of the index it resumed over through that
//! index's own provider.

use std::path::Path;
use std::sync::Arc;

use pgdt_core::Result;

use super::super::WindowProvider;
use super::super::window::{Spilling, WindowStore};

/// Every window the pass has placed, in its store, and before them
/// those of the index it was resumed over, read through that index's own
/// provider: what a saved index's windows are read through.
pub(crate) struct PassWindows {
    /// The resumed index's provider, for the checkpoints before the store's
    /// base.
    earlier: Option<Arc<dyn WindowProvider>>,
    store: WindowStore,
}

impl PassWindows {
    /// The windows of a pass from the file's start, spilled into `dir`, a
    /// failure saying it was `doing`: none yet.
    pub(crate) fn fresh(dir: &Path, doing: &'static Spilling) -> PassWindows {
        Self::after(None, 0, dir, doing)
    }

    /// The windows of a pass resumed over an index of `base` checkpoints,
    /// whose own are read through `earlier`, spilled into `dir`.
    pub(crate) fn after(
        earlier: Option<Arc<dyn WindowProvider>>,
        base: usize,
        dir: &Path,
        doing: &'static Spilling,
    ) -> PassWindows {
        PassWindows { earlier, store: WindowStore::after(base, dir, doing) }
    }

    /// Checkpoint `checkpoint` was placed with `window` ([`WindowStore::place`]).
    pub(crate) fn place(&self, checkpoint: usize, window: &[u8]) -> Result<()> {
        self.store.place(checkpoint, window)
    }

    /// The windows of a pass from the file's start, spilled into `file` as
    /// though it had been made in `dir`: a spill file whose writes or reads
    /// fail, on any filesystem.
    #[cfg(test)]
    pub(crate) fn spilling_into(
        file: std::fs::File,
        dir: &Path,
        doing: &'static Spilling,
    ) -> PassWindows {
        PassWindows { earlier: None, store: WindowStore::spilling_into(file, dir, doing) }
    }
}

impl WindowProvider for PassWindows {
    fn stored_window(&self, checkpoint: usize) -> std::io::Result<Vec<u8>> {
        if checkpoint < self.store.base() {
            let earlier = self
                .earlier
                .as_ref()
                .ok_or_else(|| std::io::Error::other("a resumed index's window has no provider"))?;
            return earlier.stored_window(checkpoint);
        }
        self.store.stored(checkpoint)
    }
}
