use std::path::{Path, PathBuf};

use pgdt_io::{ByteRangeSource, CompressedFileSource, Extent, GzipIndex};
use pgdt_model::{CACHE_FORMAT_VERSION, DumpIndex, calendar_end};

use super::super::{
    CACHE_MAGIC, CacheFile, CacheFileRef, CacheStatus, ContainerKind, read_cache_file,
    write_cache_file,
};
use super::*;
use crate::cache::identity::SourceIdentity;
use crate::cache::{CacheMode, Held};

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
        compression: Some(compression),
        identity: SourceIdentity::observe(&source).await.unwrap(),
        extent,
        calendar_end: calendar_end(),
        index: DumpIndex::default(),
    };
    (file, extent)
}

/// `encoded` as a save follows it: its CRC-32 after it.
fn checksummed(encoded: &[u8]) -> Vec<u8> {
    [encoded, &crc32fast::hash(encoded).to_le_bytes()[..]].concat()
}

/// The window section a save writes for the windows `stored`: each as it is
/// stored, then the table of their lengths and CRC-32s, checksummed itself.
fn section(stored: &[Vec<u8>]) -> Vec<u8> {
    let entry = |window: &Vec<u8>| {
        [(window.len() as u32).to_le_bytes(), crc32fast::hash(window).to_le_bytes()].concat()
    };
    let table: Vec<u8> = stored.iter().flat_map(entry).collect();
    [stored.concat(), checksummed(&table)].concat()
}

fn write(path: &Path, file: &CacheFile) {
    let file = CacheFileRef {
        container_kind: file.container_kind,
        compression: file.compression.clone(),
        identity: file.identity.clone(),
        extent: file.extent,
        calendar_end: file.calendar_end,
        index: &file.index,
    };
    write_cache_file(path, &file).unwrap();
}

/// **A gzip cache is the encoded file and its CRC-32, then each checkpoint's
/// window as the index's provider stored it, in checkpoint order, then the
/// table of them**; it reads
/// back as the same index carrying a provider of its own, which reads each
/// window back out of the section. A file cut inside the section, run on
/// past it, or damaged in its table, is unreadable — ours, so overwritable — never an index whose
/// windows are someone else's bytes.
#[tokio::test]
async fn a_gzip_cache_holds_each_window_after_the_encoded_file() {
    let (dir, dump, _, index) = gzip_file();
    let windows = windows_of(&index);
    assert!(windows.len() > 2, "{} checkpoints", windows.len());
    assert!(windows[0].is_empty() && windows[1..].iter().all(|w| !w.is_empty()));
    let stored = stored_of(&CompressionIndex::Gzip(index.clone()));
    assert!(stored[0].is_empty(), "an empty window is stored as nothing");
    assert!(stored.concat().len() * 2 < windows.concat().len(), "the windows are compressed");
    let (file, _) = cache_of(&dump, CompressionIndex::Gzip(index.clone())).await;
    let path = dir.path().join("dump.sql.gz.pgdt");
    write(&path, &file);

    let bytes = std::fs::read(&path).unwrap();
    let header = [&CACHE_MAGIC[..], &CACHE_FORMAT_VERSION.to_le_bytes()].concat();
    let header_len = header.len();
    let encoded = bincode::serde::encode_to_vec(&file, bincode::config::standard()).unwrap();
    assert_eq!(
        bytes,
        [header, checksummed(&encoded), section(&stored)].concat(),
        "the saved bytes"
    );

    let Ok(Ok(read)) = read_cache_file(&path) else { panic!("the cache reads back") };
    let Some(CompressionIndex::Gzip(back)) = &read.compression else { panic!("a gzip index") };
    assert_eq!(back, &index);
    assert!(back.has_windows(), "a load attaches the section's provider");
    assert_eq!(windows_of(back), windows, "each window read back out of the section");
    drop(read);

    let mut table = bytes.clone();
    *table.last_chunk_mut::<{ CRC_LEN + ENTRY_LEN }>().unwrap().first_mut().unwrap() ^= 1;
    let cut_at = header_len + encoded.len() + CRC_LEN + 1;
    for (cut, damaged) in [
        ("cut inside the section", &bytes[..bytes.len() - 1]),
        ("cut shorter than its table", &bytes[..cut_at]),
        ("run on past it", &[&bytes[..], b"x"].concat()[..]),
        ("damaged in its table", &table[..]),
    ] {
        std::fs::write(&path, damaged).unwrap();
        assert!(
            matches!(read_cache_file(&path), Ok(Err(CacheStatus::Unusable(Unusable::Unreadable)))),
            "a gzip cache {cut} is unreadable"
        );
    }
}

