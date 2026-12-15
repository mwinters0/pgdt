//! **A directory archive's files of rows read as its plain twin's blocks**
//! (`docs/design/decisions.md`, "D309"): each through its own file, from its
//! first byte, by as many readers as a plain block where none is compressed;
//! a file missing or short condemning its own table alone, and a parse
//! answering for the large objects' files without opening one. What a person
//! does to an archive is done to a copy.

use std::path::Path;

use pgdt_core::{ArchiveRefusal, Error, NotWhole};
use pgdt_dump::cache::{CacheMode, Held, colocated_path};
use pgdt_dump::internal::block_source;
use pgdt_dump::{ReadOptions, check_tiling};
use pgdt_fixtures::{
    all_directories, arranged, decompressed_directory, directory_fixture, extracted_tar,
    fixtures_root, sandboxed, sandboxed_directory,
};
use pgdt_io::{Origin, PartitionBoundaries, Recommendation};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{MapRun, map_file};
use pgdt_model::{ArchiveEntry, DumpIndex, EntryData, PostgresInvalidValues};
use tokio_util::sync::CancellationToken;

/// A parse of `path`, `jobs` readers allowed, each reading as `read` says,
/// its map saved beside it.
async fn parsed_at(path: &Path, jobs: usize, read: ReadOptions) -> pgdt_core::Result<MapRun> {
    let origin = Origin::local(path);
    let opened = CacheMode::enabled(colocated_path(path)).open(&origin).await?;
    let (invalid, token) = (PostgresInvalidValues::Default, CancellationToken::new());
    let request = StatisticsRequest::default();
    map_file(opened, read, &arranged(jobs), invalid, &request, &token).await
}

async fn parsed(path: &Path) -> pgdt_core::Result<MapRun> {
    parsed_at(path, 1, ReadOptions::default()).await
}

/// The map the cache beside `path` holds.
async fn saved(path: &Path) -> DumpIndex {
    let mode = CacheMode::enabled(colocated_path(path));
    match mode.open(&Origin::local(path)).await.unwrap().cache {
        Held::Loaded(loaded) => loaded.index,
        other => panic!("{}: no cache: {other:?}", path.display()),
    }
}

/// The entries of `index` holding a table's rows.
fn rows(index: &DumpIndex) -> Vec<&ArchiveEntry> {
    let entries = index.archive.as_ref().unwrap().entries.iter();
    entries.filter(|entry| entry.name.table.is_some()).collect()
}

/// The name `entry`'s file was found under.
fn found(entry: &ArchiveEntry) -> &str {
    entry.file.as_ref().unwrap().found.as_deref().unwrap()
}

/// **Every table of every directory reads as its plain twin's**, its files
/// decompressed by hand, by one reader and by four over small chunks: each
/// block's rows counted, censused, gathered and checked alike, its offsets
/// counted from its file's first byte. Each is advised as a plain file is, the
/// archive's readers recommended as a plain dump's.
#[tokio::test]
async fn every_directory_s_rows_are_its_plain_twin_s() {
    let (mut blocks, mut runs) = (0, 0);
    for (directory, _, twin) in all_directories() {
        let (_dir, path) = decompressed_directory(&directory, "a.dir");
        let (_plain_dir, plain) = sandboxed(&twin, "plain.sql");
        let plain = parsed(&plain).await.unwrap().index;
        for (jobs, read) in [(1, 1 << 20), (4, 1 << 10)] {
            let at = format!("{}, {jobs} readers", directory.display());
            std::fs::remove_file(colocated_path(&path)).ok();
            let read = ReadOptions::default().with_chunk_size(read);
            let run = parsed_at(&path, jobs, read).await.unwrap_or_else(|e| panic!("{at}: {e}"));
            assert_eq!(run.interrupted, None, "{at}");
            assert_eq!(run.index.unread().count(), 0, "{at}");
            assert_eq!(check_tiling(&run.index.spans, run.index.scanned_through), [], "{at}");
            assert_eq!(run.index.blocks().count(), plain.blocks().count(), "{at}");
            for (read, plain) in run.index.blocks().zip(plain.blocks()) {
                let at = format!("{at}: {}", read.header.qualified_name());
                assert_eq!(read.syntax, plain.syntax, "{at}");
                assert_eq!(read.header, plain.header, "{at}");
                assert_eq!(read.partition_root, plain.partition_root, "{at}");
                assert_eq!(read.record, plain.record, "{at}");
                let (own, theirs) = (&read.address, &plain.address);
                assert_eq!((own.header_offset, own.data_offset), (0, 0), "{at}");
                let past = |offset: u64| offset - theirs.data_offset;
                assert_eq!(own.terminator_offset, past(theirs.terminator_offset), "{at}");
                assert_eq!(own.end_offset, past(theirs.end_offset), "{at}");
                (blocks, runs) = (blocks + 1, runs + usize::from(read.syntax.is_insert()));
            }
            let (mut saved, mut index) = (saved(&path).await, run.index);
            (saved.diagnostics, index.diagnostics) = (Vec::new(), Vec::new());
            assert!(saved == index, "{at}");
        }

        let opened = CacheMode::DISABLED.open(&Origin::local(&path)).await.unwrap();
        let ceiling = matches!(opened.source.default_workers(), Recommendation::Ceiling(_));
        assert!(ceiling, "{}", directory.display());
        let index = opened.contents.unwrap().index;
        for block in index.unread() {
            let own = block_source(&opened.source, index.archive.as_deref(), &block.start).unwrap();
            let advice = own.partitions(0..own.extent().await.unwrap().exact().unwrap());
            let anywhere = matches!(advice.boundaries(), PartitionBoundaries::Anywhere);
            assert!(anywhere, "{}: {}", directory.display(), block.header.qualified_name());
        }
    }
    assert!(blocks > 1000 && runs > 50, "{blocks} blocks, {runs} of them runs");
}

