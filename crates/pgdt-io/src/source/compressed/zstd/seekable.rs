//! A local seekable-format zstd file's index, read at open off its seek table
//! and each frame's header with nothing decoded (`pgdt_zstd_seek::SeekTable`)
//! — the place the BGZF walk has, and announced as it is, being the same wait
//! before any scan (`docs/design/decisions.md`, "D64", "D290", "D291").
//!
//! **The table is how a seekable file's index is found, nothing else**: a
//! pallet of whole frames ending at the first frame end at or past a multiple
//! of the spacing, its window the entries it spans, each frame held to its entry by the decode. A file whose table does
//! not hold — a footer stating a layout the format has not, frames ending
//! elsewhere than it begins, an entry a frame's header contradicts — is left
//! to a first pass, which reads its frames and skips the table as any
//! skippable frame, the table set aside and its checksums with it. A frame
//! header the pass would refuse — a reserved bit, a window past the largest,
//! a dictionary named — is refused here, its header being read at open.
//!
//! **A fetched file is read by its first pass, held to its table** (D292):
//! [`fetch_table`] reads its footer and, where the table lists checksums,
//! the table, two ranged reads before the pass, so the pass checks each
//! frame as it ends rather than after the last.

use std::num::NonZeroU64;
use std::sync::Arc;

use pgdt_core::{Error, Result};

use super::super::window::{WindowProvider, stored};
use super::super::{CHECKPOINT_SPACING, INPUT_CHUNK};
use super::{ZSTD, ZstdIndex, zstd_error};
use crate::source::local::DumpFile;
use crate::source::positioned::Positioned;

/// How far one read of the frames' heads reaches: every head ending within
/// an input chunk of the first's start is read with it, so a file of small
/// frames takes one read a chunk and one of large frames one read a frame.
const HEAD_SPAN: u64 = INPUT_CHUNK;

/// What reading a local zstd file's seek table found.
pub(crate) enum Table {
    /// The file ends in a seek table, read as its index, the table riding
    /// beside it as the provider its pallets' windows are read through.
    Read(ZstdIndex),
    /// The file does not end in the seekable format's footer.
    Absent,
    /// It does, and the table does not hold, said where it was found.
    Broken,
}

/// Read the seek table of the local zstd `file`, `stored_size` bytes, saying
/// so before and after as `named`.
///
/// # Errors
///
/// A read of the file failing or ending short of its stated length, and a
/// frame header a first pass would refuse ([`broken`]).
pub(crate) fn read_table(named: &str, file: &DumpFile, stored_size: u64) -> Result<Table> {
    read_table_spaced(named, file, stored_size, CHECKPOINT_SPACING)
}

/// [`read_table`] coalescing frames into pallets at the multiples of `base`.
pub(super) fn read_table_spaced(
    named: &str,
    file: &DumpFile,
    stored_size: u64,
    base: NonZeroU64,
) -> Result<Table> {
    let Some(at) = stored_size.checked_sub(pgdt_zstd_seek::FOOTER_LEN as u64) else {
        return Ok(Table::Absent);
    };
    let mut footer = [0u8; pgdt_zstd_seek::FOOTER_LEN];
    read_exact(file, at, &mut footer)?;
    let footer = match pgdt_zstd_seek::Footer::read(footer, stored_size) {
        Ok(None) => return Ok(Table::Absent),
        Ok(Some(footer)) => footer,
        Err(cause) => return broken(named, cause),
    };
    tracing::info!(
        source = %named,
        codec = %ZSTD,
        frames = footer.entries(),
        "zstd seek table read started",
    );
    let range = footer.table_range();
    let mut bytes = vec![0u8; usize::try_from(range.end - range.start).map_err(|_| too_long())?];
    read_exact(file, range.start, &mut bytes)?;
    let table = match pgdt_zstd_seek::SeekTable::read(footer, &bytes) {
        Ok(table) => table,
        Err(cause) => return broken(named, cause),
    };
    drop(bytes);
    let heads = heads(file, &table)?;
    let mut at = 0;
    let each = (0..table.entry_count()).map(|entry| {
        let range = table.head(entry).expect("an entry the table holds");
        let from = at;
        at += (range.end - range.start) as usize;
        &heads[from..at]
    });
    let index = match table.index(base, each) {
        Ok(index) => index,
        Err(cause) => return broken(named, cause),
    };
    let windows = Arc::new(TableWindows { table, index: index.clone() });
    let index = ZstdIndex { index, windows: Some(windows), spend: None };
    tracing::info!(
        source = %named,
        codec = %ZSTD,
        pallets = index.pallet_count(),
        frames = index.frame_count(),
        "zstd seek table read complete",
    );
    Ok(Table::Read(index))
}

/// The table does not hold, `cause` saying why, so a first pass reads the
/// file; but a frame header the pass would refuse at the same bytes —
/// [`pgdt_zstd_seek::Error::Header`], or a dictionary named, whatever length
/// its entry lists — is refused here, before any row
/// (`docs/design/decisions.md`, "D291").
///
/// Deficiency register: `deficiency: KD234` — seekable files `cat` together
/// end in the last one's table, whose frames end elsewhere than it begins
/// (`Error::SeekTable`), so the whole file comes here and is read by a serial
/// pass; the bytes before those frames end in the previous file's footer, and
/// a walk back table by table would index it at open, as D216 walks a
/// multistream `.xz`'s footers. **(c) unowned**; promoted by a producer
/// concatenating seekable files.
fn broken(named: &str, cause: pgdt_zstd_seek::Error) -> Result<Table> {
    use pgdt_zstd_seek::Error::{Dictionary, Header};
    if matches!(cause, Header { .. } | Dictionary { .. }) {
        return Err(zstd_error(cause));
    }
    warn_set_aside(named, &cause);
    Ok(Table::Broken)
}

