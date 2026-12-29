//! **A directory archive's files of rows read as its plain twin's blocks**
//! (`docs/design/decisions.md`, "D309", "D313"): each through its own file,
//! from its first byte, by as many readers as a plain block where none is
//! compressed, and by the one its source recommends where any is, however it
//! came to be; a file
//! missing or short condemning its own table alone, and a parse answering for
//! the large objects' files without opening one. What a person does to an
//! archive is done to a copy.

use std::path::Path;

use pgdt_core::{ArchiveRefusal, Error, NotWhole};
use pgdt_dump::cache::{CacheMode, Held, colocated_path};
use pgdt_dump::internal::block_source;
use pgdt_dump::{ReadOptions, check_tiling};
use pgdt_fixtures::{
    all_directories, arranged, compressed_directory, decompressed_directory, directory_fixture,
    extracted_tar, fixtures_root, sandboxed, sandboxed_directory,
};
use pgdt_io::{Origin, PartitionBoundaries, Recommendation};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{MapRun, map_file};
use pgdt_model::{ArchiveEntry, ArchiveMethod, DumpIndex, EntryData, PostgresInvalidValues};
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

/// The blocks of `read` against those of `plain`, its plain twin's: each
/// block's rows counted, censused, gathered and checked alike, its offsets
/// counted from its file's first byte. How many, and how many are runs.
fn held_to_twin(read: &DumpIndex, plain: &DumpIndex, at: &str) -> (usize, usize) {
    let (mut blocks, mut runs) = (0, 0);
    assert_eq!(read.blocks().count(), plain.blocks().count(), "{at}");
    for (read, plain) in read.blocks().zip(plain.blocks()) {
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
    (blocks, runs)
}

/// **Every table of every directory reads as its plain twin's**, as `pg_dump`
/// wrote it and its files decompressed by hand, by one reader and by four over
/// small chunks ([`held_to_twin`]). A file under none is advised as a plain
/// file is, the archive's readers recommended as a plain dump's where no file
/// of rows is compressed; one compressed is one reader's, and makes the
/// archive's one.
#[tokio::test]
async fn every_directory_s_rows_are_its_plain_twin_s() {
    let (mut blocks, mut runs) = (0, 0);
    for ((directory, _, twin), decompressed) in all_directories()
        .into_iter()
        .flat_map(|fixture| [(fixture.clone(), false), (fixture, true)])
    {
        let (_dir, path) = match decompressed {
            true => decompressed_directory(&directory, "a.dir"),
            false => sandboxed_directory(&directory, "a.dir"),
        };
        let (_plain_dir, plain) = sandboxed(&twin, "plain.sql");
        let plain = parsed(&plain).await.unwrap().index;
        for (jobs, read) in [(1, 1 << 20), (4, 1 << 10)] {
            let at =
                format!("{}, decompressed {decompressed}, {jobs} readers", directory.display());
            std::fs::remove_file(colocated_path(&path)).ok();
            let read = ReadOptions::default().with_chunk_size(read);
            let run = parsed_at(&path, jobs, read).await.unwrap_or_else(|e| panic!("{at}: {e}"));
            assert_eq!(run.interrupted, None, "{at}");
            assert_eq!(run.index.unread().count(), 0, "{at}");
            assert_eq!(check_tiling(&run.index.spans, run.index.scanned_through), [], "{at}");
            let (read, inserts) = held_to_twin(&run.index, &plain, &at);
            (blocks, runs) = (blocks + read, runs + inserts);
            let (mut saved, mut index) = (saved(&path).await, run.index);
            (saved.diagnostics, index.diagnostics) = (Vec::new(), Vec::new());
            assert!(saved == index, "{at}");
        }
        let at = format!("{}, decompressed {decompressed}", directory.display());
        advised(&path, &at).await;
    }
    assert!(blocks > 2000 && runs > 100, "{blocks} blocks, {runs} of them runs");
}

/// **What the directory at `path` advises**: a file of rows under none as a
/// plain file is, one compressed one reader's; the archive's readers a plain
/// dump's where none is compressed, else one.
async fn advised(path: &Path, at: &str) {
    let opened = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
    let index = opened.contents.unwrap().index;
    let compressed = |entry: &ArchiveEntry| entry.method != Some(ArchiveMethod::None);
    let any = rows(&index).into_iter().any(compressed);
    // Each is too short to be shared, so a run gathering its rows is told no more.
    match opened.source.default_workers(pgdt_io::RowWork::Recorded) {
        Recommendation::Ceiling(_) => assert!(!any, "{at}"),
        Recommendation::Workers(one) => assert!(any && one == 1, "{at}"),
    }
    let archive = index.archive.as_deref();
    for block in index.unread() {
        let at = format!("{at}: {}", block.header.qualified_name());
        let name = block.start.entry.as_ref().unwrap();
        let own = block_source(&opened.source, archive, &block.start).unwrap();
        let advice = own.partitions(0..1 << 20, 1 << 10, pgdt_io::DEFAULT_MEMORY_BUDGET);
        match compressed(&archive.unwrap().entries[name.place as usize]) {
            true => assert!(advice.is_one_readers(), "{at}"),
            false => assert_eq!(*advice.boundaries(), PartitionBoundaries::Anywhere, "{at}"),
        }
    }
}

/// **A directory whose files are compressed by hand reads as `pg_dump`'s
/// does**, `toc.dat` among them: each under gzip, lz4 or zstd, and each file
/// under another of them or none, its rows read by one reader and by four.
#[tokio::test]
async fn a_directory_compressed_by_hand_reads_as_pg_dump_s() {
    let mut read = 0;
    for flag_set in ["directory-uncompressed", "directory-inserts"] {
        let fixture = directory_fixture(16, "edge_cases", flag_set);
        let (_whole_dir, whole) = decompressed_directory(&fixture, "a.dir");
        let plain = parsed(&whole).await.unwrap().index;
        let mut by = Vec::new();
        for suffix in [".gz", ".lz4", ".zst"] {
            by.push((suffix, compressed_directory(&whole, "a.dir", suffix)));
        }
        // Each file of rows under the next of the three and none.
        let (_mixed_dir, mixed) = sandboxed_directory(&whole, "a.dir");
        std::fs::remove_file(mixed.join("toc.dat")).unwrap();
        std::fs::copy(by[0].1.1.join("toc.dat.gz"), mixed.join("toc.dat.gz")).unwrap();
        for (nth, entry) in rows(&plain).into_iter().enumerate() {
            let Some((suffix, (_, from))) = by.get(nth % 4) else { continue };
            let name = found(entry);
            std::fs::remove_file(mixed.join(name)).unwrap();
            let named = format!("{name}{suffix}");
            std::fs::copy(from.join(&named), mixed.join(&named)).unwrap();
        }
        let paths = by.iter().map(|(suffix, (_, path))| (*suffix, path.as_path()));
        for (suffix, path) in paths.chain([("mixed", mixed.as_path())]) {
            for (jobs, chunk) in [(1, 1 << 20), (4, 1 << 10)] {
                let at = format!("{flag_set}, {suffix}, {jobs} readers");
                std::fs::remove_file(colocated_path(path)).ok();
                let options = ReadOptions::default().with_chunk_size(chunk);
                let run =
                    parsed_at(path, jobs, options).await.unwrap_or_else(|e| panic!("{at}: {e}"));
                assert_eq!(run.index.unread().count(), 0, "{at}");
                held_to_twin(&run.index, &plain, &at);
                read += 1;
            }
            advised(path, &format!("{flag_set}, {suffix}")).await;
        }
    }
    assert_eq!(read, 16);
}

/// What is done to the file of a table to leave it not whole.
#[derive(Debug, Clone, Copy)]
enum Damage {
    Removed,
    Emptied,
    /// Ended before its `\.`, or under `--inserts` its two newlines.
    CutOnARow,
    CutInsideARow,
    /// Ended short of the newline after its `\.`, or of its second.
    CutOfANewline,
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
            Self::CutOfANewline if rows + 2 == bytes.len() => Some(bytes[..rows + 1].to_vec()),
            Self::CutOfANewline => Some(bytes[..rows + 2].to_vec()),
        }
    }
}

