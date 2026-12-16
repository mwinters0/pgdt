use std::path::Path;

use super::*;

/// **A first pass spills where its cache is, or else where the OS keeps
/// temporary files**: the enabled cache's directory, the working directory
/// for a cache named with none, and the temp directory under a disabled
/// cache, which names no directory (`docs/design/decisions.md`, "D115").
#[test]
fn a_first_pass_spills_beside_its_cache_or_in_the_temp_directory() {
    let beside = CacheMode::enabled("/srv/dumps/koji.sql.gz.pgdt");
    assert_eq!(beside.spill_dir(), Path::new("/srv/dumps"));
    assert_eq!(CacheMode::enabled("koji.sql.gz.pgdt").spill_dir(), Path::new("."));
    assert_eq!(CacheMode::DISABLED.spill_dir(), std::env::temp_dir());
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
    let plaintext: Vec<u8> = (0..2_000_000u32)
        .flat_map(|i| format!("{i}\tvalue {}\n", i.wrapping_mul(7919) % 10_007).into_bytes())
        .collect();
    let compressed = zstd::stream::encode_all(&plaintext[..], 1).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql.zst");
    std::fs::write(&dump, &compressed).unwrap();
    let origin = Origin::local(&dump);
    let path = dir.path().join("dump.sql.zst.pgdt");
    let mode = CacheMode::enabled(&path);

    let opened = mode.open(&origin).await.unwrap();
    let read = 30 << 20;
    assert!(plaintext.len() > read + (1 << 20), "{} bytes", plaintext.len());
    opened.source.read_range(0, read).await.unwrap();
    let index = opened.source.compression_index().unwrap();
    let windows = index.window_count().unwrap();
    let last = index.stored_window(windows - 1).unwrap().len();
    assert!(
        windows >= 2 && last > 0,
        "{windows} checkpoints, the last's window stored in {last} bytes"
    );
    crate::cache::store::save(&path, opened.source.as_ref(), &pgdt_model::DumpIndex::default())
        .await
        .unwrap();
    drop((opened, index));
    assert!(matches!(mode.open(&origin).await.unwrap().cache, Held::Loaded(_)), "as saved");

    let mut bytes = std::fs::read(&path).unwrap();
    let at = bytes.len() - (windows * 8 + 4) - last / 2;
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
