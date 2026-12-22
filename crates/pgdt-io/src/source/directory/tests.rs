//! The source over a directory of a test's own files. What a generated
//! archive's files are found as is `pgdt-mapping`'s `tests/directory.rs`.

use super::*;
use crate::source::EntryCodec;

/// **The source reads `toc.dat` alone and spans what it was told is laid after
/// it**, a read past `toc.dat` ending there.
#[tokio::test]
async fn only_the_contents_are_read_and_the_files_laid_are_spanned() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(CONTENTS_FILE), "contents").unwrap();
    std::fs::write(dir.path().join("1.dat"), "rows").unwrap();
    let source = DirectorySource::open(dir.path()).unwrap();
    assert_eq!(source.extent().await.unwrap(), Extent::Exact(8));
    source.files.lay(vec!["1.dat".into()], 12);
    assert_eq!(source.extent().await.unwrap(), Extent::Exact(12));
    assert_eq!(&source.read_at_most(4, 100).await.unwrap()[..], b"ents");
    assert!(source.read_at_most(8, 4).await.unwrap().is_empty());
    let read = source.blocking_read().unwrap();
    assert_eq!(&read.read_at_most(4, 100).unwrap()[..], b"ents");
    assert!(source.read_range(8, 4).await.is_err());
}

/// **A compressed `toc.dat` is read decoded**, its length the plaintext's,
/// under each name it is found by; one that does not decode is refused by its
/// name.
#[tokio::test]
async fn a_compressed_table_of_contents_is_read_decoded() {
    use std::io::Write;
    let plain = b"contents".repeat(1000);
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(&plain).unwrap();
    let gzip = gzip.finish().unwrap();
    for (suffix, bytes) in [
        (".gz", gzip),
        (".lz4", crate::test_support::lz4_frame(&plain)),
        (".zst", crate::test_support::zstd_frame(&plain)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let name = format!("{CONTENTS_FILE}{suffix}");
        std::fs::write(dir.path().join(&name), &bytes).unwrap();
        let source = DirectorySource::open(dir.path()).unwrap();
        assert_eq!(source.files.contents_length(), plain.len() as u64, "{suffix}");
        assert_eq!(source.extent().await.unwrap(), Extent::Exact(plain.len() as u64));
        assert_eq!(&source.read_at_most(7992, 100).await.unwrap()[..], b"contents");
        assert!(source.read_range(7992, 100).await.is_err());
        let read = source.blocking_read().unwrap();
        assert_eq!(&read.read_range(8, 8).unwrap()[..], b"contents");

        std::fs::write(dir.path().join(&name), &bytes[..bytes.len() / 2]).unwrap();
        match DirectorySource::open(dir.path()).map(drop) {
            Err(pgdt_core::Error::ArchiveRefused(ArchiveRefusal::ContentsUndecodable {
                name: refused,
                ..
            })) => assert_eq!(refused, name),
            other => panic!("{suffix}: {other:?}"),
        }
    }
}

/// **Its files are `toc.dat` and those it was told to watch, found again at each
/// ask**, by the name looked for, and told anew they are the new ones alone.
#[tokio::test]
async fn the_files_watched_are_found_again_at_each_ask() {
    let dir = tempfile::tempdir().unwrap();
    for name in [CONTENTS_FILE, "1.dat", "2.dat.lz4"] {
        std::fs::write(dir.path().join(name), name).unwrap();
    }
    let source = DirectorySource::open(dir.path()).unwrap();
    let names = async || -> Vec<(String, Option<String>, Option<EntryCodec>)> {
        let files = source.files.identified().await.unwrap().into_iter();
        let file = |(stated, found): (String, Option<FoundFile>)| {
            let codec = found.as_ref().and_then(|found| found.codec);
            (stated, found.map(|found| found.name), codec)
        };
        files.map(file).collect()
    };
    let entry = |stated: &str, found: Option<&str>, codec| {
        (stated.to_owned(), found.map(str::to_owned), codec)
    };
    let contents = entry(CONTENTS_FILE, Some(CONTENTS_FILE), None);
    assert_eq!(names().await, std::slice::from_ref(&contents));
    source.files.lay(vec!["1.dat".into(), "2.dat".into()], 30);
    let two = entry("2.dat", Some("2.dat.lz4"), Some(EntryCodec::Lz4));
    assert_eq!(names().await, [contents.clone(), entry("1.dat", Some("1.dat"), None), two.clone()]);
    std::fs::remove_file(dir.path().join("1.dat")).unwrap();
    assert_eq!(names().await, [contents.clone(), entry("1.dat", None, None), two.clone()]);
    source.files.lay(vec!["2.dat".into()], 20);
    assert_eq!(names().await, [contents, two]);
}

/// **An entry's file is read from its own first byte**, advised as a plain
/// file is, and answers what the archive is by the archive: its readers
/// recommended one where the archive decodes an entry. Every method of the
/// trait is its own.
#[tokio::test]
async fn an_entry_s_file_reads_its_own_bytes_and_the_archive_answers_for_it() {
    fn declared<'t>(text: &'t str, opening: &str) -> Vec<&'t str> {
        let body = text.split_once(opening).unwrap().1.split_once("\n}\n").unwrap().0;
        let names = body.lines().filter_map(|line| line.strip_prefix("    fn "));
        let mut names: Vec<&str> =
            names.map(|rest| rest.split(['(', '<']).next().unwrap()).collect();
        names.sort_unstable();
        names
    }
    let methods = declared(include_str!("../../source.rs"), "pub trait ByteRangeSource");
    let answered = declared(include_str!("entry.rs"), "impl ByteRangeSource for EntryFileSource");
    assert_eq!(answered, methods);

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(CONTENTS_FILE), "contents").unwrap();
    std::fs::write(dir.path().join("1.dat"), "rows\n\\.\n\n\n").unwrap();
    let archive: Arc<dyn ByteRangeSource> = Arc::new(DirectorySource::open(dir.path()).unwrap());
    archive.directory().unwrap().lay(vec!["1.dat".into()], 18);
    let entry = EntryFileSource::open(Arc::clone(&archive), "1.dat", &Holdings::new()).unwrap();
    assert_eq!(entry.extent().await.unwrap(), Extent::Exact(10));
    assert_eq!(&entry.read_at_most(0, 4).await.unwrap()[..], b"rows");
    assert_eq!(entry.stored_size().await.unwrap(), 18);
    assert!(entry.directory().is_some());
    let anywhere = crate::PartitionBoundaries::Anywhere;
    let advice = entry.partitions(0..10, 1 << 10, crate::DEFAULT_MEMORY_BUDGET);
    assert_eq!(*advice.boundaries(), anywhere);
    assert!(matches!(entry.default_workers(), Recommendation::Ceiling(_)));
    entry.hint_entry_decode(1);
    assert_eq!(archive.default_workers(), Recommendation::Workers(1));
    assert!(EntryFileSource::open(archive, "2.dat", &Holdings::new()).is_err());
}
