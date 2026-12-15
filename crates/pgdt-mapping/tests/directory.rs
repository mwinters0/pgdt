//! **A directory archive is the files `pg_restore` would read, and its identity
//! each file's** (`docs/design/decisions.md`, "D309", "D310"): a person's
//! changes to one made to a copy, opened with no cache and through one saved
//! before. What every generated one's map holds is `tests/archive.rs`'s.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use pgdt_core::{ArchiveRefusal, Error, Unusable};
use pgdt_dump::cache::{CacheMode, Held, Opened, StrictIdentity, colocated_path};
use pgdt_dump::{ReadOptions, check_tiling};
use pgdt_fixtures::{
    archive_fixture, arranged, directory_fixture, fixtures_root, sandboxed_directory,
};
use pgdt_io::{EntryCodec, Origin};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::{
    ArchiveEntry, ArchiveMethod, DiagnosticKind, DumpIndex, EntryData, PostgresInvalidValues,
};
use tokio_util::sync::CancellationToken;

/// A private copy of v16's `edge_cases` directory, its files uncompressed.
fn copy() -> (tempfile::TempDir, PathBuf) {
    sandboxed_directory(&directory_fixture(16, "edge_cases", "directory-uncompressed"), "a.dir")
}

fn caching(path: &Path) -> CacheMode {
    CacheMode::enabled(colocated_path(path))
}

async fn opened(path: &Path) -> pgdt_core::Result<Opened> {
    caching(path).open(&Origin::local(path)).await
}

/// The map `path`'s table of contents states, no cache beside it.
async fn contents(path: &Path) -> DumpIndex {
    opened(path).await.unwrap().contents.expect("no cache holds its map").index
}

/// Why `path` is refused as an archive.
async fn refused(path: &Path) -> ArchiveRefusal {
    match opened(path).await {
        Err(Error::ArchiveRefused(why)) => why,
        other => panic!("not refused as an archive: {other:?}"),
    }
}

/// `path` opened and its map saved beside it.
async fn saved(path: &Path) -> DumpIndex {
    let opened = opened(path).await.unwrap();
    let index = opened.contents.unwrap().index;
    opened.mode.save(&opened.watch, opened.source.as_ref(), &index).await.unwrap();
    index
}

/// The entries of `index` holding a table's rows.
fn rows(index: &DumpIndex) -> Vec<&ArchiveEntry> {
    let entries = index.archive.as_ref().unwrap().entries.iter();
    entries.filter(|entry| entry.name.table.is_some()).collect()
}

/// The name `entry`'s file was found under.
fn found(entry: &ArchiveEntry) -> Option<&str> {
    entry.file.as_ref().unwrap().found.as_deref()
}

/// **Each file is found under the name its entry states or that with a suffix,
/// the first there is, and is compressed as that says**, whatever the header
/// does (I118).
#[tokio::test]
async fn a_file_is_the_first_of_its_names_there_is() {
    let (_dir, path) = copy();
    let index = contents(&path).await;
    let names: Vec<String> =
        rows(&index).iter().map(|entry| found(entry).unwrap().to_owned()).collect();
    let [bare, gz, lz4, zst, ..] = &names[..] else { panic!("{names:?}") };
    let write = |name: &str, suffix: &str| {
        std::fs::write(path.join(format!("{name}{suffix}")), suffix).unwrap();
    };
    for (name, suffixes) in [
        (bare, &[".gz", ".lz4", ".zst"][..]),
        (gz, &[".gz", ".lz4", ".zst"]),
        (lz4, &[".lz4", ".zst"]),
        (zst, &[".zst"]),
    ] {
        suffixes.iter().for_each(|suffix| write(name, suffix));
        if name != bare {
            std::fs::remove_file(path.join(name)).unwrap();
        }
    }
    let index = contents(&path).await;
    assert_eq!(index.archive.as_ref().unwrap().method, ArchiveMethod::None);
    let read: Vec<_> =
        rows(&index).iter().map(|entry| (found(entry).unwrap(), entry.method.unwrap())).collect();
    assert_eq!(
        read[..4],
        [
            (bare.as_str(), ArchiveMethod::None),
            (format!("{gz}.gz").as_str(), ArchiveMethod::Gzip),
            (format!("{lz4}.lz4").as_str(), ArchiveMethod::Lz4),
            (format!("{zst}.zst").as_str(), ArchiveMethod::Zstd),
        ]
    );
    assert_eq!(check_tiling(&index.spans, index.scanned_through), []);
    // The finder itself, over a name in no directory.
    let source = opened(&path).await.unwrap().source;
    let looked = source.directory().unwrap().find(vec!["none".into(), gz.clone()]).await.unwrap();
    assert!(looked[0].is_none());
    assert_eq!(looked[1].as_ref().unwrap().codec, Some(EntryCodec::Gzip));
}

