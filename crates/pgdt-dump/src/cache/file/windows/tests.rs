use std::path::{Path, PathBuf};

use pgdt_core::{Error, Unusable};
use pgdt_io::{
    BuiltOver, ByteRangeSource, CompressedFileSource, CompressionIndex, Extent, GzipIndex,
    WindowStore,
};
use pgdt_model::{DumpIndex, calendar_end};

use super::super::{
    CacheFile, CacheFileRef, CacheStatus, ContainerKind, read_cache_file, write_cache_file,
};
use super::*;
use crate::cache::identity::SourceIdentity;
use crate::cache::{CacheMode, Held};
use std::io::Write as _;

/// The spacing the tests index at: several checkpoints over the payload,
/// most inside the member, so most carry a window.
const SPACING: u64 = 16 * 1024;

/// A payload of many lines, compressed as one gzip member by `flate2`, in a
/// directory of its own: the file, its plaintext, and its index with every
/// window held in memory.
fn gzip_file() -> (tempfile::TempDir, PathBuf, Vec<u8>, GzipIndex) {
    let plaintext: Vec<u8> = (0..20_000u32)
        .flat_map(|i| format!("{i}\tvalue {}\n", i.wrapping_mul(7919) % 10_007).into_bytes())
        .collect();
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&plaintext).unwrap();
    let compressed = encoder.finish().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.gz");
    std::fs::write(&path, &compressed).unwrap();
    let index = pgdt_io::internal::gzip_indexed_in_memory(&compressed, SPACING);
    (dir, path, plaintext, index)
}

/// Every checkpoint's window in its stored form, through whichever provider
/// `index` carries.
fn stored_of(index: &CompressionIndex) -> Vec<Vec<u8>> {
    (0..index.window_count().unwrap()).map(|c| index.stored_window(c).unwrap()).collect()
}

/// Every checkpoint's window, read through whichever provider `index` carries.
fn windows_of(index: &GzipIndex) -> Vec<Vec<u8>> {
    (0..index.checkpoint_count())
        .map(|checkpoint| {
            let mut window = vec![0u8; index.window_len(checkpoint).unwrap()];
            index.read_window(checkpoint, &mut window).unwrap();
            window
        })
        .collect()
}

/// A cache of the compressed file at `dump` under `compression`, mapping nothing.
async fn cache_of(dump: &Path, compression: CompressionIndex) -> (CacheFile, Extent) {
    let source = CompressedFileSource::with_index(dump, compression.clone()).unwrap();
    let extent = source.extent().await.unwrap();
    let file = CacheFile {
        container_kind: ContainerKind::Plain,
        streams: StreamIndex::of_file(Some(compression)),
        identity: SourceIdentity::observe(source.dump()).await.unwrap(),
        extent,
        calendar_end: calendar_end(),
        index: DumpIndex::default(),
    };
    (file, extent)
}

/// Write `file` at `path` as a finished parse leaves it, and answer its bytes.
fn write(path: &Path, file: &CacheFile) -> Vec<u8> {
    let mut file = CacheFileRef {
        container_kind: file.container_kind,
        streams: StreamIndex::of_file(file.compression().cloned()),
        identity: file.identity.clone(),
        extent: file.extent,
        calendar_end: file.calendar_end,
        index: &file.index,
    };
    write_cache_file(path, &mut file, true).unwrap();
    std::fs::read(path).unwrap()
}

/// What follows the header in a cache's file holding the windows `stored`.
fn follows(bytes: &[u8], stored: &[Vec<u8>]) -> bool {
    bytes[HEADER_LEN as usize..].starts_with(&stored.concat())
}