/// **A save of an index loaded from the cache it replaces writes the same
/// windows**, read through the loaded file's handle, which the rename over
/// its name leaves on the bytes it was loaded from; and a source opened on
/// the loaded index reads the whole plaintext, every unit inside the member
/// begun from a window the section holds.
#[tokio::test]
async fn a_cache_saved_over_itself_keeps_its_windows_and_reads_its_file() {
    let (dir, dump, plaintext, index) = gzip_file();
    let (file, extent) = cache_of(&dump, CompressionIndex::Gzip(index)).await;
    let path = dir.path().join("dump.sql.gz.pgdt");
    write(&path, &file);
    let first = std::fs::read(&path).unwrap();

    for save in 0..2 {
        let Ok(Ok(loaded)) = read_cache_file(&path) else { panic!("the cache reads back") };
        write(&path, &loaded);
        assert_eq!(std::fs::read(&path).unwrap(), first, "save {save} over the cache");
    }

    let Ok(Ok(loaded)) = read_cache_file(&path) else { panic!("the cache reads back") };
    std::fs::remove_file(&path).unwrap();
    let source = CompressedFileSource::with_index(&dump, loaded.compression.unwrap()).unwrap();
    assert_eq!(extent, Extent::Exact(plaintext.len() as u64));
    let read = source.read_range(0, plaintext.len()).await.unwrap();
    assert_eq!(&read[..], &plaintext[..], "the plaintext, its windows read from a removed cache");
    source.complete_reads().await.unwrap();
}

/// **A window read failing names the cache**: a cache whose section is cut
/// away after the load attached it fails the first decode needing a window,
/// and the error the read carried out of the provider is the cache's, its path
/// and what was being done to it, never a bare `io error:`.
#[tokio::test]
async fn a_failing_window_read_names_the_cache() {
    let (dir, dump, plaintext, index) = gzip_file();
    let (file, _) = cache_of(&dump, CompressionIndex::Gzip(index)).await;
    let path = dir.path().join("dump.sql.gz.pgdt");
    write(&path, &file);
    let Ok(Ok(loaded)) = read_cache_file(&path) else { panic!("the cache reads back") };
    let header = CACHE_MAGIC.len() + CACHE_FORMAT_VERSION.to_le_bytes().len();
    let encoded = bincode::serde::encode_to_vec(&file, bincode::config::standard()).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len((header + encoded.len() + 4) as u64)
        .unwrap();

    let source = CompressedFileSource::with_index(&dump, loaded.compression.unwrap()).unwrap();
    let error = source.read_range(0, plaintext.len()).await.expect_err("no window to read");
    let Error::File { doing, path: named, .. } = &error else { panic!("not named: {error:?}") };
    assert_eq!((*doing, named.as_path()), ("read the cache at", path.as_path()));
}

/// **A window whose bytes are not those its CRC-32 was taken over is the
/// cache's damage**: the section the right length, so the load attaches it,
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
    write(&path, &file);
    let mut bytes = std::fs::read(&path).unwrap();
    let last = windows.last().unwrap();
    let table = (windows.len() * ENTRY_LEN) + CRC_LEN;
    let at = bytes.len() - table - last.len() / 2;
    bytes[at] ^= 0x01;
    std::fs::write(&path, &bytes).unwrap();

    let Ok(Ok(loaded)) = read_cache_file(&path) else { panic!("the length still holds") };
    let source = CompressedFileSource::with_index(&dump, loaded.compression.unwrap()).unwrap();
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

/// **An lz4 cache holds its windows as a gzip one does**: the encoded file,
/// then each checkpoint's window in checkpoint order and their table, read back as the same
/// index — its frames counted — carrying the section's provider, over which
/// a source reads the whole plaintext; a section cut short is unreadable.
#[tokio::test]
async fn an_lz4_cache_holds_each_window_after_the_encoded_file() {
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
    write(&path, &file);

    let bytes = std::fs::read(&path).unwrap();
    let header = [&CACHE_MAGIC[..], &CACHE_FORMAT_VERSION.to_le_bytes()].concat();
    let encoded = bincode::serde::encode_to_vec(&file, bincode::config::standard()).unwrap();
    assert_eq!(
        bytes,
        [header, checksummed(&encoded), section(&stored)].concat(),
        "the saved bytes"
    );

    let Ok(Ok(read)) = read_cache_file(&path) else { panic!("the cache reads back") };
    let Some(back @ CompressionIndex::Lz4(lz4)) = &read.compression else { panic!("an lz4 index") };
    assert_eq!(back, &index);
    assert_eq!(lz4.frame_count(), 1);
    let source = CompressedFileSource::with_index(&dump, back.clone()).unwrap();
    let got = source.read_range(0, plaintext.len()).await.unwrap();
    assert!(got[..] == plaintext[..], "the plaintext, its windows read from the section");
    source.complete_reads().await.unwrap();
    drop((read, source));

    std::fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
    assert!(
        matches!(read_cache_file(&path), Ok(Err(CacheStatus::Unusable(Unusable::Unreadable)))),
        "an lz4 cache cut inside its section is unreadable"
    );
}

