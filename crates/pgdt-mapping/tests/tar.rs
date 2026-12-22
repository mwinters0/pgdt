//! **A `--format=tar` archive's members read as its plain twin's blocks**
//! (`docs/design/decisions.md`, "D314"): each found by the hop from where the
//! last ended and read as the file's bytes, by as many readers as a plain
//! block; one made again of its members, without `restore.sql` or its closing
//! zeros, read alike; one cut short read as far as it is whole; and any other
//! tar refused by name. What a person does to an archive is done to a copy.

use std::path::Path;
use std::sync::Arc;

use pgdt_core::{ArchiveRefusal, EntryName, Error};
use pgdt_dump::cache::{CacheMode, Held, colocated_path};
use pgdt_dump::internal::block_source;
use pgdt_dump::{ReadOptions, check_tiling};
use pgdt_fixtures::{all_tars, arranged, sandboxed, tar_fixture, tar_members, tar_of};
use pgdt_io::{Origin, PartitionBoundaries, Recommendation};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{MapRun, map_file};
use pgdt_model::{ArchiveFormat, DumpIndex, EntryData, PostgresInvalidValues};
use tokio_util::sync::CancellationToken;

/// A parse of `path`, `jobs` readers allowed, each reading as `read` says,
/// its map saved beside it.
async fn parsed_at(path: &Path, jobs: usize, read: ReadOptions) -> pgdt_core::Result<MapRun> {
    let origin = Origin::local(path);
    let opened = CacheMode::enabled(colocated_path(path)).open(&origin).await?;
    let (invalid, token) = (PostgresInvalidValues::Default, CancellationToken::new());
    let request = StatisticsRequest::default();
    map_file(opened, read, &arranged(jobs), invalid, &request, &token).await
}

async fn parsed(path: &Path) -> pgdt_core::Result<MapRun> {
    parsed_at(path, 1, ReadOptions::default()).await
}

/// The map the cache beside `path` holds.
async fn saved(path: &Path) -> DumpIndex {
    let mode = CacheMode::enabled(colocated_path(path));
    match mode.open(&Origin::local(path)).await.unwrap().cache {
        Held::Loaded(loaded) => loaded.index,
        other => panic!("{}: no cache: {other:?}", path.display()),
    }
}

/// The map `path`'s table of contents states, or why it is refused.
async fn contents(path: &Path) -> pgdt_core::Result<DumpIndex> {
    let opened = CacheMode::DISABLED.open(&Origin::local(path)).await?;
    Ok(opened.contents.expect("an archive").index)
}

/// `bytes` written to a file of its own.
fn written(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.tar");
    std::fs::write(&path, bytes).unwrap();
    (dir, path)
}

/// The blocks of `read` against those of `plain`, its plain twin's, each
/// counted from its member's first byte; how many.
fn held_to_twin(read: &DumpIndex, plain: &DumpIndex, at: &str) -> usize {
    assert_eq!(read.blocks().count(), plain.blocks().count(), "{at}");
    for (read, plain) in read.blocks().zip(plain.blocks()) {
        let at = format!("{at}: {}", read.header.qualified_name());
        assert_eq!(read.syntax, plain.syntax, "{at}");
        assert_eq!(read.header, plain.header, "{at}");
        assert_eq!(read.partition_root, plain.partition_root, "{at}");
        assert_eq!(read.record, plain.record, "{at}");
        let (own, theirs) = (&read.address, &plain.address);
        assert_eq!((own.header_offset, own.data_offset), (0, 0), "{at}");
        let past = |offset: u64| offset - theirs.data_offset;
        assert_eq!(own.terminator_offset, past(theirs.terminator_offset), "{at}");
        assert_eq!(own.end_offset, past(theirs.end_offset), "{at}");
    }
    read.blocks().count()
}

