//! A `--format=custom` archive opened: recognised by its first bytes
//! ([`opens`]), its header and its table of contents read ([`contents`]) and
//! **its whole map built from them** ([`mapped`]), no entry's data read
//! (`docs/design/decisions.md`, "D303") — or why it is not read where it is
//! ([`elsewhere`]) — and that map told the places a pass finds where the
//! archive states none ([`frontier`]).

mod contents;
mod frontier;
mod mapped;

pub use self::frontier::{Frontier, mark_cut};

use pgdt_core::{ArchiveRefusal, Error, Result};
use pgdt_io::ByteRangeSource;
use pgdt_model::DumpIndex;

use self::contents::{Contents, MAGIC, Stop};

/// The bytes of the file the table of contents is first looked for in; one
/// longer is read again from the start, in a read several times as long. A
/// schema of some hundreds of tables fits.
const FIRST_READ: usize = 256 * 1024;

/// Whether `leading`, a file's first bytes, are an archive's: its magic and a
/// control byte for a major version, which no dump's text holds there.
// deficiency: KD241 — a tar of a directory archive's own directory is none of
// these: each member is named under the directory and lies where the filesystem
// listed it, so a table of contents may follow the data it places, which
// `docs/design/decisions.md`, "D307" takes in that table's order, and under a
// compression of the whole file finding it may decode all of it. `pg_restore`
// wants `toc.dat` first and refuses one too. **(c) unowned**; promoted by a user
// who has one and cannot extract it.
pub(crate) fn opens(leading: &[u8]) -> bool {
    leading.strip_prefix(MAGIC).is_some_and(|rest| rest.first().is_some_and(|major| *major < 32))
}

/// **The map of the archive `source` holds**, whole, or `None` where it holds
/// none: a file on this machine under no compression, the one place an
/// archive is read. A source of either other kind answers `None` unread, a
/// read of it costing a request or a decode, and a scan from its start
/// refuses it ([`elsewhere`]).
pub(crate) async fn open(source: &dyn ByteRangeSource) -> Result<Option<DumpIndex>> {
    if source.remote_identity().is_some() || source.compression_index().is_some() {
        return Ok(None);
    }
    let Some(size) = source.extent().await?.exact() else { return Ok(None) };
    if !opens(&source.read_at_most(0, MAGIC.len() + 1).await?) {
        return Ok(None);
    }
    let mut want = FIRST_READ;
    loop {
        let head = source.read_at_most(0, want).await?;
        match Contents::read(&head) {
            Ok(contents) => return mapped::map(&contents, size).map(Some),
            Err(Stop::Refused(refusal)) => return Err(Error::ArchiveRefused(refusal)),
            // What is being read ends past the file's end.
            Err(Stop::Short { offset, through }) if through > size => {
                let found = format!("a value runs to byte {through} of a file of {size}");
                return Err(Error::ArchiveRefused(ArchiveRefusal::Damaged { offset, found }));
            }
            Err(Stop::Short { through, .. }) => {
                want = want.saturating_mul(4).max(usize::try_from(through).unwrap_or(usize::MAX));
            }
        }
    }
}

/// **Why the archive `source` was found to hold, scanned from its start as
/// text, is not read**: only one [`open`] answers nothing for is scanned.
pub(crate) fn elsewhere(source: &dyn ByteRangeSource) -> Error {
    Error::ArchiveRefused(match source.remote_identity() {
        Some(_) => ArchiveRefusal::Remote,
        None => ArchiveRefusal::Compressed,
    })
}

#[cfg(test)]
mod tests;
