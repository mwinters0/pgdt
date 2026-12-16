//! A gzip, lz4 or zstd cache's window section: every checkpoint's window in
//! its stored form, after the encoded file, in checkpoint order, then the table
//! they are found through — written by a save out of the provider the saved
//! index carries, and read back positionally by the provider a load attaches,
//! as a unit's decode begins, an open resumes a first pass or a save copies it,
//! its CRC-32 checked as it is read (`docs/design/decisions.md`, "D114").
//!
//! **The table ends the file**: an entry a checkpoint, [`ENTRY_LEN`] bytes —
//! its window's stored length and the CRC-32 of those bytes, each a
//! little-endian `u32` — then the CRC-32 of the entries. A stored window's
//! length is nowhere else, the index stating only what it holds, so the table
//! follows the windows it is written from, a save copying each once; its own
//! length is the index's checkpoint count. The file is whole only where the
//! encoded file's end, the stored lengths and the table come to its own.

use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pgdt_core::{Error, Result, Unusable};
use pgdt_io::{CompressionIndex, WindowProvider};

/// The bytes of a table entry: a stored length and a CRC-32.
const ENTRY_LEN: usize = 8;
/// The bytes of the CRC-32 after the entries.
const CRC_LEN: usize = 4;

/// Write `compression`'s window section — each checkpoint's window as the
/// provider its index carries stores it, in checkpoint order, nothing for an
/// empty one, and the table after them — or nothing, for a source whose units
/// need no window (`CompressionIndex::window_count`).
///
/// **A window is copied, never compressed again**, a seek table's alone
/// excepted, which no pass placed.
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
    let mut table = Vec::with_capacity(count * ENTRY_LEN + CRC_LEN);
    for checkpoint in 0..count {
        let stored = index.stored_window(checkpoint)?;
        writer.write_all(&stored).map_err(&failed)?;
        let len = u32::try_from(stored.len()).expect("a stored window is under 4 GiB");
        table.extend(len.to_le_bytes());
        table.extend(crc32fast::hash(&stored).to_le_bytes());
    }
    table.extend(crc32fast::hash(&table).to_le_bytes());
    writer.write_all(&table).map_err(&failed)
}

/// `compression` as a load hands it out: a gzip, lz4 or zstd index with the
/// provider reading its windows out of `file`'s section, which begins at
/// `base`, the encoded file's CRC-32's end — or [`Unusable::Unreadable`] where
/// the file does not end with the section's table, cut short, run on or
/// damaged there.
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
    let failed = |e| Error::file(reading, path, e);
    let len = file.metadata().map_err(failed)?.len();
    let mut table = vec![0u8; count * ENTRY_LEN + CRC_LEN];
    let Some(at) = len.checked_sub(table.len() as u64).filter(|&at| at >= base) else {
        return Ok(Err(Unusable::Unreadable));
    };
    file.read_exact_at(&mut table, at).map_err(failed)?;
    let Some(places) = places(&table, base, at) else {
        return Ok(Err(Unusable::Unreadable));
    };
    let windows = SectionWindows { file, path: path.to_path_buf(), reading, places };
    Ok(Ok(Some(index.with_windows(Arc::new(windows)))))
}

/// Where a checkpoint's window is stored in the cache's file, and the CRC-32
/// of its stored form.
struct Place {
    offset: u64,
    len: u32,
    crc: u32,
}

/// Each checkpoint's window's place, as `table` states them of a section
/// beginning at `base`, or `None` where its CRC-32 disagrees or the windows do
/// not end at `end`, where it begins.
fn places(table: &[u8], base: u64, end: u64) -> Option<Vec<Place>> {
    let word = |bytes: &[u8]| u32::from_le_bytes(bytes.try_into().expect("four bytes"));
    let (entries, stated) = table.split_at(table.len() - CRC_LEN);
    if word(stated) != crc32fast::hash(entries) {
        return None;
    }
    let mut offset = base;
    let places = entries
        .as_chunks::<ENTRY_LEN>()
        .0
        .iter()
        .map(|entry| {
            let place = Place { offset, len: word(&entry[..4]), crc: word(&entry[4..]) };
            offset += u64::from(place.len);
            place
        })
        .collect();
    (offset == end).then_some(places)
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
/// [`Error::CacheWindowDamaged`], never decompressed
/// (`docs/design/decisions.md`, "D20").
///
/// **Its places are resident beside the checkpoints**, one per checkpoint,
/// the index's own term, which no charge bills (`KD26`).
struct SectionWindows {
    file: File,
    path: PathBuf,
    /// What a failing read says was being done to the cache.
    reading: &'static str,
    places: Vec<Place>,
}

impl WindowProvider for SectionWindows {
    fn stored_window(&self, checkpoint: usize) -> std::io::Result<Vec<u8>> {
        let place = self.places.get(checkpoint).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "no such checkpoint")
        })?;
        let mut stored = vec![0u8; place.len as usize];
        self.file
            .read_exact_at(&mut stored, place.offset)
            .map_err(|e| Error::file(self.reading, &self.path, e).into_io())?;
        if place.crc != crc32fast::hash(&stored) {
            return Err(Error::CacheWindowDamaged { path: self.path.clone() }.into_io());
        }
        Ok(stored)
    }
}

#[cfg(test)]
mod tests;
