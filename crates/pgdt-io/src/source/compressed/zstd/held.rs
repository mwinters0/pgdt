//! A zstd file's index built by `pgdt_zstd_seek`'s forward pass over the file
//! held in memory, its windows held beside it: what a test reads a zstd file
//! through, in this crate and above it under `test-support`, at spacings it
//! states where a first pass opened above this crate places parcel starts at
//! the shipped one and checkpoints there or at twelve of its first frame's
//! windows, the larger (`docs/design/decisions.md`, "D286"). And such a pass
//! begun at a spacing a test above this crate states.

use std::num::NonZeroU64;
use std::sync::Arc;

use super::super::window::HeldWindows;
#[cfg(feature = "test-support")]
use super::super::{Feed, WindowStore};
use super::checkpoints::ZstdIndex;

/// The complete index of the zstd file `file` holds, its parcels ending
/// `parcel` plaintext bytes apart and its checkpoints `checkpoint`, its windows
/// read through a provider holding each as the forward pass handed it out —
/// built by `pgdt_zstd_seek` directly.
///
/// # Panics
///
/// Where `file` is not a whole zstd file, or a spacing is zero: a test's
/// fixture, not a reader's input.
pub fn indexed_in_memory(file: &[u8], parcel: u64, checkpoint: u64) -> ZstdIndex {
    let [parcel, checkpoint] =
        [parcel, checkpoint].map(|spacing| NonZeroU64::new(spacing).expect("a nonzero spacing"));
    indexed_spaced(file, pgdt_zstd_seek::Spacing { parcel, checkpoint })
}

/// [`indexed_in_memory`] at `spacing`'s two lengths.
pub(crate) fn indexed_spaced(file: &[u8], spacing: pgdt_zstd_seek::Spacing) -> ZstdIndex {
    let mut pass = pgdt_zstd_seek::Forward::new(spacing);
    let (mut out, mut windows) = (vec![0u8; 16 * 1024], vec![Vec::new()]);
    loop {
        let at = pass.compressed_position() as usize;
        let step = pass.read(&file[at.min(file.len())..], &mut out).expect("a whole zstd file");
        if step.checkpoint.is_some() {
            windows.push(pass.window().to_vec());
        }
        if step.progress == Default::default() && step.parcel_start.is_none() {
            break;
        }
    }
    let index = pass.finish().expect("a whole zstd file");
    ZstdIndex { index, windows: Some(Arc::new(HeldWindows(windows))), spend: None }
}

/// **A first pass over the zstd file at `path` from its first byte**, its parcel
/// starts and checkpoints `spacing` plaintext bytes apart: what a test reads a small file in many parcels through, one longer
/// than its slot being filed in pieces.
///
/// # Panics
///
/// Where `path` does not open: a test's fixture, not a reader's input.
#[cfg(feature = "test-support")]
pub fn first_pass_spaced(path: &std::path::Path, spacing: NonZeroU64) -> crate::OwnedSource {
    let (feed, end) = (Feed::file(path).unwrap(), std::fs::metadata(path).unwrap().len());
    let spacing = pgdt_zstd_seek::Spacing::uniform(spacing);
    let store = WindowStore::default();
    let named = "zstd".into();
    super::ZstdFirstPass::spaced(named, feed, Some(end), spacing, 2 << 20, None, &store).into()
}