/// **A file missing leaves its own table cut and no other**, its block listed
/// where the file would have lain.
#[tokio::test]
async fn a_missing_file_condemns_its_own_entry() {
    let (_dir, path) = copy();
    let whole = contents(&path).await;
    for nth in 0..rows(&whole).len() {
        let (_dir, path) = copy();
        let name = found(rows(&whole)[nth]).unwrap();
        let size = std::fs::metadata(path.join(name)).unwrap().len();
        std::fs::remove_file(path.join(name)).unwrap();
        let index = contents(&path).await;
        for (at, (entry, before)) in rows(&index).into_iter().zip(rows(&whole)).enumerate() {
            if at == nth {
                assert_eq!((entry.data, entry.method, found(entry)), (EntryData::Cut, None, None));
                assert_eq!(entry.file.as_ref().unwrap().stated, name);
                continue;
            }
            let EntryData::At(start) = before.data else { panic!("{before:?}") };
            let expected = if at > nth { start - size } else { start };
            assert_eq!((entry.data, found(entry)), (EntryData::At(expected), found(before)));
        }
        assert_eq!(index.unread().count(), whole.unread().count());
        assert_eq!(index.scanned_through, whole.scanned_through - size);
        assert_eq!(check_tiling(&index.spans, index.scanned_through), []);
    }
}

/// **What is no directory archive this build reads is refused by what it is.**
#[tokio::test]
async fn a_directory_not_read_is_refused_by_what_it_is() {
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(refused(empty.path()).await, ArchiveRefusal::NoContents);

    let (_dir, path) = copy();
    let toc = path.join("toc.dat");
    let bytes = std::fs::read(&toc).unwrap();
    let alone = ArchiveRefusal::ContentsAlone { directory: Some(path.clone()) };
    assert_eq!(refused(&toc).await, alone);
    assert!(alone.to_string().contains(path.to_str().unwrap()), "{alone}");

    // A compressed one, which the bare name beside it answers for.
    std::fs::write(path.join("toc.dat.gz"), "x").unwrap();
    contents(&path).await;
    std::fs::remove_file(&toc).unwrap();
    assert_eq!(refused(&path).await, ArchiveRefusal::ContentsCompressed("toc.dat.gz".into()));

    // A custom archive's contents, and a dump's text.
    let custom = std::fs::read(archive_fixture(16, "edge_cases", "custom").0).unwrap();
    for (other, at) in [(&custom[..], 10), (b"--\n-- PostgreSQL database dump\n--\n", 0)] {
        std::fs::write(&toc, other).unwrap();
        let why = refused(&path).await;
        assert!(matches!(why, ArchiveRefusal::Damaged { offset, .. } if offset == at), "{why}");
    }
    std::fs::write(&toc, &bytes[..bytes.len() / 2]).unwrap();
    assert!(matches!(refused(&path).await, ArchiveRefusal::Damaged { .. }));

    // A name that is a path, and files that are not regular ones.
    std::fs::write(&toc, &bytes).unwrap();
    let index = contents(&path).await;
    let entry = rows(&index)[0];
    let name = found(entry).unwrap();
    let at = bytes.windows(name.len()).position(|w| w == name.as_bytes()).unwrap();
    let mut changed = bytes.clone();
    changed[at] = b'/';
    std::fs::write(&toc, changed).unwrap();
    let named = format!("/{}", &name[1..]);
    let dump_id = entry.name.dump_id;
    assert_eq!(refused(&path).await, ArchiveRefusal::FileName { dump_id, name: named });
    std::fs::write(&toc, &bytes).unwrap();
    let target = path.with_file_name("elsewhere.dat");
    std::fs::rename(path.join(name), &target).unwrap();
    std::os::unix::fs::symlink(&target, path.join(name)).unwrap();
    assert_eq!(refused(&path).await, ArchiveRefusal::NotRegular(name.into()));
    // A link leading nowhere is a name not there.
    std::fs::remove_file(&target).unwrap();
    assert_eq!(found(rows(&contents(&path).await)[0]), None);
}

