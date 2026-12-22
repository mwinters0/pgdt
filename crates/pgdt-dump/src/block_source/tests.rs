//! An entry read, and what reading one holds announced, by how the entry itself
//! is compressed, whatever the archive's header or its other entries say. That
//! each entry reads as its plain twin is `pgdt-mapping`'s `tests/archive.rs`.

use pgdt_fixtures::archive_fixture;
use pgdt_io::LocalFileSource;

use super::*;

/// v16's `edge_cases` archive of `flag_set`, and its map.
async fn opened(flag_set: &str) -> (Arc<dyn ByteRangeSource>, DumpIndex) {
    let path = archive_fixture(16, "edge_cases", flag_set).0;
    let file: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(&path).unwrap());
    let index = crate::archive::open(file.as_ref()).await.unwrap().unwrap();
    (file, index)
}

/// `index`'s archive, to be told otherwise.
fn archive(index: &mut DumpIndex) -> &mut Archive {
    Arc::make_mut(index.archive.as_mut().unwrap())
}

/// Every byte of each entry holding rows, through its block's own source.
async fn rows(file: &Arc<dyn ByteRangeSource>, index: &DumpIndex) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for block in index.unread() {
        let own =
            block_source(file, &Holdings::new(), index.archive.as_deref(), &block.start).unwrap();
        out.push(own.read_at_most(0, 1 << 20).await.unwrap().to_vec());
    }
    out
}

/// What `file` is told a decode takes of an archive whose map is `index`.
async fn announced(file: &Arc<dyn ByteRangeSource>, index: &DumpIndex) -> u64 {
    file.hint_entry_decode(0);
    announce_entry_decode(file, &Holdings::new(), index).await;
    file.default_worker_memory(1 << 10).unwrap().decoder()
}

/// **The header's method decodes nothing**: an archive stating another reads
/// the same rows.
#[tokio::test]
async fn an_entry_is_decoded_by_its_own_method() {
    for flag_set in ["custom", "custom-lz4", "custom-zstd", "custom-uncompressed"] {
        let (file, mut index) = opened(flag_set).await;
        let expected = rows(&file, &index).await;
        assert!(expected.iter().any(|rows| !rows.is_empty()), "{flag_set}");
        let stated = archive(&mut index).method;
        for method in [ArchiveMethod::None, ArchiveMethod::Gzip, ArchiveMethod::Zstd] {
            archive(&mut index).method = method;
            assert!(rows(&file, &index).await == expected, "{flag_set}: {stated} as {method}");
        }
    }
}

/// **What a decode takes is the most any entry of rows asks**, sized by the
/// first of each codec, wherever among the others it is; nothing where none is
/// compressed, or no entry holds rows.
#[tokio::test]
async fn the_decode_announced_is_the_widest_of_the_entries() {
    for flag_set in ["custom-uncompressed", "custom-schema-only"] {
        let (file, index) = opened(flag_set).await;
        assert_eq!(announced(&file, &index).await, 0, "{flag_set}");
    }
    let (file, mut index) = opened("custom").await;
    let least = |codec| EntrySource::decode_bytes(codec, None);
    let (gzip, lz4) = (least(EntryCodec::Gzip).await, least(EntryCodec::Lz4).await);
    assert_ne!(gzip, lz4);
    assert_eq!(announced(&file, &index).await, gzip);

    let holds_rows = |entry: &ArchiveEntry| entry.name.table.is_some();
    let held = archive(&mut index).entries.iter().filter(|entry| holds_rows(entry)).count();
    assert!(held > 2);
    for at in 0..held {
        let mut mixed = index.clone();
        let mut entries = archive(&mut mixed).entries.iter_mut().filter(|entry| holds_rows(entry));
        entries.nth(at).unwrap().method = Some(ArchiveMethod::Lz4);
        assert_eq!(announced(&file, &mixed).await, gzip.max(lz4), "entry {at} lz4");
    }
    for entry in &mut archive(&mut index).entries {
        entry.method = entry.method.map(|_| ArchiveMethod::None);
    }
    assert_eq!(announced(&file, &index).await, 0);
}

/// **An archive stating no place is sized by the entry its unread stretch opens
/// with**, as the one stating them is by its first.
#[tokio::test]
async fn an_unplaced_archive_announces_what_a_placed_one_does() {
    let (file, index) = opened("custom-zstd").await;
    let first = index.unread().next().unwrap();
    let name = first.start.entry.clone().unwrap();
    let EntryData::At(start) = index.archive.as_ref().unwrap().entries[name.place as usize].data
    else {
        panic!("an archive written to a file states its places")
    };
    let stream = EntrySource::new(Arc::clone(&file), start, name, None, &Holdings::new());
    let sized = EntrySource::decode_bytes(EntryCodec::Zstd, Some(&stream)).await;
    assert_ne!(sized, EntrySource::decode_bytes(EntryCodec::Zstd, None).await);
    assert_eq!(announced(&file, &index).await, sized);

    let path = archive_fixture(16, "edge_cases", "custom-zstd").0;
    let places = index.archive.as_ref().unwrap().entries.iter().filter_map(|e| match e.data {
        EntryData::At(at) => Some(at),
        EntryData::None | EntryData::Unplaced | EntryData::Cut => None,
    });
    let places: Vec<u64> = places.collect();
    let bytes = pgdt_fixtures::unplaced_archive(&std::fs::read(path).unwrap(), &places);
    let piped = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(piped.path(), bytes).unwrap();
    let file: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(piped.path()).unwrap());
    let index = crate::archive::open(file.as_ref()).await.unwrap().unwrap();
    assert!(index.archive.as_ref().unwrap().unplaced());
    assert_eq!(announced(&file, &index).await, sized);
}

/// **A directory's decode is sized by its first compressed file's own head**,
/// as an archive's is by its first entry's, read from the file's first byte.
#[tokio::test]
async fn a_directory_announces_its_first_file_s_decode() {
    let path = pgdt_fixtures::directory_fixture(16, "edge_cases", "directory-zstd");
    let file: Arc<dyn ByteRangeSource> = Arc::new(pgdt_io::DirectorySource::open(&path).unwrap());
    let index = crate::archive::open(file.as_ref()).await.unwrap().unwrap();
    let first = index.archive.as_ref().unwrap().entries.iter().find(|e| e.name.table.is_some());
    let found = first.unwrap().file.as_ref().unwrap().found.clone().unwrap();
    let own = EntryFileSource::open(Arc::clone(&file), &found, &Holdings::new()).unwrap();
    let sized = EntrySource::decode_bytes(EntryCodec::Zstd, Some(&own)).await;
    assert_ne!(sized, EntrySource::decode_bytes(EntryCodec::Zstd, None).await);
    assert_eq!(announced(&file, &index).await, sized);
}