/// The seek table of the fetched zstd `source`, `stored_size` bytes, that
/// its first pass is held to (`pgdt_zstd_seek::Forward::check_against`):
/// `None` where it ends in no footer, where its table lists no checksum, so
/// that holding the pass to it would check nothing, and where the table does
/// not hold, warned as `named` and set aside — the pass reading the file as
/// any zstd file, its checksums not applied (`docs/design/decisions.md`,
/// "D292").
///
/// Read with no frame's head: a pass reads every frame's header itself,
/// and a head a read would cost a round trip apiece. The table is held
/// beside the pass, unbilled as its index is (`KD26`).
///
/// # Errors
///
/// A read of the source failing.
#[cfg(any(feature = "http", test))]
pub(crate) async fn fetch_table(
    named: &str,
    source: &dyn crate::ByteRangeSource,
    stored_size: u64,
) -> Result<Option<pgdt_zstd_seek::SeekTable>> {
    let Some(at) = stored_size.checked_sub(pgdt_zstd_seek::FOOTER_LEN as u64) else {
        return Ok(None);
    };
    let footer = source.read_range(at, pgdt_zstd_seek::FOOTER_LEN).await?;
    let footer = footer[..].try_into().expect("a ranged read is never short");
    let footer = match pgdt_zstd_seek::Footer::read(footer, stored_size) {
        Ok(Some(footer)) if footer.checksums() => footer,
        Ok(_) => return Ok(None),
        Err(cause) => return Ok(set_aside(named, &cause)),
    };
    let range = footer.table_range();
    let len = usize::try_from(range.end - range.start).map_err(|_| too_long())?;
    let bytes = source.read_range(range.start, len).await?;
    match pgdt_zstd_seek::SeekTable::read(footer, &bytes) {
        Ok(table) => {
            tracing::info!(
                source = %named,
                codec = %ZSTD,
                frames = table.entry_count(),
                "zstd seek table read: its first pass holds each frame to its listed checksum",
            );
            Ok(Some(table))
        }
        Err(cause) => Ok(set_aside(named, &cause)),
    }
}

/// A fetched file's table that does not hold, `cause` saying why: warned of
/// as `named`, and set aside.
#[cfg(any(feature = "http", test))]
fn set_aside(named: &str, cause: &pgdt_zstd_seek::Error) -> Option<pgdt_zstd_seek::SeekTable> {
    warn_set_aside(named, cause);
    None
}

/// Say that `named`'s table does not hold, `cause` saying why, so that a
/// first pass reads the file without it: a local file's and a fetched
/// file's alike.
fn warn_set_aside(named: &str, cause: &pgdt_zstd_seek::Error) {
    tracing::warn!(
        source = %named,
        codec = %ZSTD,
        %cause,
        "zstd seek table set aside: the file ends in the seekable format's footer and its table \
         does not hold, so its checksums are not applied and a first pass reads it as any zstd \
         file",
    );
}

/// Each entry's head, [`pgdt_zstd_seek::SeekTable::head`]'s bytes, one
/// after another in entry order: one read for every head ending within
/// [`HEAD_SPAN`] of the start of the first it covers.
fn heads(file: &DumpFile, table: &pgdt_zstd_seek::SeekTable) -> Result<Vec<u8>> {
    let count = table.entry_count();
    let head = |entry: usize| table.head(entry).expect("an entry the table holds");
    let (mut heads, mut span) = (Vec::new(), Vec::new());
    let mut entry = 0;
    while entry < count {
        let first = head(entry).start;
        let mut last = entry;
        while last + 1 < count && head(last + 1).end - first <= HEAD_SPAN {
            last += 1;
        }
        span.resize(usize::try_from(head(last).end - first).map_err(|_| too_long())?, 0);
        read_exact(file, first, &mut span)?;
        for covered in entry..=last {
            let range = head(covered);
            heads.extend_from_slice(
                &span[(range.start - first) as usize..(range.end - first) as usize],
            );
        }
        entry = last + 1;
    }
    Ok(heads)
}

/// Fill `buf` from `file` at `offset`, or refuse a file ending first.
fn read_exact(file: &DumpFile, offset: u64, buf: &mut [u8]) -> Result<()> {
    if Positioned::read_at(file, offset, buf)? < buf.len() {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "the zstd file ended before the bytes its seek table names",
        )));
    }
    Ok(())
}

fn too_long() -> Error {
    Error::Io(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "a seek table longer than this target addresses",
    ))
}

/// A seekable file's windows, read from its table: each pallet's entries, as
/// the file holds them, compressed as one is asked for, being a few bytes a
/// frame. Held until a save puts them in the cache's file, beside an index nothing bills either (`KD26`).
struct TableWindows {
    table: pgdt_zstd_seek::SeekTable,
    index: pgdt_zstd_seek::Index,
}

impl WindowProvider for TableWindows {
    fn stored_window(&self, checkpoint: usize) -> std::io::Result<Vec<u8>> {
        let window = self
            .index
            .checkpoints()
            .get(checkpoint)
            .and_then(|checkpoint| self.table.window(checkpoint))
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "no window in the seek table for that checkpoint",
                )
            })?;
        stored::held(window)
    }
}

#[cfg(test)]
mod tests;