/// Each member of the tar at `tar` as a file of `directory`.
fn extract(tar: &Path, directory: &Path) {
    let bytes = std::fs::read(tar).unwrap();
    let field = |header: &[u8]| {
        let end = header.iter().position(|b| *b == 0).unwrap_or(header.len());
        String::from_utf8(header[..end].to_vec()).unwrap()
    };
    let mut at = 0;
    while bytes[at] != 0 {
        let header = &bytes[at..at + 512];
        let size = usize::from_str_radix(field(&header[124..136]).trim(), 8).unwrap();
        let data = &bytes[at + 512..at + 512 + size];
        std::fs::write(directory.join(field(&header[..100])), data).unwrap();
        at += 512 + size.next_multiple_of(512);
    }
}

/// **A tar extracted is a directory archive**, at every major, its listings of
/// large objects found though from v17 its entries name a file that is no
/// member of it (I117).
#[tokio::test]
async fn an_extracted_tar_is_a_directory() {
    for version in pgdt_fixtures::VERSIONS {
        let dir = tempfile::tempdir().unwrap();
        extract(&fixtures_root().join(format!("{version}/objects/tar.tar")), dir.path());
        let index = contents(dir.path()).await;
        let own = contents(&directory_fixture(version, "objects", "directory")).await;
        let listings = |index: &DumpIndex| {
            let entries = index.archive.as_ref().unwrap().entries.iter();
            let listings = entries.filter(|entry| entry.name.kind == "BLOBS");
            let listings = listings.filter(|entry| entry.data != EntryData::None);
            listings.map(|entry| found(entry).map(str::to_owned)).collect::<Vec<_>>()
        };
        assert!(listings(&index).iter().all(Option::is_some), "{version}");
        assert_eq!(listings(&index), listings(&own), "{version}");
        assert!(rows(&index).iter().all(|entry| found(entry).is_some()), "{version}");
        let schema = |index: &DumpIndex| index.metadata.as_ref().unwrap().databases[0].clone();
        assert_eq!(schema(&index), schema(&own), "{version}");
    }
}

/// **The cache is beside the directory and is named for it**, however the
/// directory is spelled.
#[test]
fn the_cache_sits_beside_the_directory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("a.dir");
    std::fs::create_dir_all(path.join("sub")).unwrap();
    let beside = path.with_file_name("a.dir.pgdt");
    for spelled in ["a.dir", "a.dir/", "a.dir/.", "a.dir/sub/.."] {
        let spelled = path.parent().unwrap().join(spelled);
        assert_eq!(colocated_path(&spelled), beside, "{}", spelled.display());
    }
    assert_eq!(colocated_path(Path::new("a.dir/")), Path::new("a.dir.pgdt"));
    let here = std::env::current_dir().unwrap().canonicalize().unwrap();
    let name = format!("{}.pgdt", here.file_name().unwrap().to_str().unwrap());
    assert_eq!(colocated_path(Path::new(".")), here.with_file_name(name));
}

