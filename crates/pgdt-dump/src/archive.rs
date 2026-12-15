//! A `pg_dump` archive opened, a `--format=custom` or `--format=tar` file
//! recognised by its first bytes ([`opens`], [`tar`]) or a
//! `--format=directory` one's directory: its header and its table of contents
//! read ([`contents`]), where each entry's data is found as its format says
//! ([`custom`], [`directory`], [`tar`]), and
//! **its whole map built from them** ([`mapped`]), no entry's data read
//! (`docs/design/decisions.md`, "D303") — or why it is not read where it is
//! ([`elsewhere`]) — and that map told the places a pass finds where the
//! archive states none ([`frontier`]).

mod contents;
mod custom;
mod directory;
mod frontier;
mod mapped;
mod tar;

pub(crate) use self::directory::lay;
pub use self::frontier::{Frontier, mark_cut, reach};

use pgdt_core::{ArchiveRefusal, Error, Result};
use pgdt_io::{ByteRangeSource, TAR_BLOCK, TarBlock};
use pgdt_model::{ArchiveFormat, DumpIndex};

use self::contents::{Contents, MAGIC, Stop};
use self::mapped::damaged;

/// The bytes of the file the table of contents is first looked for in; one
/// longer is read again from the start, in a read several times as long. A
/// schema of some hundreds of tables fits.
const FIRST_READ: usize = 256 * 1024;

/// Whether `leading`, a file's first bytes, are an archive's: its magic and a
/// control byte for a major version, which no dump's text holds there; or a
/// tar's header, whichever tar it is.
pub(crate) fn opens(leading: &[u8]) -> bool {
    let custom =
        leading.strip_prefix(MAGIC).and_then(<[u8]>::first).is_some_and(|major| *major < 32);
    custom || matches!(TarBlock::leading(leading), Some(TarBlock::Member { ustar: true, .. }))
}

/// **The map of the archive `source` holds**, whole, or `None` where it holds
/// none: a directory, or a file on this machine under no compression, the one
/// place an archive is read. A source of either other kind answers `None`
/// unread, a read of it costing a request or a decode, and a scan from its
/// start refuses it ([`elsewhere`]). A directory is an archive or refused, and
/// is told the files its map lays out ([`lay`]); a tar `pg_restore` would not
/// read is refused ([`tar::first_member`]). **A file whose length is not
/// known yet is mapped as far as it is shown to run**, the rest of it placed
/// as a pass finds it (`docs/design/decisions.md`, "D315").
pub(crate) async fn open(source: &dyn ByteRangeSource) -> Result<Option<DumpIndex>> {
    if source.remote_identity().is_some() || source.compression_index().is_some() {
        return Ok(None);
    }
    let directory = source.directory();
    let leading = source.read_at_most(0, TAR_BLOCK + MAGIC.len() + 1).await?;
    // The format, where its table of contents opens, and where it ends where
    // the format says.
    let (format, base, contents_end) = match directory {
        Some(directory) => (ArchiveFormat::Directory, 0, Some(directory.contents_length())),
        None => match tar::first_member(&leading)? {
            Some(end) => (ArchiveFormat::Tar, TAR_BLOCK, Some(end)),
            None => (ArchiveFormat::Custom, 0, None),
        },
    };
    if !opens(leading.get(base..).unwrap_or_default()) {
        return match directory {
            Some(_) => Err(damaged(0, "no `pg_dump` archive's header".to_owned())),
            None => Ok(None),
        };
    }
    let mut want = FIRST_READ;
    loop {
        let head = source.read_at_most(0, want).await?;
        // Asked after the read, which may have met the end of a file whose
        // length was not known before it.
        let size = match directory {
            Some(directory) => Some(directory.contents_length()),
            None => source.extent().await?.exact(),
        };
        // The bytes its table of contents may run to, where those are known.
        let limit = match (contents_end, size) {
            (Some(end), Some(size)) => Some(end.min(size)),
            (end, size) => end.or(size),
        };
        match Contents::read(&head, format, base) {
            Ok(contents) => {
                let placing = match (directory, contents_end) {
                    (Some(directory), _) => {
                        directory::place(directory, &contents, directory.contents_length()).await?
                    }
                    (None, Some(end)) => {
                        tar::place(&contents, size.map_or(end, |size| end.min(size)), size)?
                    }
                    (None, None) => custom::place(&contents, size)?,
                };
                let index = mapped::map(&contents, placing)?;
                if let Some(directory) = directory {
                    lay(directory, &index);
                }
                return Ok(Some(index));
            }
            Err(Stop::Refused(refusal)) => return Err(Error::ArchiveRefused(refusal)),
            Err(Stop::Short { offset, through }) => {
                // What is being read ends past the file's end, or where that is
                // not known, past where a read short of what it asked met it.
                if let Some(end) = limit.or_else(|| ended(&head, want))
                    && through > end
                {
                    let found = format!("a value runs to byte {through} of a file of {end}");
                    return Err(damaged(offset, found));
                }
                want = want.saturating_mul(4).max(usize::try_from(through).unwrap_or(usize::MAX));
            }
        }
    }
}

/// The file's length, where `head`, a read from its start of `want` bytes, is
/// short of them: the read met the end.
fn ended(head: &[u8], want: usize) -> Option<u64> {
    (head.len() < want).then_some(head.len() as u64)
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
