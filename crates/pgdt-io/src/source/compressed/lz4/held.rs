//! An lz4 file's index built by `pgdt_lz4_seek`'s forward pass over the file
//! held in memory, its windows held beside it: what a test reads an lz4 file
//! through, in this crate and above it under `test-support`, at a spacing it
//! states where a first pass opened above this crate places checkpoints at
//! the shipped one alone.

use std::num::NonZeroU64;
use std::sync::Arc;

use super::super::window::HeldWindows;
use super::checkpoints::Lz4Index;

/// The complete index of the lz4 file `file` holds, checkpoints `spacing`
/// plaintext bytes apart, its windows read through a provider holding each
/// as the forward pass handed it out — built by `pgdt_lz4_seek` directly.
///
/// # Panics
///
/// Where `file` is not a whole lz4 file, or `spacing` is zero: a test's
/// fixture, not a reader's input.
pub fn indexed_in_memory(file: &[u8], spacing: u64) -> Lz4Index {
    let spacing = NonZeroU64::new(spacing).expect("a nonzero spacing");
    let mut pass = pgdt_lz4_seek::Forward::new(spacing);
    let (mut out, mut windows) = (vec![0u8; 16 * 1024], vec![Vec::new()]);
    loop {
        let at = pass.compressed_position() as usize;
        let step = pass.read(&file[at.min(file.len())..], &mut out).expect("a whole lz4 file");
        if step.checkpoint.is_some() {
            windows.push(pass.window().to_vec());
        }
        if step.progress == Default::default() && step.checkpoint.is_none() {
            break;
        }
    }
    let index = pass.finish().expect("a whole lz4 file");
    Lz4Index { index, windows: Some(Arc::new(HeldWindows(windows))), spend: None }
}
