//! An archive one of whose entries holds as many rows as a test asks for, wide
//! enough to be cut among readers, where every generated one's are a few.

use std::path::{Path, PathBuf};

use pgdt_dump::cache::CacheMode;
use pgdt_io::Origin;
use pgdt_model::{ArchiveEntry, EntryData};

use crate::{
    EntryMethod, archive_fixture, compressed_as, compressed_directory, directory_fixture,
    recompressed_archive, sandboxed_directory, with_stream,
};

/// The table whose entry [`wide_archive`] widens.
pub const WIDE_TABLE: &str = "public.escapes";

/// How [`wide_archive`] stores its entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WideStored {
    /// In a custom archive, a chunk every 4 KiB.
    Custom(EntryMethod),
    /// A file each of a directory archive, under this suffix's compression.
    Directory(&'static str),
}

/// Where each entry's data starts in the archive at `path`.
async fn entries(path: &Path) -> Vec<(ArchiveEntry, u64)> {
    let opened = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
    let archive = opened.contents.unwrap().index.archive.unwrap();
    let placed = archive.entries.iter().filter_map(|entry| match entry.data {
        EntryData::At(at) => Some((entry.clone(), at)),
        EntryData::None | EntryData::Unplaced | EntryData::Cut => None,
    });
    placed.collect()
}

/// The entry of [`WIDE_TABLE`] among `entries`.
fn wide(entries: &[(ArchiveEntry, u64)]) -> &(ArchiveEntry, u64) {
    let wide = entries.iter().find(|(entry, _)| entry.name.table.as_deref() == Some(WIDE_TABLE));
    wide.expect("edge_cases holds the table")
}

/// **`edge_cases` archived in `dir` as `stored` says, [`WIDE_TABLE`] holding
/// `rows` rows**, its compressed stream what `made` leaves of it: whole, cut
/// short or damaged.
pub async fn wide_archive(
    dir: &Path,
    stored: WideStored,
    rows: u64,
    made: impl Fn(Vec<u8>) -> Vec<u8>,
) -> PathBuf {
    let row = |n: u64| format!("{n}\t{:016x}\n", n.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let mut text: String = (0..rows).map(row).collect();
    text.push_str("\\.\n\n\n");
    match stored {
        WideStored::Custom(method) => {
            let path = dir.join("wide.dump");
            let (bare, _) = archive_fixture(16, "edge_cases", "custom-uncompressed");
            let starts: Vec<u64> = entries(&bare).await.iter().map(|(_, at)| *at).collect();
            let bare = std::fs::read(&bare).unwrap();
            let bytes = recompressed_archive(&bare, &starts, method, |_| 4096);
            std::fs::write(&path, &bytes).unwrap();
            let held = entries(&path).await;
            let starts: Vec<u64> = held.iter().map(|(_, at)| *at).collect();
            let stream = made(method.written(text.into_bytes()));
            let bytes = with_stream(&bytes, &starts, wide(&held).1, &stream, 4096);
            std::fs::write(&path, bytes).unwrap();
            path
        }
        WideStored::Directory(suffix) => {
            let bare = directory_fixture(16, "edge_cases", "directory-uncompressed");
            let held = entries(&bare).await;
            let file = wide(&held).0.file.as_ref().unwrap().found.clone().unwrap();
            let (_copied, copy) = sandboxed_directory(&bare, "bare.dir");
            let (_written, written) = compressed_directory(&copy, "wide.dir", suffix);
            let stream = made(compressed_as(text.as_bytes(), suffix));
            std::fs::write(written.join(format!("{file}{suffix}")), stream).unwrap();
            let path = dir.join("wide.dir");
            std::fs::create_dir(&path).unwrap();
            for file in std::fs::read_dir(written).unwrap() {
                let file = file.unwrap();
                std::fs::copy(file.path(), path.join(file.file_name())).unwrap();
            }
            path
        }
    }
}