/// **A gzip cache's file is each checkpoint's window as the index's provider
/// stored it, in checkpoint order, and then the head naming where each is**; it
/// reads back as the same index carrying a provider of its own, which reads
/// each window back out of the file. A file cut anywhere is unreadable — ours,
/// so overwritable — never an index whose windows are someone else's bytes.
#[tokio::test]
async fn a_gzip_cache_holds_each_window_ahead_of_its_head() {
    let (dir, dump, _, index) = gzip_file();
    let windows = windows_of(&index);
    assert!(windows.len() > 2, "{} checkpoints", windows.len());
    assert!(windows[0].is_empty() && windows[1..].iter().all(|w| !w.is_empty()));
    let stored = stored_of(&CompressionIndex::Gzip(index.clone()));
    assert!(stored[0].is_empty(), "an empty window is stored as nothing");
    assert!(stored.concat().len() * 2 < windows.concat().len(), "the windows are compressed");
    let (file, _) = cache_of(&dump, CompressionIndex::Gzip(index.clone())).await;
    let path = dir.path().join("dump.sql.gz.pgdt");
    let bytes = write(&path, &file);
    assert!(follows(&bytes, &stored), "the saved bytes");

    let Ok(Ok(read)) = read_cache_file(&path) else { panic!("the cache reads back") };
    let Some(CompressionIndex::Gzip(back)) = read.compression() else { panic!("a gzip index") };
    assert_eq!(back, &index);
    assert!(back.has_windows(), "a load attaches the file's provider");
    assert_eq!(windows_of(back), windows, "each window read back out of the file");
    drop(read);

    let windows_end = HEADER_LEN as usize + stored.concat().len();
    for (cut, at) in [
        ("inside its trailer", bytes.len() - 1),
        ("inside its head", windows_end + 9),
        ("inside its windows", windows_end - 9),
    ] {
        std::fs::write(&path, &bytes[..at]).unwrap();
        assert!(
            matches!(read_cache_file(&path), Ok(Err(CacheStatus::Unusable(Unusable::Unreadable)))),
            "a gzip cache cut {cut} is unreadable"
        );
    }

    // Beside an unfinished file, the journal still reads where its windows do not.
    let mut unfinished = CacheFileRef {
        container_kind: file.container_kind,
        streams: StreamIndex::of_file(Some(CompressionIndex::Gzip(index))),
        identity: file.identity.clone(),
        extent: file.extent,
        calendar_end: file.calendar_end,
        index: &file.index,
    };
    write_cache_file(&path, &mut unfinished, false).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes.len(), windows_end, "an unfinished file is its windows");
    assert!(matches!(read_cache_file(&path), Ok(Ok(_))));
    std::fs::write(&path, &bytes[..windows_end - 1]).unwrap();
    assert!(
        matches!(read_cache_file(&path), Ok(Err(CacheStatus::Unusable(Unusable::Unreadable)))),
        "a window past the file's end is a cache cut short"
    );
}

/// **A save of an index loaded from another cache's file writes the same
/// windows**, read through the loaded file's handle, which its removal leaves
/// on the bytes it was loaded from; and a source opened on the loaded index
/// reads the whole plaintext, every pallet inside the member begun from a window
/// that file holds.
#[tokio::test]
async fn a_cache_saved_over_itself_keeps_its_windows_and_reads_its_file() {
    let (dir, dump, plaintext, index) = gzip_file();
    let (file, extent) = cache_of(&dump, CompressionIndex::Gzip(index)).await;
    let path = dir.path().join("dump.sql.gz.pgdt");
    let stored = stored_of(file.compression().unwrap());
    write(&path, &file);

    for save in 0..2 {
        let Ok(Ok(loaded)) = read_cache_file(&path) else { panic!("the cache reads back") };
        assert!(follows(&write(&path, &loaded), &stored), "save {save} over the cache");
    }

    let Ok(Ok(loaded)) = read_cache_file(&path) else { panic!("the cache reads back") };
    std::fs::remove_file(&path).unwrap();
    let source =
        CompressedFileSource::with_index(&dump, loaded.compression().unwrap().clone()).unwrap();
    assert_eq!(extent, Extent::Exact(plaintext.len() as u64));
    let read = source.read_range(0, plaintext.len()).await.unwrap();
    assert_eq!(&read[..], &plaintext[..], "the plaintext, its windows read from a removed cache");
    source.complete_reads().await.unwrap();
}

/// **A window read failing names the cache**: a cache whose file is cut
/// down to its header after the load attached it fails the first decode needing a window,
/// and the error the read carried out of the provider is the cache's, its path
/// and what was being done to it, never a bare `io error:`.
#[tokio::test]
async fn a_failing_window_read_names_the_cache() {
    let (dir, dump, plaintext, index) = gzip_file();
    let (file, _) = cache_of(&dump, CompressionIndex::Gzip(index)).await;
    let path = dir.path().join("dump.sql.gz.pgdt");
    write(&path, &file);
    let Ok(Ok(loaded)) = read_cache_file(&path) else { panic!("the cache reads back") };
    std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(HEADER_LEN).unwrap();

    let source =
        CompressedFileSource::with_index(&dump, loaded.compression().unwrap().clone()).unwrap();
    let error = source.read_range(0, plaintext.len()).await.expect_err("no window to read");
    let Error::File { doing, path: named, .. } = &error else { panic!("not named: {error:?}") };
    assert_eq!((*doing, named.as_path()), ("read the cache at", path.as_path()));
}

