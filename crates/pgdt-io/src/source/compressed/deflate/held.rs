//! A gzip file's or a zlib stream's index built by `pgdt_gzip_seek`'s forward
//! pass over it held in memory, its windows held beside it: what a test reads
//! one through, in this crate and, a gzip file, above it under `test-support`,
//! at a spacing it states where a first pass opened above this crate places
//! checkpoints at the shipped one alone.

use std::num::NonZeroU64;
use std::sync::Arc;

use pgdt_gzip_seek::Framing;

use super::super::window::HeldWindows;
use super::checkpoints::GzipIndex;

/// The complete index of the gzip file `file` holds, checkpoints `spacing`
/// plaintext bytes apart, every checkpoint's window as a forward pass over it
/// hands them out read through a provider holding them — built by
/// `pgdt_gzip_seek` directly.
///
/// # Panics
///
/// Where `file` is not a whole gzip file, or `spacing` is zero: a test's
/// fixture, not a reader's input.
pub fn indexed_in_memory(file: &[u8], spacing: u64) -> GzipIndex {
    index_of(Framing::Gzip, file, spacing)
}

/// [`indexed_in_memory`] of a zlib stream.
#[cfg(test)]
pub(crate) fn zlib_indexed_in_memory(stream: &[u8], spacing: u64) -> GzipIndex {
    index_of(Framing::Zlib, stream, spacing)
}

fn index_of(framing: Framing, file: &[u8], spacing: u64) -> GzipIndex {
    let spacing = NonZeroU64::new(spacing).expect("a nonzero spacing");
    let mut pass = pgdt_gzip_seek::Forward::new(framing, spacing).expect("a forward pass begins");
    let (mut out, mut windows) = (vec![0u8; 16 * 1024], Vec::new());
    loop {
        let at = pass.compressed_position() as usize;
        let step = pass.read(&file[at.min(file.len())..], &mut out).expect("whole");
        if step.checkpoint.is_some() {
            windows.push(pass.window().to_vec());
        }
        if step.progress == Default::default() && step.checkpoint.is_none() {
            break;
        }
    }
    let index = pass.finish().expect("whole");
    GzipIndex { index, windows: Some(Arc::new(HeldWindows(windows))), spend: None }
}
