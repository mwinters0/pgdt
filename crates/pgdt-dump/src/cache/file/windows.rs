//! A gzip, lz4 or zstd cache's window section: every checkpoint's window, after the
//! encoded file, in checkpoint order — written by a save out of the provider
//! the saved index carries, and read back positionally by the provider a
//! load attaches, as each unit's decode begins
//! (`docs/design/decisions.md`, "D114").
//!
//! **The section has no table of its own**: a checkpoint's window lengths are
//! the index's, so where each one sits is their running sum from where the
//! encoded file ends, and the file is whole only where it ends with the last.

use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::sync::Arc;

use pgdt_core::{Error, Result, Unusable};
use pgdt_io::{CompressionIndex, WindowProvider};

/// Write `compression`'s window section — each checkpoint's window, read
/// through the provider its index carries, in checkpoint order — or nothing,
/// for a source whose units need no window (`CompressionIndex::window_count`).
///
/// **A save whose index was loaded from the cache it replaces reads the
/// previous file's windows**, through the handle its provider holds, which a
/// rename over that file's name leaves open on the same bytes.
/// A write failing is named by `failed`, which knows the file written.
pub(super) fn write_section(
    writer: &mut impl Write,
    failed: impl Fn(std::io::Error) -> Error,
    compression: Option<&CompressionIndex>,
) -> Result<()> {
    let Some((index, count)) = compression.and_then(|index| Some((index, index.window_count()?)))
    else {
        return Ok(());
    };
    let mut window = Vec::new();
    for checkpoint in 0..count {
        window.resize(index.window_len(checkpoint).expect("a counted checkpoint"), 0);
        index.read_window(checkpoint, &mut window)?;
        writer.write_all(&window).map_err(&failed)?;
    }
    Ok(())
}

/// `compression` as a load hands it out: a gzip, lz4 or zstd index with the
/// provider reading its windows out of `file`'s section, which begins at
/// `base`, the encoded file's end — or [`Unusable::Unreadable`] where the
/// file does not end with the section's last window, cut short or run on.
/// An index whose units need no window is handed back as it was decoded. A read failing, now or as a decode
/// reads a window, is named by `failed`, which knows the cache's path.
pub(super) fn attach_section(
    compression: Option<CompressionIndex>,
    file: File,
    base: u64,
    failed: impl Fn(std::io::Error) -> Error + Send + Sync + 'static,
) -> Result<std::result::Result<Option<CompressionIndex>, Unusable>> {
    let Some(count) = compression.as_ref().and_then(CompressionIndex::window_count) else {
        return Ok(Ok(compression));
    };
    let index = compression.expect("an index counts its windows");
    let (offsets, end) = offsets(&index, count, base);
    let len = file.metadata().map_err(&failed)?.len();
    if len != end {
        return Ok(Err(Unusable::Unreadable));
    }
    let windows = SectionWindows { file, failed: Box::new(failed), offsets };
    Ok(Ok(Some(index.with_windows(Arc::new(windows)))))
}

/// Where each of `index`'s `count` checkpoints' windows begins in a section
/// beginning at `base`, and where the section ends.
fn offsets(index: &CompressionIndex, count: usize, base: u64) -> (Vec<u64>, u64) {
    let mut at = base;
    let offsets = (0..count)
        .map(|checkpoint| {
            let offset = at;
            at += index.window_len(checkpoint).expect("a counted checkpoint") as u64;
            offset
        })
        .collect();
    (offsets, at)
}

/// The windows of a cache's section, read positionally out of the file a
/// load decoded: a handle of its own, so a later save renaming another file
/// over the cache's name leaves it reading the bytes it was loaded from.
///
/// **A failing read of the file names the cache's path inside its
/// `io::Error`**, the
/// error `failed` makes as the payload ([`Error::into_io`]), so
/// [`WindowProvider`] stays `io::Result` and the decode reading a window
/// changes nothing; its `?` hands the [`Error::File`] back.
///
/// **Its offsets are resident beside the checkpoints**, one per checkpoint,
/// the index's own term, which no charge bills (`KD26`).
struct SectionWindows {
    file: File,
    failed: Box<dyn Fn(std::io::Error) -> Error + Send + Sync>,
    offsets: Vec<u64>,
}

impl WindowProvider for SectionWindows {
    fn read_window(&self, checkpoint: usize, out: &mut [u8]) -> std::io::Result<()> {
        let offset = self.offsets.get(checkpoint).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "no such checkpoint")
        })?;
        self.file.read_exact_at(out, *offset).map_err(|e| (self.failed)(e).into_io())
    }
}

#[cfg(test)]
mod tests;