/// **A window whose bytes are not those its CRC-32 was taken over is the
/// cache's damage**: the head whole, so the load attaches it,
/// one byte of a window inside the member flipped, and the decode needing it
/// refuses the cache as damaged, naming it, rather than resuming from the
/// window and naming the dump's check. **An open asked to replace an unusable
/// cache accepts this one**, which is why the refusal offers no scan
/// replacing it (`docs/design/decisions.md`, "D20").
#[tokio::test]
async fn a_damaged_window_refuses_the_cache() {
    let (dir, dump, plaintext, index) = gzip_file();
    let index = CompressionIndex::Gzip(index);
    let windows = stored_of(&index);
    let (file, _) = cache_of(&dump, index).await;
    let path = dir.path().join("dump.sql.gz.pgdt");
    let mut bytes = write(&path, &file);
    let last = windows.last().unwrap();
    let at = HEADER_LEN as usize + windows.concat().len() - last.len() / 2;
    bytes[at] ^= 0x01;
    std::fs::write(&path, &bytes).unwrap();

    let Ok(Ok(loaded)) = read_cache_file(&path) else { panic!("the head still holds") };
    let source =
        CompressedFileSource::with_index(&dump, loaded.compression().unwrap().clone()).unwrap();
    let error = source.read_range(0, plaintext.len()).await.expect_err("a damaged window");
    let Error::CacheWindowDamaged { path: named } = &error else {
        panic!("not the cache's damage: {error:?}")
    };
    assert_eq!(named, &path);

    let replacing = CacheMode::enabled(&path).with_overwrite_unusable(true);
    let opened = replacing.open(&pgdt_io::Origin::local(&dump)).await.unwrap();
    assert!(matches!(opened.cache, Held::Loaded(_)), "{:?}", opened.cache);
    let again = opened.source.read_range(0, plaintext.len()).await.expect_err("still damaged");
    assert!(matches!(again, Error::CacheWindowDamaged { .. }), "{again:?}");
}

/// **An lz4 cache holds its windows as a gzip one does**: each checkpoint's
/// window in checkpoint order, then the head, read back as the same
/// index — its frames counted — carrying the file's provider, over which
/// a source reads the whole plaintext.
#[tokio::test]
async fn an_lz4_cache_holds_each_window_ahead_of_its_head() {
    let plaintext: Vec<u8> = (0..60_000u32)
        .flat_map(|i| format!("{i}\tvalue {}\n", i.wrapping_mul(7919) % 10_007).into_bytes())
        .collect();
    let info = lz4_flex::frame::FrameInfo::new()
        .block_size(lz4_flex::frame::BlockSize::Max64KB)
        .block_mode(lz4_flex::frame::BlockMode::Linked);
    let mut encoder = lz4_flex::frame::FrameEncoder::with_frame_info(info, Vec::new());
    encoder.write_all(&plaintext).unwrap();
    let compressed = encoder.finish().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql.lz4");
    std::fs::write(&dump, &compressed).unwrap();
    let index =
        CompressionIndex::Lz4(pgdt_io::internal::lz4_indexed_in_memory(&compressed, 4 * SPACING));
    let count = index.window_count().unwrap();
    let stored = stored_of(&index);
    assert!(count > 2 && stored[1..].iter().all(|w| !w.is_empty()), "{count} checkpoints");
    let (file, _) = cache_of(&dump, index.clone()).await;
    let path = dir.path().join("dump.sql.lz4.pgdt");
    assert!(follows(&write(&path, &file), &stored), "the saved bytes");

    let Ok(Ok(read)) = read_cache_file(&path) else { panic!("the cache reads back") };
    let Some(back @ CompressionIndex::Lz4(lz4)) = read.compression() else {
        panic!("an lz4 index")
    };
    assert_eq!(back, &index);
    assert_eq!(lz4.frame_count(), 1);
    let source = CompressedFileSource::with_index(&dump, back.clone()).unwrap();
    let got = source.read_range(0, plaintext.len()).await.unwrap();
    assert!(got[..] == plaintext[..], "the plaintext, its windows read from the cache");
    source.complete_reads().await.unwrap();
}