/// **A cache is refused once `toc.dat` or a table's file is another size, under
/// another name, missing or there where it was not**, naming the file; and is
/// read again unchanged where a large object's is.
#[tokio::test]
async fn a_cache_is_refused_by_the_file_that_changed() {
    type Change = fn(&Path, &str);
    let grow: Change = |path, name| {
        let mut bytes = std::fs::read(path.join(name)).unwrap();
        bytes.push(b'\n');
        std::fs::write(path.join(name), bytes).unwrap();
    };
    let remove: Change = |path, name| std::fs::remove_file(path.join(name)).unwrap();
    let rename: Change = |path, name| {
        std::fs::rename(path.join(name), path.join(format!("{name}.gz"))).unwrap();
    };
    for (change, says) in [
        (grow, "the stored size of its file `NAME` went from "),
        (remove, "its file `NAME` is not there"),
        (rename, "its file `NAME` is now read as `NAME.gz`"),
    ] {
        for nth in [None, Some(0), Some(3)] {
            let (_dir, path) = copy();
            let index = saved(&path).await;
            let held = opened(&path).await.unwrap();
            assert!(held.contents.is_none());
            let Held::Loaded(loaded) = held.cache else { panic!("{:?}", held.cache) };
            assert!(loaded.is_complete());
            assert_eq!(loaded.index, index);
            assert_eq!(held.source.extent().await.unwrap(), loaded.extent);

            let name = nth.map_or("toc.dat", |nth| found(rows(&index)[nth]).unwrap()).to_owned();
            change(&path, &name);
            let says = says.replace("NAME", &name);
            match (opened(&path).await, nth) {
                (Err(Error::CacheUnusable { unusable, .. }), _) => {
                    let Unusable::DirectoryChanged { found } = &unusable else {
                        panic!("{unusable:?}")
                    };
                    assert!(found.starts_with(&says), "{found}: {says}");
                    assert!(unusable.overwritable());
                }
                // No `toc.dat` there is no archive, whatever a cache says.
                (Err(Error::ArchiveRefused(_)), None) => {
                    assert!(!path.join("toc.dat").exists());
                    continue;
                }
                (other, _) => panic!("{says}: {other:?}"),
            }
            // Replaced where the mode may, over the directory as it is now.
            let mode = caching(&path).with_overwrite_unusable(true);
            if nth.is_some() {
                let replacing = mode.open(&Origin::local(&path)).await.unwrap();
                assert!(matches!(replacing.cache, Held::Replacing(_)), "{:?}", replacing.cache);
                let now = replacing.contents.unwrap();
                assert_ne!(now.index, index);
                replacing.watch.check(replacing.source.as_ref()).await.unwrap();
            }
        }
    }

    // One missing as the cache was saved, and since put back.
    let (_dir, path) = copy();
    let name = found(rows(&contents(&path).await)[1]).unwrap().to_owned();
    let away = path.with_file_name("away");
    std::fs::rename(path.join(&name), &away).unwrap();
    saved(&path).await;
    opened(&path).await.unwrap();
    std::fs::rename(&away, path.join(&name)).unwrap();
    let error = opened(&path).await.unwrap_err().to_string();
    assert!(error.contains(&format!("its file `{name}` was not there, and is")), "{error}");

    // A large object's file, and their listing, are in no identity.
    let source = directory_fixture(16, "objects", "directory");
    let (_dir, path) = sandboxed_directory(&source, "a.dir");
    let index = saved(&path).await;
    let files = std::fs::read_dir(&path).unwrap().map(|file| file.unwrap().path());
    let objects = files.filter(|file| file.file_name().unwrap().to_string_lossy().contains("blob"));
    for object in objects.collect::<Vec<_>>() {
        std::fs::write(object, "0 blob_0.dat\n").unwrap();
    }
    let Held::Loaded(loaded) = opened(&path).await.unwrap().cache else { panic!() };
    assert_eq!((&loaded.index, loaded.is_complete()), (&index, true));
}

/// `path`'s modification time set to `to`.
fn touch(path: &Path, to: SystemTime) {
    std::fs::File::options().write(true).open(path).unwrap().set_modified(to).unwrap();
}

/// **A modification time that moved is warned of and refuses nothing**, a
/// copied directory's being every one new, but where a caller binds it, the
/// refusal then naming the file.
#[tokio::test]
async fn a_moved_time_warns_and_refuses_only_where_it_binds() {
    let (_dir, path) = copy();
    let index = saved(&path).await;
    let warned = |opened: Opened| {
        let Held::Loaded(loaded) = opened.cache else { panic!("{:?}", opened.cache) };
        let moved = |kind: &DiagnosticKind| matches!(kind, DiagnosticKind::CacheMtimeChanged);
        loaded.index.diagnostics.iter().filter(|d| moved(d.kind())).count()
    };
    let strict = caching(&path).with_strict_identity(StrictIdentity::binding(true, true));
    let origin = Origin::local(&path);
    assert_eq!(warned(opened(&path).await.unwrap()), 0);
    assert_eq!(warned(strict.open(&origin).await.unwrap()), 0);

    let name = found(rows(&index)[2]).unwrap();
    touch(&path.join(name), SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000));
    assert_eq!(warned(opened(&path).await.unwrap()), 1);
    match strict.open(&origin).await {
        Err(Error::StrictIdentityUnmet { term: "time", unmet, .. }) => {
            assert!(unmet.contains(&format!("`{name}`")), "{unmet}");
        }
        other => panic!("{other:?}"),
    }
}

