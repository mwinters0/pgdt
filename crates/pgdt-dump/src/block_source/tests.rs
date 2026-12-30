//! An entry read, and what reading one holds announced, by how the entry itself
//! is compressed, whatever the archive's header or its other entries say. That
//! each entry reads as its plain twin is `pgdt-mapping`'s `tests/archive.rs`.

use pgdt_fixtures::archive_fixture;
use pgdt_io::{LocalFileSource, Recommendation};

use super::*;

/// v16's `edge_cases` archive of `flag_set`, and its map.
async fn opened(flag_set: &str) -> (OwnedSource, DumpIndex) {
    let path = archive_fixture(16, "edge_cases", flag_set).0;
    let file = OwnedSource::from(LocalFileSource::open(&path).unwrap());
    let index = crate::archive::open(&file).await.unwrap().unwrap();
    (file, index)
}

/// `index`'s archive, to be told otherwise.
fn archive(index: &mut DumpIndex) -> &mut Archive {
    Arc::make_mut(index.archive.as_mut().unwrap())
}

/// Every byte of each entry holding rows, through its block's own source.
async fn rows(file: &OwnedSource, index: &DumpIndex) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for block in index.unread() {
        let own = block_source(file, index.archive.as_deref(), &block.start).unwrap();
        out.push(own.read_at_most(0, 1 << 20).await.unwrap().to_vec());
    }
    out
}