/// **A zstd cache holds its windows as an lz4 one does**: each checkpoint's
/// entropy and history ahead of the head, read back as the same index
/// over which a source reads the whole plaintext.
#[tokio::test]
async fn a_zstd_cache_holds_each_window_ahead_of_its_head() {
    let plaintext: Vec<u8> = (0..60_000u32)
        .flat_map(|i| format!("{i}\tvalue {}\n", i.wrapping_mul(7919) % 10_007).into_bytes())
        .collect();
    let compressed = zstd::stream::encode_all(&plaintext[..], 3).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql.zst");
    std::fs::write(&dump, &compressed).unwrap();
    let spacing = 4 * SPACING;
    let index = pgdt_io::internal::zstd_indexed_in_memory(&compressed, spacing, spacing);
    let index = CompressionIndex::Zstd(index);
    let count = index.window_count().unwrap();
    let stored = stored_of(&index);
    assert!(count > 2 && stored[1..].iter().all(|w| !w.is_empty()), "{count} checkpoints");
    let (file, _) = cache_of(&dump, index.clone()).await;
    let path = dir.path().join("dump.sql.zst.pgdt");
    assert!(follows(&write(&path, &file), &stored), "the saved bytes");

    let Ok(Ok(read)) = read_cache_file(&path) else { panic!("the cache reads back") };
    let Some(back @ CompressionIndex::Zstd(zstd)) = read.compression() else {
        panic!("a zstd index")
    };
    assert_eq!(back, &index);
    assert_eq!(zstd.frame_count(), 1);
    let source = CompressedFileSource::with_index(&dump, back.clone()).unwrap();
    let got = source.read_range(0, plaintext.len()).await.unwrap();
    assert!(got[..] == plaintext[..], "the plaintext, its windows read from the cache");
    source.complete_reads().await.unwrap();
}

/// **A seekable zstd file's windows are its table's entries**, read through
/// the table `open` read the index from, saved as a pass's are, and read back
/// out of the cache, the table no longer held.
#[tokio::test]
async fn a_seekable_zstd_file_s_table_is_saved_as_its_windows() {
    let plaintext: Vec<u8> = (0..60_000u32)
        .flat_map(|i| format!("{i}\tvalue {}\n", i.wrapping_mul(7919) % 10_007).into_bytes())
        .collect();
    let (mut compressed, mut entries) = (Vec::new(), Vec::new());
    for frame in plaintext.chunks(64 * 1024) {
        let bytes = zstd::bulk::compress(frame, 3).unwrap();
        compressed.extend_from_slice(&bytes);
        entries.extend((bytes.len() as u32).to_le_bytes());
        entries.extend((frame.len() as u32).to_le_bytes());
    }
    let frames = (entries.len() / 8) as u32;
    compressed.extend(0x184D_2A5Eu32.to_le_bytes());
    compressed.extend((entries.len() as u32 + 9).to_le_bytes());
    compressed.extend(&entries);
    compressed.extend(frames.to_le_bytes());
    compressed.push(0);
    compressed.extend(0x8F92_EAB1u32.to_le_bytes());
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql.zst");
    std::fs::write(&dump, &compressed).unwrap();
    let origin = pgdt_io::Origin::local(&dump);
    let Ok(pgdt_io::Recognized::Source(source)) =
        pgdt_io::open(&origin, pgdt_io::KnownCompression::Unknown, &WindowStore::default()).await
    else {
        panic!("a seekable file opens");
    };
    let index = source.dump().compression_index().unwrap();
    let count = index.window_count().unwrap();
    let windows: Vec<Vec<u8>> = (0..count)
        .map(|c| {
            let mut window = vec![0u8; index.window_len(c).unwrap()];
            index.read_window(c, &mut window).unwrap();
            window
        })
        .collect();
    assert_eq!(windows.concat(), entries, "each pallet's window its entries");
    let (file, _) = cache_of(&dump, index.clone()).await;
    let path = dir.path().join("dump.sql.zst.pgdt");
    assert!(follows(&write(&path, &file), &stored_of(&index)), "the entries as windows");
    let Ok(Ok(read)) = read_cache_file(&path) else { panic!("the cache reads back") };
    let Some(back @ CompressionIndex::Zstd(zstd)) = read.compression() else {
        panic!("a zstd index")
    };
    assert_eq!(back, &index);
    assert_eq!(zstd.frame_count(), u64::from(frames));
    let source = CompressedFileSource::with_index(&dump, back.clone()).unwrap();
    let got = source.read_range(0, plaintext.len()).await.unwrap();
    assert!(got[..] == plaintext[..], "the plaintext, its windows read from the cache");
    source.complete_reads().await.unwrap();
}
