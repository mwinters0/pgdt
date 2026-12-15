//! A `--format=tar` archive recognised by its first member ([`first_member`]),
//! and where its data is ([`place`]): in members after `toc.dat`, whose places
//! it never states, so each is found as a read needs it
//! (`docs/design/postgres-invariants.md`, I119, I120;
//! `docs/design/decisions.md`, "D307", "D314").

use pgdt_core::{ArchiveRefusal, Error, Result};
use pgdt_io::{TAR_BLOCK, TarBlock};
use pgdt_model::{ArchiveFormat, ArchiveMethod, EntryData};

use super::contents::{Contents, DataPlace, MAGIC};
use super::mapped::{Placed, Placing, damaged};

/// The member a tar `pg_restore` reads opens with (I120).
const CONTENTS: &str = "toc.dat";

/// **Where `leading`, a file's first bytes, holds a tar's table of contents**:
/// the bytes it ends at, its first member `toc.dat` and opening with an
/// archive's magic; `None` where they are no tar.
// deficiency: KD241 — a tar of a directory archive's own directory opens with
// `mydb.dir/` or `./`, its members lying where the filesystem listed them, so
// `toc.dat` may follow the data it places, which `docs/design/decisions.md`,
// "D307" takes in that table's order, and under a compression of the whole file
// finding it may decode all of it. `pg_restore` refuses it too, and so is it
// here, saying to extract it. **(c) unowned**; promoted by a user who wants one
// read.
pub(super) fn first_member(leading: &[u8]) -> Result<Option<u64>> {
    let Some(TarBlock::Member { name, size, ustar: true }) = TarBlock::leading(leading) else {
        return Ok(None);
    };
    let contents = leading.get(TAR_BLOCK..).is_some_and(|data| data.starts_with(MAGIC));
    match name == CONTENTS && contents {
        true => Ok(Some(TAR_BLOCK as u64 + size)),
        false => Err(Error::ArchiveRefused(ArchiveRefusal::ForeignTar { first: name })),
    }
}

/// **Each entry's data in the tar of `size` bytes**, whose table of contents
/// ends at `contents_end`, where its member does: none placed, all lying in
/// the stretch past it, or cut where the file ends there. None is compressed
/// (I119). Where its length is not known, none is cut, and the map ends with
/// its table of contents (`docs/design/decisions.md`, "D315").
pub(super) fn place(
    contents: &Contents<'_>,
    contents_end: u64,
    size: Option<u64>,
) -> Result<Placing> {
    if contents.end != contents_end {
        let found = format!(
            "a table of contents ending at byte {}, in a `{CONTENTS}` ending at {contents_end}",
            contents.end
        );
        return Err(damaged(contents.end, found));
    }
    let past = size.is_none_or(|size| contents_end < size);
    let end = size.unwrap_or(contents_end);
    let entries = contents.entries.iter().map(|entry| {
        let data = match entry.data {
            DataPlace::None => EntryData::None,
            _ if past => EntryData::Unplaced,
            _ => EntryData::Cut,
        };
        let method = (data != EntryData::None).then_some(ArchiveMethod::None);
        Placed { data, start: end, method, file: None }
    });
    let entries: Vec<Placed> = entries.collect();
    let unscanned = past && entries.iter().any(|e| e.data != EntryData::None);
    Ok(Placing { format: ArchiveFormat::Tar, size: end, unscanned, entries })
}
