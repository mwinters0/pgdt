//! Where gzip's first pass keeps its windows: those it places in the shell's
//! spill file, and those of the index it resumed over through that index's
//! own provider.

use std::path::Path;
use std::sync::Arc;

use pgdt_core::Result;

use super::super::super::first_pass::{Spill, Spilling};
use super::super::WindowProvider;

/// What a failure of a gzip pass's spill file says it was doing.
const SPILLING: Spilling = Spilling {
    make: "make the file a gzip first pass holds its windows in, in",
    write: "write the file a gzip first pass holds its windows in, in",
    read: "read back the file a gzip first pass holds its windows in, in",
};

/// Every window the pass has placed, in the shell's spill file, and before
/// them those of the index it was resumed over, read through that index's own
/// provider: what a saved index's windows are read through.
pub(super) struct PassWindows {
    /// The resumed index's provider, for the checkpoints before the spill's
    /// base.
    earlier: Option<Arc<dyn WindowProvider>>,
    spill: Spill,
}

impl PassWindows {
    /// The windows of a pass from the file's start, spilled into `dir`: none
    /// yet.
    pub(super) fn fresh(dir: &Path) -> PassWindows {
        Self::after(None, 0, dir)
    }

    /// The windows of a pass resumed over an index of `base` checkpoints,
    /// whose own are read through `earlier`, spilled into `dir`.
    pub(super) fn after(
        earlier: Option<Arc<dyn WindowProvider>>,
        base: usize,
        dir: &Path,
    ) -> PassWindows {
        PassWindows { earlier, spill: Spill::after(base, dir, &SPILLING) }
    }

    /// Checkpoint `checkpoint` was placed with `window` ([`Spill::place`]).
    pub(super) fn place(&self, checkpoint: usize, window: &[u8]) -> Result<()> {
        self.spill.place(checkpoint, window)
    }

    /// The windows of a pass from the file's start, spilled into `file` as
    /// though it had been made in `dir`: a spill file whose writes or reads
    /// fail, on any filesystem.
    #[cfg(test)]
    pub(super) fn spilling_into(file: std::fs::File, dir: &Path) -> PassWindows {
        PassWindows { earlier: None, spill: Spill::spilling_into(file, dir, &SPILLING) }
    }
}

impl WindowProvider for PassWindows {
    fn read_window(&self, checkpoint: usize, out: &mut [u8]) -> std::io::Result<()> {
        if checkpoint < self.spill.base() {
            let earlier = self.earlier.as_ref().ok_or_else(|| {
                std::io::Error::other("a resumed gzip index's window has no provider")
            })?;
            return earlier.read_window(checkpoint, out);
        }
        self.spill.read(checkpoint, out)
    }
}
