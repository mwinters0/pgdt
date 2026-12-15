//! What an archive's persisted facts ([`crate::persisted::archive`]) are read
//! as: its version, its method and its time as a person is shown them, and
//! whether it says where its data is.

use std::fmt;
use std::sync::Arc;

use pgdt_core::{ArchiveRefusal, EntryName, NotWhole};

use crate::{Archive, ArchiveMethod, ArchiveTime, ArchiveVersion, EntryData};

impl Archive {
    /// Whether some entry's data is where neither the archive says nor a pass
    /// has found ([`EntryData::Unplaced`]), so finding it means reading past
    /// the data before it.
    pub fn unplaced(&self) -> bool {
        self.entries.iter().any(|entry| entry.data == EntryData::Unplaced)
    }

    /// The first entry the file is known to end before the end of
    /// ([`EntryData::Cut`]), as it then does before every later one's; in a
    /// directory, the first whose own file is not whole, which says nothing of a
    /// later one's.
    pub fn cut(&self) -> Option<&Arc<EntryName>> {
        self.entries.iter().find(|entry| entry.data == EntryData::Cut).map(|entry| &entry.name)
    }

    /// **Why the data of the entry `name`, one cut ([`EntryData::Cut`]), is
    /// not read**: the file ends before it does, or in a directory its own file
    /// is not whole, said from what the map holds so that every run over it
    /// says the same.
    pub fn cut_refusal(&self, name: &Arc<EntryName>) -> ArchiveRefusal {
        let entry = &self.entries[name.place as usize];
        let Some(file) = &entry.file else { return ArchiveRefusal::EntryCut(Arc::clone(name)) };
        let (file, how) = match &file.found {
            None => (file.stated.clone(), NotWhole::Missing),
            Some(found) if name.table.is_some() => (found.clone(), NotWhole::Short),
            Some(found) => (found.clone(), NotWhole::ObjectMissing),
        };
        ArchiveRefusal::FileNotWhole { entry: Arc::clone(name), file, how }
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
