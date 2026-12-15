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
