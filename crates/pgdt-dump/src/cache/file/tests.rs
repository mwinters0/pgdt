use pgdt_model::DumpIndex;

use super::*;

/// Every name in `dir`, sorted.
fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// A kill mid-save leaves the previous cache whole. No test races a
/// signal (`docs/design/decisions.md`, "D73"), so the save is stopped at
/// the moment a kill would land — partway through its encoding — and what
/// it leaves on disk is read there: the previous cache, untouched, and the
/// partial file beside it. A save that fails removes that file, and one
/// that finishes replaces the cache with nothing left beside it.
#[test]
fn a_save_leaves_the_previous_cache_whole_until_it_renames() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.pgdt");
    std::fs::write(&path, b"the previous cache").unwrap();

    let failed = write_beside(&path, |writer, _| {
        writer.write_all(b"the first half of the next")?;
        writer.flush()?;
        assert_eq!(std::fs::read(&path).unwrap(), b"the previous cache");
        let names = listing(dir.path());
        assert_eq!(names.len(), 2, "the cache and the save's own file: {names:?}");
        let partial = names.iter().find(|name| *name != "dump.sql.pgdt").unwrap();
        assert!(
            partial.starts_with("dump.sql.pgdt.") && partial.ends_with(".tmp"),
            "the partial file is named for its cache: {partial}"
        );
        assert_eq!(std::fs::read(dir.path().join(partial)).unwrap(), b"the first half of the next");
        Err(Error::CacheDisabled { operation: "the save stops here" })
    });
    assert!(matches!(failed, Err(Error::CacheDisabled { .. })));
    assert_eq!(std::fs::read(&path).unwrap(), b"the previous cache");
    assert_eq!(listing(dir.path()), ["dump.sql.pgdt"]);

    write_beside(&path, |writer, _| {
        writer.write_all(b"the next cache")?;
        assert_eq!(std::fs::read(&path).unwrap(), b"the previous cache");
        Ok(())
    })
    .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"the next cache");
    assert_eq!(listing(dir.path()), ["dump.sql.pgdt"]);
}

/// **An encoding that decodes but is not the one its CRC-32 was taken over
/// is unreadable**: a plain cache whose encoded file is replaced by another
/// file's encoding of the same length, its CRC-32 kept, decodes whole, and is
/// refused as damaged rather than read as the other file's map; the CRC-32
/// itself cut short is refused alike (`docs/design/decisions.md`, "D20").
#[tokio::test]
async fn an_encoding_its_checksum_was_not_taken_over_is_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql");
    std::fs::write(&dump, b"-- a dump\n").unwrap();
    let source = pgdt_io::LocalFileSource::open(&dump).unwrap();
    let file = CacheFile {
        container_kind: ContainerKind::Plain,
        compression: None,
        identity: SourceIdentity::observe(&source).await.unwrap(),
        extent: Extent::Exact(10),
        calendar_end: calendar_end(),
        index: DumpIndex::default(),
    };
    let other = CacheFile { extent: Extent::Exact(11), ..file.clone() };
    let path = dir.path().join("dump.sql.pgdt");
    let saved = CacheFileRef {
        container_kind: file.container_kind,
        compression: None,
        identity: file.identity.clone(),
        extent: file.extent,
        calendar_end: file.calendar_end,
        index: &file.index,
    };
    write_cache_file(&path, &saved).unwrap();
    assert!(matches!(read_cache_file(&path), Ok(Ok(_))), "the cache as saved reads");

    let bytes = std::fs::read(&path).unwrap();
    let header = CACHE_MAGIC.len() + CACHE_FORMAT_VERSION.to_le_bytes().len();
    let encoded = bincode::serde::encode_to_vec(&file, bincode::config::standard()).unwrap();
    let swapped = bincode::serde::encode_to_vec(&other, bincode::config::standard()).unwrap();
    assert_eq!((encoded.len(), bytes.len()), (swapped.len(), header + encoded.len() + 4));
    assert_ne!(encoded, swapped);
    for (what, damaged) in [
        (
            "another encoding",
            [&bytes[..header], &swapped[..], &bytes[header + encoded.len()..]].concat(),
        ),
        ("its CRC-32 cut short", bytes[..bytes.len() - 1].to_vec()),
    ] {
        std::fs::write(&path, &damaged).unwrap();
        assert!(
            matches!(read_cache_file(&path), Ok(Err(CacheStatus::Unusable(Unusable::Unreadable)))),
            "{what} is unreadable"
        );
    }
}
