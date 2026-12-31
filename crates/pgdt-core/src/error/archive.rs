//! Why a `pg_dump` archive is not read.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use crate::EntryName;

/// **Why an archive, or an entry of one, is not read**
/// ([`Error::ArchiveRefused`](super::Error::ArchiveRefused)). Each naming no
/// entry is found before a row is read: opening the dump, or, of an archive
/// fetched or under a whole-file compression, as a scan meets its first bytes.
/// But a large object's file that is [`NotRegular`](Self::NotRegular), which a
/// parse meets after every row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveRefusal {
    /// The archive's format version, `(major, minor, revision)`, is none this
    /// build reads: what a `pg_dump` outside the supported majors writes
    /// (`docs/design/postgres-invariants.md`, I106), so no fixture could hold a
    /// reader of it to anything.
    Version((u8, u8, u8)),
    /// The file states another format than this build reads a file of, the byte
    /// naming it.
    Format(u8),
    /// The file is the table of contents of a directory archive, `toc.dat`,
    /// given alone: `directory` is where it lies, where the dump was opened by a
    /// path.
    ContentsAlone { directory: Option<PathBuf> },
    /// The directory holds no `toc.dat`, so it is no archive.
    NoContents,
    /// The table of contents of a directory archive, found under the name
    /// `name`, does not decode: `found` is what its codec says of it.
    ContentsUndecodable { name: String, found: String },
    /// The entry `dump_id` names its file by `name`, which holds a path
    /// separator.
    FileName { dump_id: u32, name: String },
    /// The file of this name in the directory is not a regular one.
    NotRegular(String),
    /// The file is a tar whose first member is `first` and not an archive's
    /// `toc.dat`, as a tar `pg_dump` wrote opens, or one somebody made of its files does
    /// (`docs/design/postgres-invariants.md`, I120): none `pg_restore` reads.
    ForeignTar { first: String },
    /// The archive is fetched from a server.
    Remote,
    /// The archive lies under a compression of the whole file, and an entry
    /// holding data is compressed inside it too: `pg_dump -Fc | gzip`.
    Compressed,
    /// The header or the table of contents does not read, at `offset` bytes
    /// into the file, where the archive holds `found`.
    Damaged { offset: u64, found: String },
    /// The file ends before this entry's data does, inside it or ahead of it:
    /// its `pg_dump` stopped, or a copy of it did.
    EntryCut(Arc<EntryName>),
    /// The file `file` of a directory archive, holding the data of `entry`, is
    /// not whole, as `how` says; no other file is any less whole for it.
    FileNotWhole { entry: Arc<EntryName>, file: String, how: NotWhole },
    /// The data of the entry `dump_id` does not read: `offset` bytes into the
    /// file is `found`.
    EntryDamaged { dump_id: u32, offset: u64, found: String },
    /// The data of the entry `dump_id` does not decode: `found` is what its
    /// `codec` says of it, an offset in it counting the entry's compressed
    /// bytes.
    EntryUndecodable { dump_id: u32, codec: &'static str, found: String },
}

/// How a directory archive's file is not whole
/// ([`ArchiveRefusal::FileNotWhole`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotWhole {
    /// It is not there.
    Missing,
    /// It ends before the end of its rows is marked, by a `\.` and the newline
    /// after it for a `COPY`'s and by two newlines for `INSERT`s', or inside the
    /// compressed stream holding them. Every row may yet be there
    /// (`docs/design/decisions.md`, "D312", "D313").
    Short,
    /// It is a listing of large objects, one of whose files is not there.
    ObjectMissing,
}

impl ArchiveRefusal {
    /// Whether it says the data of an entry is not all there: the file ends
    /// before it, or a directory's file is not whole.
    pub fn is_cut(&self) -> bool {
        matches!(self, Self::EntryCut(_) | Self::FileNotWhole { .. })
    }
}

impl fmt::Display for ArchiveRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Version((major, minor, revision)) => write!(
                f,
                "a `pg_dump` archive of format version {major}.{minor}.{revision} is not read: \
                 versions 1.14 to 1.16 are, which `pg_dump` 13 to 18 write"
            ),
            Self::Format(format) => write!(
                f,
                "a `pg_dump` archive stating the format {format} is not read: of the archives \
                 that are one file, only a `--format=custom` and a `--format=tar` one are"
            ),
            Self::ContentsAlone { directory } => {
                f.write_str(
                    "this is the table of contents of a directory archive, whose rows are in the \
                     files beside it — give the directory itself",
                )?;
                match directory {
                    Some(directory) => write!(f, ", `{}`", directory.display()),
                    None => Ok(()),
                }
            }
            Self::NoContents => f.write_str(
                "the directory holds no `toc.dat`, so it is not a `pg_dump --format=directory` \
                 archive",
            ),
            Self::ContentsUndecodable { name, found } => {
                write!(f, "the archive's table of contents, `{name}`, is damaged: {found}")
            }
            Self::FileName { dump_id, name } => write!(
                f,
                "entry {dump_id} names its file `{name}`, a path and not a file of the archive's \
                 own directory"
            ),
            Self::NotRegular(name) => {
                write!(f, "`{name}` in the archive's directory is not a regular file")
            }
            Self::ForeignTar { first } => write!(
                f,
                "this tar opens with `{first}`, not with a `pg_dump` archive's `toc.dat`, so it is \
                 not one `pg_restore` reads — extract it and give the directory holding `toc.dat`"
            ),
            Self::Remote => f.write_str(
                "a `pg_dump` archive is not read from a server — copy it to this machine and \
                 read the copy",
            ),
            Self::Compressed => f.write_str(
                "the compressed file holds a `pg_dump` archive whose data is compressed too, \
                 which is not read — decompress the file and read the archive itself",
            ),
            Self::Damaged { offset, found } => {
                write!(f, "the archive's table of contents is damaged: at byte {offset}, {found}")
            }
            Self::EntryCut(entry) => write!(
                f,
                "the archive is cut short: the file ends before the data of {entry} does, and \
                 only the tables whose data is whole can be read"
            ),
            Self::FileNotWhole { entry, file, how } => {
                f.write_str("the archive is not whole: ")?;
                match how {
                    NotWhole::Missing => {
                        write!(f, "`{file}`, holding the data of {entry}, is not in its directory")
                    }
                    NotWhole::Short => write!(
                        f,
                        "`{file}`, holding the data of {entry}, is cut short, ending before the \
                         end of its rows is marked or inside the compressed stream holding them"
                    ),
                    NotWhole::ObjectMissing => write!(
                        f,
                        "a large object `{file}` lists for {entry} has no file in its directory"
                    ),
                }?;
                f.write_str(", and only the tables whose files are whole can be read")
            }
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