/// **Every table of every tar reads as its plain twin's**, as `pg_dump` wrote
/// it and made again of its members without `restore.sql` and its zeros, by
/// one reader and by four over small chunks. A tar states no place, and a
/// parse leaves none to find; its member is advised as the file is, and the
/// archive's readers recommended as a plain dump's.
#[tokio::test]
async fn every_tar_s_rows_are_its_plain_twin_s() {
    let mut blocks = 0;
    for (tar, _, twin) in all_tars() {
        let bytes = std::fs::read(&tar).unwrap();
        let members = tar_members(&bytes);
        let bare: Vec<_> = members.into_iter().filter(|(name, _)| name != "restore.sql").collect();
        let (_plain_dir, plain) = sandboxed(&twin, "plain.sql");
        let plain = parsed(&plain).await.unwrap().index;
        for (shape, bytes) in [("as written", bytes), ("made again", tar_of(&bare, false))] {
            let (_dir, path) = written(&bytes);
            let opened = contents(&path).await.unwrap();
            let archive = opened.archive.as_deref().unwrap();
            assert_eq!(archive.format, ArchiveFormat::Tar);
            let held = archive.entries.iter().any(|entry| entry.data != EntryData::None);
            assert_eq!(archive.unplaced(), held, "{}", tar.display());
            advised(&path, &opened).await;
            for (jobs, chunk) in [(1, 1 << 20), (4, 1 << 10)] {
                let at = format!("{}, {shape}, {jobs} readers", tar.display());
                std::fs::remove_file(colocated_path(&path)).ok();
                let read = ReadOptions::default().with_chunk_size(chunk);
                let run =
                    parsed_at(&path, jobs, read).await.unwrap_or_else(|e| panic!("{at}: {e}"));
                assert_eq!(run.interrupted, None, "{at}");
                assert_eq!(run.index.unread().count(), 0, "{at}");
                assert_eq!(check_tiling(&run.index.spans, run.index.scanned_through), [], "{at}");
                let archive = run.index.archive.as_deref().unwrap();
                assert!(!archive.unplaced() && archive.cut().is_none(), "{at}");
                blocks += held_to_twin(&run.index, &plain, &at);
                let (mut saved, mut index) = (saved(&path).await, run.index);
                (saved.diagnostics, index.diagnostics) = (Vec::new(), Vec::new());
                assert!(saved == index, "{at}");
            }
        }
    }
    assert!(blocks > 2000, "{blocks} blocks");
}

/// **What the tar at `path`, whose map is `index`, advises**: each member as
/// the file is, the archive's readers as a plain dump's.
async fn advised(path: &Path, index: &DumpIndex) {
    let opened = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
    assert!(matches!(opened.source.default_workers(), Recommendation::Ceiling(_)));
    for block in index.unread() {
        let own =
            block_source(&opened.source, &opened.holdings, index.archive.as_deref(), &block.start);
        // Every entry is unplaced until a read finds it.
        assert!(own.is_err(), "{}", path.display());
    }
    let run = parsed(path).await.unwrap().index;
    for block in run.blocks() {
        let own = block_source(
            &opened.source,
            &opened.holdings,
            run.archive.as_deref(),
            &block.address.start(),
        );
        let own = own.unwrap();
        own.extent().await.unwrap();
        let advice = own.partitions(0..1 << 20, 1 << 10, pgdt_io::DEFAULT_MEMORY_BUDGET);
        assert_eq!(*advice.boundaries(), PartitionBoundaries::Anywhere);
    }
}

/// Which entry each byte of the tar `bytes` holds the data of, by its members:
/// a table's member its entry's, an object and the listing after it the
/// large-object entry's next in `holding`, the entries holding data in order;
/// `toc.dat`, `restore.sql` and the end none. Each such member's header's
/// offset, its data's and its size.
fn owners(bytes: &[u8], holding: &[&EntryName]) -> Vec<(u64, u64, u64, EntryName)> {
    let mut objects = holding.iter().filter(|entry| entry.table.is_none());
    let mut current = None;
    let (mut at, mut out) = (0u64, Vec::new());
    for (name, data) in tar_members(bytes) {
        let size = data.len() as u64;
        let owner = match name.strip_suffix(".dat") {
            _ if name == "toc.dat" || name == "restore.sql" => None,
            Some(object) if object.starts_with("blob_") => {
                Some(*current.get_or_insert_with(|| *objects.next().unwrap()))
            }
            Some(id) => holding.iter().find(|entry| entry.dump_id.to_string() == id).copied(),
            // A listing, closing its objects.
            None => current.take(),
        };
        if let Some(owner) = owner {
            out.push((at, at + 512, size, owner.clone()));
        }
        at += 512 + size.next_multiple_of(512);
    }
    out
}