/// **A file of rows missing or short condemns its own table alone**, at any
/// number of readers: a parse reads and saves every other, then is refused by the
/// first that is not whole, naming its file, and refused so again over what it
/// saved.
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
            let damages = [
                Damage::Removed,
                Damage::Emptied,
                Damage::CutOnARow,
                Damage::CutInsideARow,
                Damage::CutOfANewline,
            ];
            let one = damages.map(|damage| (damage, 1, 1 << 20));
            for (damage, jobs, chunk) in one.into_iter().chain(damages.map(|d| (d, 4, 64))) {
                if !has_rows && matches!(damage, Damage::CutInsideARow) {
                    continue;
                }
                let at = format!("{flag_set}: {name}, {damage:?}, {jobs} readers");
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
                    let read = ReadOptions::default().with_chunk_size(chunk);
                    match parsed_at(&path, jobs, read).await.map(drop) {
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
    assert!(refusals > 80, "{refusals}");
}

/// **A block no scanner entered at a header is held to its first row's ending all
/// the same** (I91), its archive stating its header: by one reader and by four, a
/// row ending otherwise refused by its line, and a `\.` CR the file's end closes
/// taken for no end of a block of rows, so its file is cut short.
#[tokio::test]
async fn a_file_s_rows_are_held_to_one_ending_at_any_number_of_readers() {
    let fixture = directory_fixture(16, "edge_cases", "directory-uncompressed");
    let (_whole_dir, whole) = sandboxed_directory(&fixture, "a.dir");
    let tables = parsed(&whole).await.unwrap().index;
    std::fs::remove_file(colocated_path(&whole)).unwrap();
    let mut refused = 0;
    for (entry, block) in rows(&tables).into_iter().zip(tables.blocks()) {
        let name = found(entry);
        let rows = &std::fs::read(whole.join(name)).unwrap();
        let rows = &rows[..block.address.terminator_offset as usize];
        if rows.is_empty() {
            continue;
        }
        // Enough of them that four readers share the block.
        let bytes = rows.repeat(4096usize.div_ceil(rows.len()) + 1);
        let (end, count) = (bytes.len(), bytes.iter().filter(|&&b| b == b'\n').count() as u64);
        let last = bytes[..end - 1].iter().rposition(|&b| b == b'\n').unwrap() + 1;
        let odd = [&bytes[..end - 1], b"\r\n\\.\n\n\n"].concat();
        let cut = [&bytes[..], b"\\.\r"].concat();
        for (jobs, damaged) in [1, 4].into_iter().flat_map(|jobs| [(jobs, &odd), (jobs, &cut)]) {
            let (_dir, path) = sandboxed_directory(&whole, "a.dir");
            std::fs::write(path.join(name), damaged).unwrap();
            let read = ReadOptions::default().with_chunk_size(64);
            match parsed_at(&path, jobs, read).await.map(drop) {
                Err(Error::RowEndingRefused { line, line_offset, .. }) if *damaged == odd => {
                    assert_eq!((line, line_offset.offset()), (count, last as u64), "{name}");
                }
                Err(Error::ArchiveRefused(ArchiveRefusal::FileNotWhole { how, .. }))
                    if *damaged == cut =>
                {
                    assert_eq!(how, NotWhole::Short, "{name}");
                }
                other => panic!("{name}, {jobs} readers: {other:?}"),
            }
            refused += 1;
        }
    }
    assert!(refused >= 4, "{refused}");
}

/// **A compressed file not whole condemns its own table alone, as one under
/// none does**: cut on a row's end and compressed again, which its stream
/// cannot say (I121), its stream cut short, or emptied.
#[tokio::test]
async fn a_compressed_file_not_whole_condemns_its_own_table_alone() {
    let fixture = directory_fixture(16, "edge_cases", "directory-uncompressed");
    let (_whole_dir, whole) = decompressed_directory(&fixture, "a.dir");
    let tables = parsed(&whole).await.unwrap().index;
    std::fs::remove_file(colocated_path(&whole)).unwrap();
    let entries = rows(&tables);
    let mut refusals = 0;
    for suffix in [".gz", ".lz4", ".zst"] {
        for entry in &entries {
            let bare = found(entry);
            let name = format!("{bare}{suffix}");
            for damage in ["cut on a row and compressed", "its stream cut", "emptied"] {
                let at = format!("{name}, {damage}");
                let (_dir, path) = if damage == "cut on a row and compressed" {
                    let (_cut_dir, cut) = sandboxed_directory(&whole, "a.dir");
                    let bytes = std::fs::read(cut.join(bare)).unwrap();
                    std::fs::write(cut.join(bare), Damage::CutOnARow.of(&bytes).unwrap()).unwrap();
                    compressed_directory(&cut, "a.dir", suffix)
                } else {
                    let (dir, path) = compressed_directory(&whole, "a.dir", suffix);
                    let bytes = std::fs::read(path.join(&name)).unwrap();
                    let left = if damage == "emptied" { 0 } else { bytes.len() / 2 };
                    std::fs::write(path.join(&name), &bytes[..left]).unwrap();
                    (dir, path)
                };
                match parsed(&path).await.map(drop) {
                    Err(Error::ArchiveRefused(ArchiveRefusal::FileNotWhole {
                        entry: of,
                        file,
                        how,
                    })) => {
                        assert_eq!(
                            (&of, file.as_str(), how),
                            (&entry.name, &*name, NotWhole::Short)
                        );
                    }
                    other => panic!("{at}: not refused so: {other:?}"),
                }
                assert_eq!(saved(&path).await.blocks().count(), entries.len() - 1, "{at}");
                refusals += 1;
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
    for version in [16, pgdt_fixtures::NEWEST_VERSION] {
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
        let left = saved(&path).await;
        assert_eq!(left.blocks().count(), tables, "{version}");
        assert!(left.archive.as_ref().unwrap().cut().is_some(), "{version}");

        // Every file compressed by hand, the listing among them, and then one
        // object gone.
        for suffix in [".gz", ".lz4", ".zst"] {
            let (_dir, path) = compressed_directory(&whole, "a.dir", suffix);
            parsed(&path).await.unwrap_or_else(|e| panic!("{version}, {suffix}: {e}"));
            assert_eq!(saved(&path).await.blocks().count(), tables, "{version}");
            std::fs::remove_file(colocated_path(&path)).unwrap();
            std::fs::remove_file(path.join(format!("{object}{suffix}"))).unwrap();
            match parsed(&path).await.map(drop) {
                Err(Error::ArchiveRefused(ArchiveRefusal::FileNotWhole { how, .. })) => {
                    assert_eq!(how, NotWhole::ObjectMissing, "{version}, {suffix}");
                }
                other => panic!("{version}, {suffix}: not refused so: {other:?}"),
            }
        }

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
