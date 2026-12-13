//! What an archive's persisted facts ([`crate::persisted::archive`]) are read
//! as: its version, its method and its time as a person is shown them, and
//! whether it says where its data is.

use std::fmt;

use crate::{Archive, ArchiveMethod, ArchiveTime, ArchiveVersion, EntryData};

impl Archive {
    /// Whether some entry's data is where the archive does not say
    /// ([`EntryData::Unplaced`]), so finding it means reading past the data
    /// before it.
    pub fn unplaced(&self) -> bool {
        self.entries.iter().any(|entry| entry.data == EntryData::Unplaced)
    }
}

impl fmt::Display for ArchiveVersion {
    /// As `pg_restore` and its majors' release notes spell it, the revision
    /// always 0 and left out where it is.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { major, minor, revision } = self;
        match revision {
            0 => write!(f, "{major}.{minor}"),
            _ => write!(f, "{major}.{minor}.{revision}"),
        }
    }
}

impl fmt::Display for ArchiveMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::None => "uncompressed",
            Self::Gzip => "gzip",
            Self::Lz4 => "lz4",
            Self::Zstd => "zstd",
        })
    }
}

impl fmt::Display for ArchiveTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { year, month, day, hour, minute, second } = self;
        write!(f, "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
    }
}