/// **A parse of a tar cut short reads and saves every entry that is whole,
/// then is refused by the first that is not**, wherever the file ends: at a
/// member's header or inside it, among large objects too. The map it saves says
/// where the file ends, and a parse over it is refused alike. One cut past its
/// last entry's data reads whole, its large objects hopped over.
#[tokio::test]
async fn a_cut_tar_is_parsed_as_far_as_it_is_whole() {
    let mut cuts = 0;
    for (version, schema, flag_set) in [
        (13, "objects", "tar"),
        (18, "objects", "tar"),
        (16, "edge_cases", "tar"),
        (16, "edge_cases", "tar-inserts"),
    ] {
        let fixture = tar_fixture(version, schema, flag_set);
        let bytes = std::fs::read(&fixture).unwrap();
        let whole = parsed(&sandboxed(&fixture, "a.tar").1).await.unwrap().index;
        let archive = whole.archive.as_deref().unwrap();
        let holding: Vec<&EntryName> = archive
            .entries
            .iter()
            .filter(|entry| entry.data != EntryData::None)
            .map(|entry| &*entry.name)
            .collect();
        let owners = owners(&bytes, &holding);
        let mut owned: Vec<&EntryName> = owners.iter().map(|(.., owner)| owner).collect();
        owned.dedup();
        assert_eq!(owned, holding, "{}", fixture.display());
        for (header, data, size, first) in &owners {
            let ahead = holding.iter().take_while(|entry| **entry != first);
            let tables = ahead.filter(|entry| entry.table.is_some()).count();
            for cut in [*header, header + 3, data + size / 2, (data + size).max(data + 1) - 1] {
                let at = format!("{version} {schema}/{flag_set} at {cut}, {first}");
                let (_dir, path) = written(&bytes[..cut as usize]);
                let mut left: Option<DumpIndex> = None;
                for _ in 0..2 {
                    match parsed(&path).await.map(drop) {
                        Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(of))) => {
                            assert_eq!(*of, *first, "{at}");
                        }
                        other => panic!("{at}: not refused so: {other:?}"),
                    }
                    let saved = saved(&path).await;
                    assert_eq!(saved.blocks().count(), tables, "{at}");
                    assert_eq!(check_tiling(&saved.spans, cut), [], "{at}");
                    let archive = saved.archive.as_ref().unwrap();
                    assert_eq!(archive.cut().map(|name| &**name), Some(first), "{at}");
                    assert!(!archive.unplaced(), "{at}");
                    assert!(left.is_none_or(|left| left == saved), "{at}");
                    left = Some(saved);
                    cuts += 1;
                }
            }
        }
        // Past the last entry's data, inside `restore.sql` or the zeros.
        let (last, _, _, _) = owners.last().unwrap();
        let tail = tar_members(&bytes).last().unwrap().1.len() as u64;
        for cut in [bytes.len() as u64 - 700, bytes.len() as u64 - tail / 2 - 1024] {
            assert!(cut > *last, "{}", fixture.display());
            let (_dir, path) = written(&bytes[..cut as usize]);
            let run = parsed(&path).await.unwrap_or_else(|e| panic!("{cut}: {e}"));
            assert_eq!(run.index.blocks().count(), whole.blocks().count());
            assert!(run.index.archive.as_ref().unwrap().cut().is_none());
        }
    }
    assert!(cuts > 250, "{cuts}");
}

/// **A tar `pg_restore` would not read is refused by name**, saying to
/// extract it: one made of the directory, `./` or its name ahead of each
/// member, one whose first member is not `toc.dat`, and one GNU tar wrote with
/// `--format=posix`, a pax header first. `toc.dat` alone is a tar whose data
/// is cut from its first entry's.
#[tokio::test]
async fn any_other_tar_is_refused_by_name() {
    let fixture = tar_fixture(16, "edge_cases", "tar");
    let members = tar_members(&std::fs::read(&fixture).unwrap());
    let renamed = |to: &dyn Fn(&str) -> String| {
        let members = members.iter().map(|(name, data)| (to(name), data.clone()));
        tar_of(&members.collect::<Vec<_>>(), true)
    };
    let mut last = members.clone();
    last.rotate_left(1);
    let mut pax = members.clone();
    pax.insert(0, ("./PaxHeaders/toc.dat".to_owned(), b"30 mtime=1765000000.0\n".to_vec()));
    for (made, bytes, first) in [
        ("of the directory", renamed(&|name| format!("a.dir/{name}")), "a.dir/toc.dat"),
        ("from inside it", renamed(&|name| format!("./{name}")), "./toc.dat"),
        ("toc.dat last", tar_of(&last, true), last[0].0.as_str()),
        ("posix", tar_of(&pax, true), "./PaxHeaders/toc.dat"),
    ] {
        let (_dir, path) = written(&bytes);
        match contents(&path).await.map(drop) {
            Err(Error::ArchiveRefused(ArchiveRefusal::ForeignTar { first: said })) => {
                assert_eq!(said, first, "{made}");
            }
            other => panic!("{made}: not refused so: {other:?}"),
        }
        let said = parsed(&path).await.unwrap_err().to_string();
        assert!(said.contains("extract it and give the directory"), "{made}: {said}");
        assert!(!colocated_path(&path).exists(), "{made}");
    }
    let (_dir, path) = written(&tar_of(&members[..1], true));
    let archive = contents(&path).await.unwrap().archive.unwrap();
    assert!(archive.unplaced(), "toc.dat alone");
    let held = archive.entries.iter().find(|entry| entry.data != EntryData::None);
    let cut = Arc::clone(&held.unwrap().name);
    match parsed(&path).await.map(drop) {
        Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(of))) => assert_eq!(of, cut),
        other => panic!("toc.dat alone: not refused so: {other:?}"),
    }
}
