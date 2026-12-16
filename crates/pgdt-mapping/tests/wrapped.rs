//! **An archive of uncompressed entries inside a compression of the whole
//! file is read as the bare archive is** (`docs/design/decisions.md`,
//! "D316"): every tar, and each schema's `--format=custom` archive, its `INSERT`
//! twin among them, written again with its entries uncompressed, as written and as a pipe takes it, under gzip,
//! `.xz`, zstd and lz4, met by the scan rather than at the open, and each
//! table's rows its plain twin's; and one whose entries are compressed too
//! refused by name.

use std::path::{Path, PathBuf};

use pgdt_core::{ArchiveRefusal, Error};
use pgdt_dump::cache::{CacheMode, Held, colocated_path};
use pgdt_dump::{ReadOptions, ScanOptions, check_tiling, preamble_only};
use pgdt_fixtures::{
    EntryMethod, WHOLE_FILE_SUFFIXES, all_archives, all_tars, archive_fixture, arranged,
    compressed_as, recompressed_archive, sandboxed, unplaced_archive,
};
use pgdt_io::Origin;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{MapRun, map_file};
use pgdt_model::{ArchiveFormat, ArchiveMethod, DumpIndex, EntryData, PostgresInvalidValues};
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

/// The map an uncompressed archive's table of contents states, read at its
/// open with no cache.
async fn contents(path: &Path) -> DumpIndex {
    let opened = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
    opened.contents.unwrap_or_else(|| panic!("{}: no archive", path.display())).index
}

/// A preamble-only parse of `path`, its answer saved beside it.
async fn preamble_parsed(path: &Path) -> pgdt_core::Result<()> {
    let opened = CacheMode::enabled(colocated_path(path)).open(&Origin::local(path)).await?;
    preamble_only(opened, &ScanOptions::default()).await.map(drop)
}

/// The map the cache beside `path` holds.
async fn saved(path: &Path) -> DumpIndex {
    let mode = CacheMode::enabled(colocated_path(path));
    match mode.open(&Origin::local(path)).await.unwrap().cache {
        Held::Loaded(loaded) => loaded.index,
        other => panic!("{}: no cache: {other:?}", path.display()),
    }
}

/// `bytes` compressed whole under `suffix`'s, written to a file of its own.
fn wrapped(bytes: &[u8], suffix: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("a{suffix}"));
    std::fs::write(&path, compressed_as(bytes, suffix)).unwrap();
    (dir, path)
}

/// The plain twin's map, parsed.
async fn twin(path: &Path) -> DumpIndex {
    let (_dir, plain) = sandboxed(path, "plain.sql");
    parsed_at(&plain, 1, ReadOptions::default()).await.unwrap().index
}

/// Where each entry's data of the archive `bytes` starts, as it states.
async fn places(bytes: &[u8]) -> Vec<u64> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.dump");
    std::fs::write(&path, bytes).unwrap();
    let archive = contents(&path).await.archive.unwrap();
    let place = |entry: &pgdt_model::ArchiveEntry| match entry.data {
        EntryData::At(at) => Some(at),
        EntryData::None | EntryData::Unplaced | EntryData::Cut => None,
    };
    archive.entries.iter().filter_map(place).collect()
}

/// **`bytes`, an archive of `format`, under each whole-file compression**:
/// nothing of it read at the open, then parsed by `jobs` readers over chunks
/// of `chunk` — cold, or after a preamble-only parse saved the map its scan
/// met, every table listed and none read — each block's record its plain
/// twin's, its offsets from its entry's start, and the map saved the one the
/// parse built. How many blocks.
async fn held_to_twin(bytes: &[u8], format: ArchiveFormat, plain: &DumpIndex, at: &str) -> usize {
    let mut blocks = 0;
    for (nth, suffix) in WHOLE_FILE_SUFFIXES.into_iter().enumerate() {
        let (jobs, chunk) = [(1, 1 << 20), (4, 1 << 10)][nth % 2];
        let at = format!("{at}, under {suffix}, {jobs} readers");
        let (_dir, path) = wrapped(bytes, suffix);
        let opened = CacheMode::DISABLED.open(&Origin::local(&path)).await.unwrap();
        assert!(opened.contents.is_none(), "{at}: the open read the archive");
        if nth % 2 == 1 {
            preamble_parsed(&path).await.unwrap_or_else(|e| panic!("{at}: {e}"));
            let listed = saved(&path).await;
            assert_eq!(listed.archive.as_deref().map(|a| a.format), Some(format), "{at}");
            assert_eq!(listed.blocks().count(), 0, "{at}");
            assert_eq!(listed.unread().count(), plain.blocks().count(), "{at}");
        }
        let read = ReadOptions::default().with_chunk_size(chunk);
        let run = parsed_at(&path, jobs, read).await.unwrap_or_else(|e| panic!("{at}: {e}"));
        assert_eq!(run.interrupted, None, "{at}");
        assert_eq!(run.index.unread().count(), 0, "{at}");
        assert_eq!(check_tiling(&run.index.spans, run.index.scanned_through), [], "{at}");
        let archive = run.index.archive.as_deref().unwrap();
        assert!(!archive.unplaced() && archive.cut().is_none(), "{at}");
        assert_eq!(run.index.scanned_through, bytes.len() as u64, "{at}");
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
            blocks += 1;
        }
        let (mut saved, mut index) = (saved(&path).await, run.index);
        (saved.diagnostics, index.diagnostics) = (Vec::new(), Vec::new());
        assert!(saved == index, "{at}");
    }
    blocks
}

