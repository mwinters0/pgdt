use std::path::Path;

use super::*;

/// **A first pass makes a file of its own where its cache is, or else where the
/// OS keeps temporary files**: the enabled cache's directory, the working directory
/// for a cache named with none, and the temp directory under a disabled
/// cache, which names no directory (`docs/design/decisions.md`, "D115").
#[test]
fn a_first_pass_s_own_file_is_made_beside_its_cache_or_in_the_temp_directory() {
    let beside = CacheMode::enabled("/srv/dumps/koji.sql.gz.pgdt");
    assert_eq!(beside.windows_dir(), Path::new("/srv/dumps"));
    assert_eq!(CacheMode::enabled("koji.sql.gz.pgdt").windows_dir(), Path::new("."));
    assert_eq!(CacheMode::DISABLED.windows_dir(), std::env::temp_dir());
}

/// Rows' text, 30 MiB read of which places a zstd first pass's window, and the
/// file of it compressed in a directory of its own.
fn zstd_dump() -> (tempfile::TempDir, std::path::PathBuf, Vec<u8>) {
    let plaintext: Vec<u8> = (0..2_000_000u32)
        .flat_map(|i| format!("{i}\tvalue {}\n", i.wrapping_mul(7919) % 10_007).into_bytes())
        .collect();
    assert!(plaintext.len() > READ + (1 << 20), "{} bytes", plaintext.len());
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql.zst");
    std::fs::write(&dump, zstd::stream::encode_all(&plaintext[..], 1).unwrap()).unwrap();
    (dir, dump, plaintext)
}

/// How much of [`zstd_dump`] places a window.
const READ: usize = 30 << 20;

/// **A first pass keeps its windows in the cache while its run may write it, and
/// in a file of its own otherwise** (`docs/design/decisions.md`, "D115"): its
/// first window takes the cache's lock and makes the file, which goes with a run
/// that saves nothing; where another run holds it, or this one's writer is gone,
/// the window is read back all the same and the cache's file is left alone.
#[tokio::test]
async fn a_first_pass_keeps_its_windows_in_a_cache_its_run_may_write() {
    let (dir, dump, plaintext) = zstd_dump();
    let origin = Origin::local(&dump);
    let path = dir.path().join("dump.sql.zst.pgdt");
    let mode = CacheMode::enabled(&path);
    let reads_back = |opened: &Opened| {
        let index = opened.source.dump().compression_index().unwrap();
        let last = index.window_count().unwrap() - 1;
        let mut window = vec![0u8; index.window_len(last).unwrap()];
        index.read_window(last, &mut window).unwrap();
        assert!(last > 0 && !window.is_empty());
    };
    let length = || std::fs::metadata(&path).map(|file| file.len()).ok();

    let opened = mode.open(&origin).await.unwrap();
    assert_eq!(length(), None, "an open places none");
    let read = opened.source.read_range(0, READ).await.unwrap();
    assert!(read[..] == plaintext[..READ]);
    reads_back(&opened);
    assert!(length().unwrap() > 1 << 10, "{:?}", length());
    let claiming = mode.clone().with_claim_at_open(true);
    assert!(claiming.open(&origin).await.is_err(), "the cache is this run's");
    drop(opened);
    assert_eq!(length(), None, "a run that saved nothing leaves nothing");

    let holder = claiming.open(&origin).await.unwrap();
    let forgoing = mode.open(&origin).await.unwrap();
    forgoing.source.read_range(0, READ).await.unwrap();
    reads_back(&forgoing);
    assert_eq!(length(), Some(0), "the holder's, which has written nothing");
    drop((holder, forgoing));
    let Opened { source, writer, .. } = mode.open(&origin).await.unwrap();
    drop(writer);
    source.read_range(0, READ).await.unwrap();
    assert_eq!(length(), None, "no writer, no cache");
}

/// **A damaged window an open resumes a first pass on is refused as the cache
/// is, and replaced where the mode may**: a zstd first pass read past one
/// checkpoint and saved, its last window's bytes then flipped, is read as the
/// open resumes the pass on it, so the refusal is an open's — the cache cut
/// short or damaged, never a decode of the dump — and
/// `--overwrite-unusable-cache` starts cold over it
/// (`docs/design/decisions.md`, "D20", "D114").
#[tokio::test]
async fn a_damaged_window_an_open_resumes_on_is_the_open_s_refusal() {
    let (dir, dump, _) = zstd_dump();
    let origin = Origin::local(&dump);
    let path = dir.path().join("dump.sql.zst.pgdt");
    let mode = CacheMode::enabled(&path);

    let opened = mode.open(&origin).await.unwrap();
    opened.source.read_range(0, READ).await.unwrap();
    let index = opened.source.dump().compression_index().unwrap();
    let windows = index.window_count().unwrap();
    let last = index.stored_window(windows - 1).unwrap().len();
    assert!(
        windows >= 2 && last > 0,
        "{windows} checkpoints, the last's window stored in {last} bytes"
    );
    let map = pgdt_model::DumpIndex::default();
    opened.writer.save(&opened.watch, &opened.source, &map).await.unwrap();
    let stored: usize = (0..windows).map(|c| index.stored_window(c).unwrap().len()).sum();
    drop((opened, index));
    assert!(matches!(mode.open(&origin).await.unwrap().cache, Held::Loaded(_)), "as saved");

    let mut bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes.len(), 21 + stored, "the windows the pass placed, once, and a header");
    let at = bytes.len() - last / 2;
    bytes[at] ^= 0x01;
    std::fs::write(&path, &bytes).unwrap();
    let refused = mode.open(&origin).await.map(|_| ()).expect_err("a damaged window");
    let pgdt_core::Error::CacheUnusable { path: named, unusable: Unusable::Unreadable } = &refused
    else {
        panic!("not the open's refusal: {refused:?}")
    };
    assert_eq!(named, &path);
    let replacing = mode.with_overwrite_unusable(true).open(&origin).await.unwrap();
    assert!(
        matches!(replacing.cache, Held::Replacing(Unusable::Unreadable)),
        "{:?}",
        replacing.cache
    );
}