/// **A zstd cache holds its windows as an lz4 one does**: each checkpoint's
/// entropy and history after the encoded file, read back as the same index
/// over which a source reads the whole plaintext.
#[tokio::test]
async fn a_zstd_cache_holds_each_window_after_the_encoded_file() {
    let plaintext: Vec<u8> = (0..60_000u32)
        .flat_map(|i| format!("{i}\tvalue {}\n", i.wrapping_mul(7919) % 10_007).into_bytes())
        .collect();
    let compressed = zstd::stream::encode_all(&plaintext[..], 3).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql.zst");
    std::fs::write(&dump, &compressed).unwrap();
    let index =
        CompressionIndex::Zstd(pgdt_io::internal::zstd_indexed_in_memory(&compressed, 4 * SPACING));
    let count = index.window_count().unwrap();
    let stored = stored_of(&index);
    assert!(count > 2 && stored[1..].iter().all(|w| !w.is_empty()), "{count} checkpoints");
    let (file, _) = cache_of(&dump, index.clone()).await;
    let path = dir.path().join("dump.sql.zst.pgdt");
    write(&path, &file);

    let bytes = std::fs::read(&path).unwrap();
    let header = [&CACHE_MAGIC[..], &CACHE_FORMAT_VERSION.to_le_bytes()].concat();
    let encoded = bincode::serde::encode_to_vec(&file, bincode::config::standard()).unwrap();
    assert_eq!(
        bytes,
        [header, checksummed(&encoded), section(&stored)].concat(),
        "the saved bytes"
    );

    let Ok(Ok(read)) = read_cache_file(&path) else { panic!("the cache reads back") };
    let Some(back @ CompressionIndex::Zstd(zstd)) = &read.compression else {
        panic!("a zstd index")
    };
    assert_eq!(back, &index);
    assert_eq!(zstd.frame_count(), 1);
    let source = CompressedFileSource::with_index(&dump, back.clone()).unwrap();
    let got = source.read_range(0, plaintext.len()).await.unwrap();
    assert!(got[..] == plaintext[..], "the plaintext, its windows read from the section");
    source.complete_reads().await.unwrap();
}

/// **A seekable zstd file's windows are its table's entries**, read through
/// the table `open` read the index from, saved after the encoded file as a
/// pass's are, and read back out of the section, the table no longer held.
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
        pgdt_io::open(&origin, pgdt_io::KnownCompression::Unknown, dir.path()).await
    else {
        panic!("a seekable file opens");
    };
    let index = source.compression_index().unwrap();
    let count = index.window_count().unwrap();
    let windows: Vec<Vec<u8>> = (0..count)
        .map(|c| {
            let mut window = vec![0u8; index.window_len(c).unwrap()];
            index.read_window(c, &mut window).unwrap();
            window
        })
        .collect();
    assert_eq!(windows.concat(), entries, "each unit's window its entries");
    let (file, _) = cache_of(&dump, index.clone()).await;
    let path = dir.path().join("dump.sql.zst.pgdt");
    write(&path, &file);

    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.ends_with(&section(&stored_of(&index))), "the entries after the encoded file");
    let Ok(Ok(read)) = read_cache_file(&path) else { panic!("the cache reads back") };
    let Some(back @ CompressionIndex::Zstd(zstd)) = &read.compression else {
        panic!("a zstd index")
    };
    assert_eq!(back, &index);
    assert_eq!(zstd.frame_count(), u64::from(frames));
    let source = CompressedFileSource::with_index(&dump, back.clone()).unwrap();
    let got = source.read_range(0, plaintext.len()).await.unwrap();
    assert!(got[..] == plaintext[..], "the plaintext, its windows read from the section");
    source.complete_reads().await.unwrap();
}