/// **Every tar reads under each whole-file compression as its plain twin
/// does.**
#[tokio::test]
async fn every_wrapped_tar_s_rows_are_its_plain_twin_s() {
    let mut blocks = 0;
    for (tar, _, twin) in all_tars() {
        let at = tar.display().to_string();
        let plain = self::twin(&twin).await;
        blocks +=
            held_to_twin(&std::fs::read(&tar).unwrap(), ArchiveFormat::Tar, &plain, &at).await;
    }
    assert!(blocks > 3000, "{blocks} blocks");
}

/// **Each schema's `--format=custom` archives of rows, written again with their
/// entries uncompressed, read under each whole-file compression as their plain twins
/// do**, stating their places and as a pipe takes them, stating none:
/// `pg_dump -Fc -Z0 | zstd`.
#[tokio::test]
async fn every_wrapped_uncompressed_archive_s_rows_are_its_plain_twin_s() {
    let mut blocks = 0;
    for (archive, _, twin) in all_archives() {
        let flag_set = archive.file_stem().unwrap().to_str().unwrap();
        if !["custom", "custom-inserts", "custom-uncompressed"].contains(&flag_set) {
            continue;
        }
        let bytes = std::fs::read(&archive).unwrap();
        let places = places(&bytes).await;
        let row =
            |rest: &[u8]| rest.iter().position(|b| *b == b'\n').map_or(rest.len(), |at| at + 1);
        let bare = recompressed_archive(&bytes, &places, EntryMethod::None, row);
        let piped = unplaced_archive(&bare, &self::places(&bare).await);
        let plain = self::twin(&twin).await;
        for (shape, bytes) in [("stating its places", bare), ("to a pipe", piped)] {
            let at = format!("{}, {shape}", archive.display());
            blocks += held_to_twin(&bytes, ArchiveFormat::Custom, &plain, &at).await;
        }
    }
    assert!(blocks > 1000, "{blocks} blocks");
}

/// **An archive whose entries holding data are compressed is refused inside a
/// compression of the whole file**, where the scan meets it and before any of
/// its rows is read, nothing saved: a reader would hold two decoders at once.
/// One whose entries hold none is read.
#[tokio::test]
async fn an_archive_compressed_twice_is_refused() {
    let compressed = archive_fixture(16, "edge_cases", "custom").0;
    let bytes = std::fs::read(&compressed).unwrap();
    for suffix in WHOLE_FILE_SUFFIXES {
        let (_dir, path) = wrapped(&bytes, suffix);
        match parsed_at(&path, 1, ReadOptions::default()).await.map(drop) {
            Err(Error::ArchiveRefused(ArchiveRefusal::Compressed)) => {}
            other => panic!("{suffix}: not refused so: {other:?}"),
        }
        match preamble_parsed(&path).await {
            Err(Error::ArchiveRefused(ArchiveRefusal::Compressed)) => {}
            other => panic!("{suffix}: not refused so: {other:?}"),
        }
        assert!(!colocated_path(&path).exists(), "{suffix}");
    }
    let schema_only = archive_fixture(16, "edge_cases", "custom-schema-only").0;
    let bytes = std::fs::read(&schema_only).unwrap();
    let (_dir, path) = wrapped(&bytes, ".gz");
    let run = parsed_at(&path, 1, ReadOptions::default()).await.unwrap();
    assert_eq!(run.index.archive.as_deref().map(|a| a.method), Some(ArchiveMethod::Gzip));
    assert_eq!(run.index.blocks().count(), 0);
}
