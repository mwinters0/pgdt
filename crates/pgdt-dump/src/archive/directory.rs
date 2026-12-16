//! Where a directory archive's data is ([`place`]): each entry's in a file of
//! its own, found as `pg_restore` finds it (`docs/design/postgres-invariants.md`,
//! I117, I118), and the files laid end to end after `toc.dat`
//! (`docs/design/decisions.md`, "D309"); and its source told of them
//! ([`lay`]).

use pgdt_core::{ArchiveRefusal, Error, Result};
use pgdt_io::{DirectoryFiles, EntryCodec, FoundFile};
use pgdt_model::{Archive, ArchiveFormat, ArchiveMethod, DumpIndex, EntryData, EntryFile};

use super::contents::{Contents, DataPlace, Entry};
use super::mapped::{LARGE_OBJECTS, Placed, Placing};

/// **Each entry's data in the files of `directory`**, whose `toc.dat` is
/// `contents_size` bytes: a file not there leaves its entry cut, where it would
/// have lain.
pub(super) async fn place(
    directory: &DirectoryFiles,
    contents: &Contents<'_>,
    contents_size: u64,
) -> Result<Placing> {
    let names = contents.entries.iter().filter_map(|entry| names_of(entry, contents).transpose());
    let mut names = names.collect::<Result<Vec<Names>>>()?;
    let stated = names.iter().map(|names| names.stated.clone()).collect();
    let mut found = directory.find(stated).await?;
    // A listing under the name `pg_dump` gives it, where the entry states none.
    let (mut missed, mut fallbacks) = (Vec::new(), Vec::new());
    for (at, names) in names.iter_mut().enumerate().filter(|(at, _)| found[*at].is_none()) {
        if let Some(fallback) = names.fallback.take() {
            missed.push(at);
            fallbacks.push(fallback);
        }
    }
    let instead = directory.find(fallbacks.clone()).await?;
    for ((at, fallback), file) in missed.into_iter().zip(fallbacks).zip(instead) {
        if file.is_some() {
            (names[at].stated, found[at]) = (fallback, file);
        }
    }

    let mut files = names.into_iter().map(|names| names.stated).zip(found);
    let mut size = contents_size;
    let entries = contents.entries.iter().map(|entry| {
        let start = size;
        if entry.data == DataPlace::None {
            return Placed { data: EntryData::None, start, method: None, file: None };
        }
        let (stated, found) = files.next().expect("a name for each entry with data");
        let (data, method) = match &found {
            Some(found) => (EntryData::At(start), Some(method(found))),
            None => (EntryData::Cut, None),
        };
        size += found.as_ref().map_or(0, |found| found.stored_size);
        let file = EntryFile { stated, found: found.map(|found| found.name) };
        Placed { data, start, method, file: Some(file) }
    });
    let entries = entries.collect();
    Ok(Placing { format: ArchiveFormat::Directory, size, unscanned: false, entries })
}

/// The names an entry's file is looked for under.
struct Names {
    stated: String,
    /// The name looked for where there is none under `stated`.
    fallback: Option<String>,
}

/// `entry`'s, or `None` where it has no data. A listing of large objects is
/// `blobs.toc` before 1.16 whatever its entry states, and from it `pg_dump`'s
/// own name for one where the entry states a file that is not there, as a tar's
/// does (I117).
fn names_of(entry: &Entry<'_>, contents: &Contents<'_>) -> Result<Option<Names>> {
    let DataPlace::File(name) = &entry.data else { return Ok(None) };
    if name.contains('/') {
        let refusal = ArchiveRefusal::FileName { dump_id: entry.dump_id, name: name.clone() };
        return Err(Error::ArchiveRefused(refusal));
    }
    let names = |stated: &str, fallback| Names { stated: stated.to_owned(), fallback };
    Ok(Some(match entry.kind == LARGE_OBJECTS {
        true if contents.version.minor < 16 => names("blobs.toc", None),
        true => names(name, Some(format!("blobs_{}.toc", entry.dump_id))),
        false => names(name, None),
    }))
}

fn method(found: &FoundFile) -> ArchiveMethod {
    match found.codec {
        None => ArchiveMethod::None,
        Some(EntryCodec::Gzip) => ArchiveMethod::Gzip,
        Some(EntryCodec::Lz4) => ArchiveMethod::Lz4,
        Some(EntryCodec::Zstd) => ArchiveMethod::Zstd,
    }
}

/// **`directory` told of the files `index` maps**: how long they are laid end
/// to end, and those holding a table's rows, which its identity is read from
/// beside `toc.dat`. A large object's is none of them, nor their listing
/// (`docs/design/decisions.md`, "D310"), so a listing changed since it was
/// mapped keeps the size it had, which no read goes by. Nothing of a map that is no
/// directory's, which the cache holding it is then refused for.
pub(crate) fn lay(directory: &DirectoryFiles, index: &DumpIndex) {
    let Some(archive) = index.archive.as_deref() else { return };
    let Archive { format: ArchiveFormat::Directory, entries, .. } = archive else { return };
    let rows = entries.iter().filter(|entry| entry.name.table.is_some());
    let watched = rows.filter_map(|entry| entry.file.as_ref());
    directory.lay(watched.map(|file| file.stated.clone()).collect(), index.scanned_through);
}