/// **A compressed file of rows is refused by name**, and makes the archive's
/// readers one, an unstated count reading each file of it by one.
#[tokio::test]
async fn a_compressed_file_is_refused_by_name() {
    let (_dir, path) =
        sandboxed_directory(&directory_fixture(16, "edge_cases", "directory"), "a.dir");
    let opened = CacheMode::DISABLED.open(&Origin::local(&path)).await.unwrap();
    assert_eq!(opened.source.default_workers(), Recommendation::Workers(1));
    let first = found(rows(&opened.contents.unwrap().index)[0]).to_owned();
    match parsed(&path).await.map(drop) {
        Err(Error::ArchiveRefused(ArchiveRefusal::FileCompressed(name))) => {
            assert_eq!(name, first);
        }
        other => panic!("not refused so: {other:?}"),
    }
}

/// What is done to the file of a table to leave it not whole.
#[derive(Debug, Clone, Copy)]
enum Damage {
    Removed,
    Emptied,
    /// Ended before its `\.`, or under `--inserts` its two newlines.
    CutOnARow,
    CutInsideARow,
}

impl Damage {
    /// `bytes`, a file of rows, so damaged; `None` for one removed.
    fn of(self, bytes: &[u8]) -> Option<Vec<u8>> {
        let rows = match bytes.windows(3).rposition(|w| w == b"\\.\n") {
            Some(end) => end,
            None => bytes.len() - 2,
        };
        match self {
            Self::Removed => None,
            Self::Emptied => Some(Vec::new()),
            Self::CutOnARow => Some(bytes[..rows].to_vec()),
            Self::CutInsideARow => Some(bytes[..rows.saturating_sub(3)].to_vec()),
        }
    }
}

/// **A file of rows missing or short condemns its own table alone**: a parse
/// reads and saves every other, then is refused by the first that is not
/// whole, naming its file, and refused so again over what it saved; a query
/// of another table answers.
#[tokio::test]
async fn a_file_not_whole_condemns_its_own_table_alone() {
    let mut refusals = 0;
    for flag_set in ["directory-uncompressed", "directory-inserts"] {
        let (_whole_dir, whole) =
            decompressed_directory(&directory_fixture(16, "edge_cases", flag_set), "a.dir");
        let tables = parsed(&whole).await.unwrap().index;
        let entries = rows(&tables);
        for (nth, entry) in entries.iter().enumerate() {
            let name = found(entry);
            let bytes = std::fs::read(whole.join(name)).unwrap();
            // A file holding no row cut on its end is whole but for its own.
            let has_rows = tables.blocks().nth(nth).unwrap().record.row_count > 0;
            for damage in
                [Damage::Removed, Damage::Emptied, Damage::CutOnARow, Damage::CutInsideARow]
            {
                if !has_rows && matches!(damage, Damage::CutInsideARow) {
                    continue;
                }
                let at = format!("{flag_set}: {name}, {damage:?}");
                let (_dir, path) = sandboxed_directory(&whole, "a.dir");
                std::fs::remove_file(colocated_path(&path)).ok();
                match damage.of(&bytes) {
                    Some(damaged) => std::fs::write(path.join(name), damaged).unwrap(),
                    None => std::fs::remove_file(path.join(name)).unwrap(),
                }
                let how = match damage {
                    Damage::Removed => NotWhole::Missing,
                    _ => NotWhole::Short,
                };
                let mut left: Option<DumpIndex> = None;
                for _ in 0..2 {
                    match parsed(&path).await.map(drop) {
                        Err(Error::ArchiveRefused(ArchiveRefusal::FileNotWhole {
                            entry: of,
                            file,
                            how: said,
                        })) => {
                            assert_eq!(
                                (&of, file.as_str(), said),
                                (&entry.name, name, how),
                                "{at}"
                            );
                        }
                        other => panic!("{at}: not refused so: {other:?}"),
                    }
                    let saved = saved(&path).await;
                    assert_eq!(saved.blocks().count(), entries.len() - 1, "{at}");
                    let archive = saved.archive.as_ref().unwrap();
                    assert_eq!(archive.cut(), Some(&entry.name), "{at}");
                    let cut = archive.entries.iter().filter(|e| e.data == EntryData::Cut);
                    assert_eq!(cut.count(), 1, "{at}");
                    assert!(left.is_none_or(|left| left == saved), "{at}");
                    left = Some(saved);
                    refusals += 1;
                }
            }
        }
    }
    assert!(refusals > 40, "{refusals}");
}

