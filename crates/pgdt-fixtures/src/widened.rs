//! An archive one of whose entries holds as many rows as a test asks for, wide
//! enough to be cut among readers, where every generated one's are a few.

use std::path::{Path, PathBuf};

use pgdt_dump::cache::CacheMode;
use pgdt_io::Origin;
use pgdt_model::{ArchiveEntry, EntryData};

use crate::{
    EntryMethod, archive_fixture, compressed_as, compressed_directory, decompressed_directory,
    directory_fixture, recompressed_archive, tar_fixture, tar_members, tar_of, with_stream,
};

/// The table whose entry [`wide_archive`] widens.
pub const WIDE_TABLE: &str = "public.escapes";

/// How [`wide_archive`] stores its entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WideStored {
    /// In a custom archive, a chunk every 4 KiB.
    Custom(EntryMethod),
    /// A file each of a directory archive, under this suffix's compression, or
    /// as they are where it is empty.
    Directory(&'static str),
    /// A member each of a tar.
    Tar,
}

/// What [`wide_archive`]'s rows are written as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WideRows {
    /// A `COPY` block's.
    Copy,
    /// `INSERT` statements, one a row.
    Inserts,
}

impl WideRows {
    /// The data of an entry holding `rows` of them, as `pg_dump` writes it.
    pub fn text(self, rows: u64) -> String {
        let row = |n: u64| {
            let value = n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            match self {
                Self::Copy => format!("{n}\t{value:016x}\n"),
                Self::Inserts => {
                    format!("INSERT INTO {WIDE_TABLE} VALUES ({n}, '{value:016x}');\n")
                }
            }
        };
        let mut text: String = (0..rows).map(row).collect();
        text.push_str(match self {
            Self::Copy => "\\.\n\n\n",
            Self::Inserts => "\n\n",
        });
        text
    }
}

/// Each entry of the archive at `path`.
async fn listed(path: &Path) -> Vec<ArchiveEntry> {
    let opened = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
    opened.contents.unwrap().index.archive.unwrap().entries.clone()
}

/// The entry of [`WIDE_TABLE`] among `entries`.
fn wide(entries: &[ArchiveEntry]) -> &ArchiveEntry {
    let wide = entries.iter().find(|entry| entry.name.table.as_deref() == Some(WIDE_TABLE));
    wide.expect("edge_cases holds the table")
}

/// Where each of `entries` holding data starts, a custom archive's.
fn starts(entries: &[ArchiveEntry]) -> Vec<u64> {
    entries.iter().filter_map(start).collect()
}

fn start(entry: &ArchiveEntry) -> Option<u64> {
    match entry.data {
        EntryData::At(at) => Some(at),
        EntryData::None | EntryData::Unplaced | EntryData::Cut => None,
    }
}

/// **`edge_cases` archived in `dir` as `stored` says, [`WIDE_TABLE`] holding
/// `count` rows written as `rows`**, its stream, compressed where it is, what
/// `made` leaves of it: whole, cut short or damaged.
pub async fn wide_archive(
    dir: &Path,
    stored: WideStored,
    (rows, count): (WideRows, u64),
    made: impl Fn(Vec<u8>) -> Vec<u8>,
) -> PathBuf {
    let text = rows.text(count).into_bytes();
    let inserts = rows == WideRows::Inserts;
    match stored {
        WideStored::Custom(method) => {
            let path = dir.join("wide.dump");
            let flag_set = if inserts { "custom-inserts" } else { "custom-uncompressed" };
            let (from, _) = archive_fixture(16, "edge_cases", flag_set);
            let places = starts(&listed(&from).await);
            let from = std::fs::read(&from).unwrap();
            let bytes = recompressed_archive(&from, &places, method, |_| 4096);
            std::fs::write(&path, &bytes).unwrap();
            let held = listed(&path).await;
            let stream = made(method.written(text));
            let place = start(wide(&held)).expect("a custom archive states its places");
            let bytes = with_stream(&bytes, &starts(&held), place, &stream, 4096);
            std::fs::write(&path, bytes).unwrap();
            path
        }
        WideStored::Directory(suffix) => {
            let flag_set = if inserts { "directory-inserts" } else { "directory-uncompressed" };
            let from = directory_fixture(16, "edge_cases", flag_set);
            let (_bare, bare) = decompressed_directory(&from, "bare.dir");
            let file = wide(&listed(&bare).await).file.as_ref().unwrap().found.clone().unwrap();
            let (_written, written) = match suffix {
                "" => decompressed_directory(&bare, "wide.dir"),
                suffix => compressed_directory(&bare, "wide.dir", suffix),
            };
            let stream = match suffix {
                "" => text,
                suffix => compressed_as(&text, suffix),
            };
            std::fs::write(written.join(format!("{file}{suffix}")), made(stream)).unwrap();
            let path = dir.join("wide.dir");
            std::fs::create_dir(&path).unwrap();
            for file in std::fs::read_dir(written).unwrap() {
                let file = file.unwrap();
                std::fs::copy(file.path(), path.join(file.file_name())).unwrap();
            }
            path
        }
        WideStored::Tar => {
            let from = tar_fixture(16, "edge_cases", if inserts { "tar-inserts" } else { "tar" });
            let member = format!("{}.dat", wide(&listed(&from).await).name.dump_id);
            let mut members = tar_members(&std::fs::read(&from).unwrap());
            let held = members.iter_mut().find(|(name, _)| *name == member);
            held.expect("each table's data is a member").1 = made(text);
            let path = dir.join("wide.tar");
            std::fs::write(&path, tar_of(&members, true)).unwrap();
            path
        }
    }
}
