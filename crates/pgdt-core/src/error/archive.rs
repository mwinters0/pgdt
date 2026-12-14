//! Why a `pg_dump` archive is not read.

use std::fmt;
use std::sync::Arc;

use crate::EntryName;

/// **Why an archive, or an entry of one, is not read**
/// ([`Error::ArchiveRefused`](super::Error::ArchiveRefused)). Each naming no
/// entry is found before a row is read: opening the dump, or, of an archive
/// fetched or under a whole-file compression, as a scan meets its first bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveRefusal {
    /// The archive's format version, `(major, minor, revision)`, is none this
    /// build reads: what a `pg_dump` outside the supported majors writes
    /// (`docs/design/postgres-invariants.md`, I106), so no fixture could hold a
    /// reader of it to anything.
    Version((u8, u8, u8)),
    /// The file is the table of contents of another format's archive, the
    /// `toc.dat` of a directory or among a tar's members, the byte naming it.
    Format(u8),
    /// The archive is fetched from a server.
    Remote,
    /// The archive lies under a compression of the whole file.
    Compressed,
    /// The header or the table of contents does not read, at `offset` bytes
    /// into the file, where the archive holds `found`.
    Damaged { offset: u64, found: String },
    /// The file ends before this entry's data does, inside it or ahead of it:
    /// its `pg_dump` stopped, or a copy of it did.
    EntryCut(Arc<EntryName>),
    /// The data of the entry `dump_id` does not read: `offset` bytes into the
    /// file is `found`.
    EntryDamaged { dump_id: u32, offset: u64, found: String },
    /// The data of the entry `dump_id` does not decode: `found` is what its
    /// `codec` says of it, an offset in it counting the entry's compressed
    /// bytes.
    EntryUndecodable { dump_id: u32, codec: &'static str, found: String },
}

impl fmt::Display for ArchiveRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Version((major, minor, revision)) => write!(
                f,
                "a `pg_dump` archive of format version {major}.{minor}.{revision} is not read: \
                 versions 1.14 to 1.16 are, which `pg_dump` 13 to 18 write"
            ),
            Self::Format(format) => {
                // A directory's `toc.dat` states a tar's format, so that its
                // files can be put in one (`pg_backup_directory.c`).
                let of = match format {
                    3 => "the table of contents of a directory or tar archive",
                    _ => "a `pg_dump` archive of a format this build does not know",
                };
                write!(
                    f,
                    "{of} is not read: of `pg_dump`'s archive formats, only a \
                     `--format=custom` file is"
                )
            }
            Self::Remote => f.write_str(
                "a `pg_dump` archive is not read from a server — copy it to this machine and \
                 read the copy",
            ),
            Self::Compressed => f.write_str(
                "the compressed file holds a `pg_dump` archive, which is not read through a \
                 compression of the whole file — decompress it and read the archive itself",
            ),
            Self::Damaged { offset, found } => {
                write!(f, "the archive's table of contents is damaged: at byte {offset}, {found}")
            }
            Self::EntryCut(entry) => write!(
                f,
                "the archive is cut short: the file ends before the data of {entry} does, and \
                 only the tables whose data is whole can be read"
            ),
            Self::EntryDamaged { dump_id, offset, found } => write!(
                f,
                "the data of entry {dump_id} is damaged: at byte {offset} of the file is {found}"
            ),
            Self::EntryUndecodable { dump_id, codec, found } => {
                write!(f, "the data of entry {dump_id} is damaged: in its {codec} data, {found}")
            }
        }
    }
}