/// What `file` is told a pass takes of an archive whose map is `index`.
async fn announced(file: &OwnedSource, index: &DumpIndex) -> u64 {
    file.dump().set_entry_charge(EntryCharge::default());
    announce_entry_charge(file, index).await;
    file.default_worker_memory(1 << 10, pgdt_io::RowWork::Replayed).unwrap().decoder()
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

/// **What a pass takes is the most any entry of rows asks**, sized by the
/// first of each codec, wherever among the others it is; nothing where none is
/// compressed, or no entry holds rows.
#[tokio::test]
async fn the_decode_announced_is_the_widest_of_the_entries() {
    for flag_set in ["custom-uncompressed", "custom-schema-only"] {
        let (file, index) = opened(flag_set).await;
        assert_eq!(announced(&file, &index).await, 0, "{flag_set}");
        // The framed bytes a chunk of rows is copied out of, where there are any.
        let beside = if flag_set == "custom-uncompressed" { 64 << 10 } else { 0 };
        let held = file.default_worker_memory(1 << 10, pgdt_io::RowWork::Replayed).unwrap();
        assert_eq!(held.bytes_per_worker(), (1 << 10) + beside, "{flag_set}");
    }
    let (file, mut index) = opened("custom").await;
    let least = |codec| CompressedEntry::least_charge(codec).decoder();
    let (gzip, lz4) = (least(EntryCodec::Gzip), least(EntryCodec::Lz4));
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
    let own = CompressedEntry::in_chunks(&file, start, name, EntryCodec::Zstd);
    let sized = own.charge(0).await.unwrap().decoder();
    assert_ne!(sized, CompressedEntry::least_charge(EntryCodec::Zstd).decoder());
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
    let file = OwnedSource::from(LocalFileSource::open(piped.path()).unwrap());
    let index = crate::archive::open(&file).await.unwrap().unwrap();
    assert!(index.archive.as_ref().unwrap().unplaced());
    assert_eq!(announced(&file, &index).await, sized);
}

/// **A directory's reader is charged its first pass**, sized by each codec's
/// first compressed file and by how long its longest is.
#[tokio::test]
async fn a_directory_announces_a_first_pass_over_its_files() {
    let path = pgdt_fixtures::directory_fixture(16, "edge_cases", "directory-zstd");
    let file = OwnedSource::from(pgdt_io::DirectorySource::open(&path).unwrap());
    let index = crate::archive::open(&file).await.unwrap().unwrap();
    let archive = index.archive.as_ref().unwrap();
    let first = archive.entries.iter().find(|entry| entry.name.table.is_some()).unwrap();
    let own = CompressedEntry::open(&file, found(first), Arc::clone(&first.name), EntryCodec::Zstd);
    let charge = own.unwrap().charge(0).await.unwrap();
    assert!(charge.decoder() > 0);
    assert_eq!(announced(&file, &index).await, charge.decoder());
    let first_pass = file.default_worker_memory(1 << 10, pgdt_io::RowWork::Replayed);
    file.dump().set_entry_charge(charge);
    assert_eq!(first_pass, file.default_worker_memory(1 << 10, pgdt_io::RowWork::Replayed));
}

/// **A directory's files are told with the charge**, each as long as it is
/// stored: a gzip archive's readers are recommended by its longest
/// (`docs/design/decisions.md`, "D336"), one where every one is short, and
/// a gathering run's a ceiling where it is not.
#[tokio::test]
async fn a_directory_is_recommended_by_its_longest_file() {
    let path = pgdt_fixtures::directory_fixture(16, "edge_cases", "directory");
    let (_dir, path) = pgdt_fixtures::sandboxed_directory(&path, "a.dir");
    let recommended = async || {
        let file = OwnedSource::from(pgdt_io::DirectorySource::open(&path).unwrap());
        let index = crate::archive::open(&file).await.unwrap().unwrap();
        announce_entry_charge(&file, &index).await;
        let archive = index.archive.clone().unwrap();
        let last = archive.entries.iter().rfind(|entry| entry.name.table.is_some()).unwrap();
        let last = path.join(found(last));
        let gathering = file.default_workers(pgdt_io::RowWork::Recorded);
        (file.default_workers(pgdt_io::RowWork::Passed), gathering, last)
    };
    let (short, gathering, last) = recommended().await;
    assert_eq!([short, gathering], [Recommendation::Workers(1); 2]);
    // Holes behind it: only its length is asked.
    std::fs::OpenOptions::new().write(true).open(last).unwrap().set_len(1 << 40).unwrap();
    let whole = LocalFileSource::open(path.join("toc.dat")).unwrap();
    let Recommendation::Ceiling(given) = whole.default_workers(pgdt_io::RowWork::Passed) else {
        panic!("a plain file")
    };
    let (long, gathering, _) = recommended().await;
    assert_eq!(gathering, Recommendation::Ceiling(given));
    let Recommendation::Workers(jobs) = long else { panic!("{long:?}") };
    assert!(jobs <= given && (jobs > 1 || given <= 2), "{jobs} of {given}");
}

/// **A custom archive's entries are told by the bytes between where one starts and the
/// next does**, the last by the file's end, and one not placed by all that is left of
/// the file past those that are: so one gathering its rows is recommended a ceiling
/// only where some entry is not short (`docs/design/decisions.md`, "D336").
#[tokio::test]
async fn a_custom_archive_is_recommended_by_its_longest_entry() {
    for flag_set in ["custom", "custom-lz4", "custom-zstd"] {
        let (file, index) = opened(flag_set).await;
        let codec = index.archive.as_ref().unwrap().entries.iter().find_map(entry_codec).unwrap();
        let size = file.extent().await.unwrap().exact().unwrap();
        let told = within_chunks(&file, &index, codec).await;
        assert!(told.len() > 1, "{flag_set}");
        let entries = &index.archive.as_ref().unwrap().entries;
        for (name, stored) in &told {
            let EntryData::At(start) = entries[name.place as usize].data else { panic!("placed") };
            // Read to its end, which is where the next one's data starts.
            let own = entry_source(&file, index.archive.as_ref().unwrap(), name, start).unwrap();
            own.source().read_at_most(0, 1 << 20).await.unwrap();
            assert_eq!(own.data_end().unwrap() - start, *stored, "{flag_set}: {name}");
        }

        let gathering = async |index: &DumpIndex| {
            let (file, _) = opened(flag_set).await;
            announce_entry_charge(&file, index).await;
            file.default_workers(pgdt_io::RowWork::Recorded)
        };
        assert_eq!(gathering(&index).await, Recommendation::Workers(1), "{flag_set}");
        // The first moved a megabyte ahead of the rest, as a long one would be.
        let (mut long, first) = (index.clone(), told[0].0.place as usize);
        for entry in &mut archive(&mut long).entries[first + 1..] {
            if let EntryData::At(start) = &mut entry.data {
                *start += 1 << 20;
            }
        }
        assert!(matches!(gathering(&long).await, Recommendation::Ceiling(_)), "{flag_set}");
        assert!(size < 1 << 20);
    }
}
