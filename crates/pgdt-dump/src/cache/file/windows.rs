//! A gzip, lz4 or zstd cache's window section: every checkpoint's window, after the
//! encoded file, in checkpoint order, each followed by its CRC-32 — written by
//! a save out of the provider the saved index carries, and read back
//! positionally by the provider a load attaches, as each unit's decode begins,
//! its CRC-32 checked as it is read (`docs/design/decisions.md`, "D114").
//!
//! **The section has no table of its own**: a checkpoint's window lengths are
//! the index's, so where each one sits is their running sum, each with its
//! CRC-32's [`CRC_LEN`], from where the encoded file's CRC-32 ends, and the
//! file is whole only where it ends with the last.

use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pgdt_core::{Error, Result, Unusable};
use pgdt_io::{CompressionIndex, WindowProvider};

/// The bytes after each window holding its CRC-32, little-endian.
const CRC_LEN: u64 = 4;

/// Write `compression`'s window section — each checkpoint's window, read
/// through the provider its index carries, in checkpoint order, and its CRC-32
/// after it — or nothing,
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
        writer.write_all(&crc32fast::hash(&window).to_le_bytes()).map_err(&failed)?;
    }
    Ok(())
}

/// `compression` as a load hands it out: a gzip, lz4 or zstd index with the
/// provider reading its windows out of `file`'s section, which begins at
/// `base`, the encoded file's CRC-32's end — or [`Unusable::Unreadable`] where
/// the file does not end with the section's last CRC-32, cut short or run on.
/// An index whose units need no window is handed back as it was decoded. A
/// read failing, now or as a decode reads a window, names the cache at `path`
/// and says it was `reading` it.
pub(super) fn attach_section(
    compression: Option<CompressionIndex>,
    file: File,
    base: u64,
    path: &Path,
    reading: &'static str,
) -> Result<std::result::Result<Option<CompressionIndex>, Unusable>> {
    let Some(count) = compression.as_ref().and_then(CompressionIndex::window_count) else {
        return Ok(Ok(compression));
    };
    let index = compression.expect("an index counts its windows");
    let offsets = offsets(&index, count, base);
    let len = file.metadata().map_err(|e| Error::file(reading, path, e))?.len();
    if Some(&len) != offsets.last() {
        return Ok(Err(Unusable::Unreadable));
    }
    let windows = SectionWindows { file, path: path.to_path_buf(), reading, offsets };
    Ok(Ok(Some(index.with_windows(Arc::new(windows)))))
}

/// Where each of `index`'s `count` checkpoints' windows begins in a section
/// beginning at `base`, then where the section ends: `count + 1` offsets, a
/// window's CRC-32 the [`CRC_LEN`] bytes before the next.
fn offsets(index: &CompressionIndex, count: usize, base: u64) -> Vec<u64> {
    let lens = (0..count).map(|c| index.window_len(c).expect("a counted checkpoint") as u64);
    std::iter::once(base)
        .chain(lens.scan(base, |at, len| {
            *at += len + CRC_LEN;
            Some(*at)
        }))
        .collect()
}

/// The windows of a cache's section, read positionally out of the file a
/// load decoded: a handle of its own, so a later save renaming another file
/// over the cache's name leaves it reading the bytes it was loaded from.
///
/// **A failing read of the file names the cache's path inside its
/// `io::Error`**, an [`Error::File`] as the payload ([`Error::into_io`]), so
/// [`WindowProvider`] stays `io::Result` and the decode reading a window
/// changes nothing; its `?` hands the [`Error::File`] back. **A window whose
/// CRC-32 disagrees is the cache's damage**, handed back the same way as
/// [`Error::CacheUnusable`] naming it [`Unusable::Unreadable`], never decoded
/// from (`docs/design/decisions.md`, "D20").
///
/// **Its offsets are resident beside the checkpoints**, one per checkpoint,
/// the index's own term, which no charge bills (`KD26`).
struct SectionWindows {
    file: File,
    path: PathBuf,
    /// What a failing read says was being done to the cache.
    reading: &'static str,
    offsets: Vec<u64>,
}

impl WindowProvider for SectionWindows {
    fn read_window(&self, checkpoint: usize, out: &mut [u8]) -> std::io::Result<()> {
        let invalid = |why| std::io::Error::new(std::io::ErrorKind::InvalidInput, why);
        let (Some(&offset), Some(&next)) =
            (self.offsets.get(checkpoint), self.offsets.get(checkpoint + 1))
        else {
            return Err(invalid("no such checkpoint"));
        };
        let crc_at = next - CRC_LEN;
        if offset + out.len() as u64 != crc_at {
            return Err(invalid("a window of another length"));
        }
        let failed = |e| Error::file(self.reading, &self.path, e).into_io();
        let mut stated = [0u8; CRC_LEN as usize];
        self.file.read_exact_at(out, offset).map_err(failed)?;
        self.file.read_exact_at(&mut stated, crc_at).map_err(failed)?;
        if u32::from_le_bytes(stated) != crc32fast::hash(out) {
            let damaged =
                Error::CacheUnusable { path: self.path.clone(), unusable: Unusable::Unreadable };
            return Err(damaged.into_io());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