/// **A parse answers for the large objects by their files being there, and
/// opens none**: a listing naming an object with no file leaves its entry not
/// whole, every table read; one whose object is there under a suffix, or cut
/// short, or holding nothing, is whole. A listing's line that is not one is
/// refused by its place. An extracted tar's, at every major, is read whole.
#[tokio::test]
async fn the_large_objects_are_answered_for_by_their_files() {
    for version in pgdt_fixtures::VERSIONS {
        let tar = fixtures_root().join(format!("{version}/objects/tar.tar"));
        let (_dir, path) = extracted_tar(&tar);
        let run = parsed(&path).await.unwrap_or_else(|e| panic!("{version}: {e}"));
        assert_eq!(run.index.unread().count(), 0, "{version}");
    }
    for version in [16, 18] {
        let (_whole_dir, whole) =
            decompressed_directory(&directory_fixture(version, "objects", "directory"), "a.dir");
        let tables = parsed(&whole).await.unwrap().index.blocks().count();
        std::fs::remove_file(colocated_path(&whole)).unwrap();
        let objects: Vec<String> = std::fs::read_dir(&whole)
            .unwrap()
            .map(|file| file.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("blob_"))
            .collect();
        let object = &objects[0];
        let changed = |change: &dyn Fn(&Path)| {
            let (dir, path) = sandboxed_directory(&whole, "a.dir");
            change(&path);
            (dir, path)
        };

        // Gone.
        let (_dir, path) = changed(&|path| std::fs::remove_file(path.join(object)).unwrap());
        match parsed(&path).await.map(drop) {
            Err(Error::ArchiveRefused(ArchiveRefusal::FileNotWhole { entry, how, .. })) => {
                assert_eq!((entry.kind.as_str(), how), ("BLOBS", NotWhole::ObjectMissing));
            }
            other => panic!("{version}: not refused so: {other:?}"),
        }
        let saved = saved(&path).await;
        assert_eq!(saved.blocks().count(), tables, "{version}");
        assert!(saved.archive.as_ref().unwrap().cut().is_some(), "{version}");

        // There under a suffix, short, or empty: nothing is opened.
        let suffixed = |path: &Path| {
            std::fs::rename(path.join(object), path.join(format!("{object}.gz"))).unwrap();
        };
        let short = |path: &Path| std::fs::write(path.join(object), "x").unwrap();
        let empty = |path: &Path| std::fs::write(path.join(object), "").unwrap();
        let changes: [&dyn Fn(&Path); 3] = [&suffixed, &short, &empty];
        for change in changes {
            let (_dir, path) = changed(change);
            parsed(&path).await.unwrap_or_else(|e| panic!("{version}: {e}"));
        }

        // A listing's line that names no object.
        let listing = std::fs::read_dir(&whole)
            .unwrap()
            .map(|file| file.unwrap().file_name().to_string_lossy().into_owned())
            .find(|name| name.ends_with(".toc"))
            .unwrap();
        let (_dir, path) = changed(&|path| {
            let mut bytes = std::fs::read(path.join(&listing)).unwrap();
            bytes.extend_from_slice(b"none\n");
            std::fs::write(path.join(&listing), bytes).unwrap();
        });
        let listed = std::fs::read(path.join(&listing)).unwrap().len() as u64;
        match parsed(&path).await.map(drop) {
            Err(Error::ArchiveRefused(ArchiveRefusal::EntryDamaged { offset, .. })) => {
                assert_eq!(offset, listed - 5, "{version}");
            }
            other => panic!("{version}: not refused so: {other:?}"),
        }
    }
}