/// **During a run any file's change is an error naming it, its modification time
/// alone among them**, which nothing is saved past.
#[tokio::test]
async fn a_file_changing_under_a_run_stops_it() {
    let (_dir, path) = copy();
    let names: Vec<String> = {
        let index = contents(&path).await;
        let names = rows(&index).into_iter().map(|entry| found(entry).unwrap().to_owned());
        std::iter::once("toc.dat".to_owned()).chain(names).collect()
    };
    for name in names {
        let opened = opened(&path).await.unwrap();
        let (source, index) = (opened.source.as_ref(), opened.contents.unwrap().index);
        opened.watch.check(source).await.unwrap();
        touch(&path.join(&name), SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000));
        match opened.mode.save(&opened.watch, source, &index).await {
            Err(Error::SourceChangedWhileRead { differences }) => {
                assert!(differences.contains(&format!("`{name}`")), "{differences}");
            }
            other => panic!("{name}: {other:?}"),
        }
        assert!(!colocated_path(&path).exists(), "{name}");
    }
}

/// **A cache written for a file is refused for a directory under its name**, and
/// the other way round.
#[tokio::test]
async fn a_file_and_a_directory_are_not_each_other() {
    let (_dir, path) = copy();
    saved(&path).await;
    let away = path.with_file_name("away.dir");
    std::fs::rename(&path, &away).unwrap();
    std::fs::copy(archive_fixture(16, "edge_cases", "custom").0, &path).unwrap();
    assert!(matches!(opened(&path).await, Err(Error::CacheUnusable { .. })));
    std::fs::remove_file(colocated_path(&path)).unwrap();
    saved(&path).await;
    std::fs::remove_file(&path).unwrap();
    std::fs::rename(&away, &path).unwrap();
    match opened(&path).await {
        Err(Error::CacheUnusable { unusable: Unusable::DirectoryChanged { found }, .. }) => {
            assert!(found.contains("this one is a directory"), "{found}");
        }
        other => panic!("{other:?}"),
    }
}

/// **An embedder's own source opens through a cache as a path does.**
#[tokio::test]
async fn a_source_in_hand_opens_as_its_path_does() {
    let (_dir, path) = copy();
    let index = saved(&path).await;
    let source = || std::sync::Arc::new(pgdt_io::DirectorySource::open(&path).unwrap());
    let held = caching(&path).open_source(source()).await.unwrap();
    let Held::Loaded(loaded) = &held.cache else { panic!("{:?}", held.cache) };
    assert_eq!(loaded.index, index);
    held.watch.check(held.source.as_ref()).await.unwrap();

    let name = found(rows(&index)[0]).unwrap();
    std::fs::write(path.join(name), "\\.\n\n\n").unwrap();
    assert!(matches!(
        caching(&path).open_source(source()).await,
        Err(Error::CacheUnusable { unusable: Unusable::DirectoryChanged { .. }, .. })
    ));
    let replacing = caching(&path).with_overwrite_unusable(true);
    let replacing = replacing.open_source(source()).await.unwrap();
    assert!(matches!(replacing.cache, Held::Replacing(_)));
    replacing.watch.check(replacing.source.as_ref()).await.unwrap();
}

/// **A parse refuses a directory's rows by name and saves no block of them**,
/// nothing reading a file yet.
#[tokio::test]
async fn a_parse_refuses_a_directory_s_rows() {
    for (schema, flag_set) in [("edge_cases", "directory"), ("objects", "directory")] {
        let source = directory_fixture(18, schema, flag_set);
        let (_dir, path) = sandboxed_directory(&source, "a.dir");
        let (invalid, token) = (PostgresInvalidValues::Default, CancellationToken::new());
        let request = StatisticsRequest::default();
        let (opened_once, read) = (opened(&path).await.unwrap(), ReadOptions::default());
        match map_file(opened_once, read, &arranged(1), invalid, &request, &token).await {
            Err(Error::ArchiveRefused(ArchiveRefusal::DirectoryRows)) => {}
            other => panic!("{schema}: {:?}", other.map(drop)),
        }
        let after = opened(&path).await.unwrap();
        let index = after.contents.map_or_else(
            || match after.cache {
                Held::Loaded(loaded) => loaded.index,
                other => panic!("{other:?}"),
            },
            |contents| contents.index,
        );
        assert_eq!(index.blocks().count(), 0, "{schema}");
    }
}
