//! **An archive's map is whole at its open** (`docs/design/decisions.md`,
//! "D303"): over every generated archive, a directory ("D309") and a tar
//! ("D314") among them, its entries those `pg_restore -l`
//! lists and its schema, its tables and its objects those of the plain dump of
//! the same load, read off its table of contents alone; and every custom archive's entry's rows
//! read as that dump's block is ("D304"), wherever the archive says it is or
//! does not, or refused by entry ("D307").

use std::collections::BTreeMap;
use std::path::Path;

use pgdt_core::{ArchiveRefusal, Error};
use pgdt_dump::cache::{CacheMode, Held, Opened, colocated_path};
use pgdt_dump::{ReadOptions, ScanOptions, check_tiling, preamble_only};
use pgdt_fixtures::{
    EntryMethod, all_archives, all_directories, all_tars, archive_fixture, arranged, build_index,
    edge_cases_fixture, last_stored_byte, recompressed_archive, sandboxed, unplaced_archive,
};
use pgdt_io::OwnedSource;
use pgdt_io::{ByteRangeSource, LocalFileSource, Origin};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{MapRun, StoppedIn, map_file};
use pgdt_model::{
    ArchiveFormat, ArchiveMethod, DataBlock, DatabaseMetadata, DumpIndex, EntryData,
    PostgresInvalidValues, SchemaStatement, SpanBody,
};
use tokio_util::sync::CancellationToken;

/// `path` opened with no cache.
async fn opened(path: &Path) -> Opened {
    let origin = Origin::local(path);
    CacheMode::DISABLED.open(&origin).await.unwrap()
}

/// The map `path`'s table of contents states.
async fn contents(path: &Path) -> DumpIndex {
    let opened = opened(path).await;
    assert_eq!(opened.cache, Held::Disabled);
    let contents = opened.contents.unwrap_or_else(|| panic!("{}: no archive", path.display()));
    assert!(contents.is_complete(), "{}", path.display());
    contents.index
}

/// A name as `pg_restore` and a plain dump's comment print it, `sanitize_line`
/// writing a newline as a space.
fn sanitized(name: &str) -> String {
    name.replace(['\n', '\r'], " ")
}

/// What `listing` says of each entry: its dump ID, and its kind, schema, name
/// and owner as one line.
fn listed(listing: &str) -> Vec<(u32, String)> {
    let entry = |line: &str| {
        let (id, rest) = line.split_once("; ")?;
        // Two OIDs, then the rest.
        let rest = rest.splitn(3, ' ').nth(2)?;
        Some((id.parse().ok()?, rest.trim_end().to_owned()))
    };
    listing.lines().filter(|line| !line.starts_with(';')).filter_map(entry).collect()
}

/// **Each archive's entries are `pg_restore --list --verbose`'s**, in its
/// order, the file tiled by the header, the entries and the data, nothing read
/// of which.
#[tokio::test]
async fn every_archive_s_map_lists_what_pg_restore_does() {
    let (mut unplaced, mut tars) = (0, 0);
    for (path, listing, _) in all_archives().into_iter().chain(all_directories()).chain(all_tars())
    {
        let at = path.display();
        let index = contents(&path).await;
        let listing = std::fs::read_to_string(listing).unwrap();
        let listed = listed(&listing);
        let archive = index.archive.as_ref().unwrap();

        let named = archive.entries.iter().map(|entry| (entry.name.dump_id, &entry.name.kind));
        let named: Vec<_> = named.collect();
        assert_eq!(named.len(), listed.len(), "{at}");
        for ((id, kind), (listed_id, line)) in named.iter().zip(&listed) {
            assert!(
                id == listed_id && line.starts_with(kind.as_str()),
                "{at}: {id} {kind}: {line}"
            );
        }
        // Every one but the settings ahead of them is an object's span.
        let owned = index.spans.iter().filter(|span| span.toc_owned);
        let owned: Vec<(u32, String)> = owned
            .map(|span| {
                let toc = span.toc.as_ref().unwrap();
                let schema = toc.schema.as_deref().unwrap_or("-");
                let owner = toc.owner.as_deref().unwrap_or_default();
                let line = format!("{} {schema} {} {owner}", toc.kind, sanitized(&toc.name));
                (toc.dump_id.unwrap(), line.trim_end().to_owned())
            })
            .collect();
        assert_eq!(owned, listed[3..], "{at}");

        let says = |line: &str| assert!(listing.contains(line), "{at}: no `{line}`");
        let ddl = &index.metadata.as_ref().unwrap().databases[0];
        says(&format!(";     dbname: {}\n", ddl.name.as_deref().unwrap()));
        says(&format!(
            "Dumped from database version: {}\n",
            ddl.server_version.as_deref().unwrap()
        ));
        says(&format!("Dumped by pg_dump version: {}\n", ddl.pg_dump_version.as_deref().unwrap()));
        says(&format!(";     Dump Version: {}-0\n", archive.version));
        says(&format!("; Archive created at {} ", archive.created));
        says(match (archive.version.minor, archive.method) {
            // Through v15 the listing gives the level.
            (14, ArchiveMethod::None) => ";     Compression: 0\n",
            (14, _) => ";     Compression: -1\n",
            (_, ArchiveMethod::None) => ";     Compression: none\n",
            (_, ArchiveMethod::Gzip) => ";     Compression: gzip\n",
            (_, ArchiveMethod::Lz4) => ";     Compression: lz4\n",
            (_, ArchiveMethod::Zstd) => ";     Compression: zstd\n",
        });

        // Each entry holding data is compressed as the header says, but for a
        // directory's listings of large objects.
        let directory = archive.format == ArchiveFormat::Directory;
        assert_eq!(directory, path.is_dir(), "{at}");
        for entry in &archive.entries {
            let listing = directory && entry.name.kind == "BLOBS";
            let stated = if listing { ArchiveMethod::None } else { archive.method };
            let method = (entry.data != EntryData::None).then_some(stated);
            assert_eq!(entry.method, method, "{at}: {}", entry.name);
        }

        let size = match directory {
            false => std::fs::metadata(&path).unwrap().len(),
            // Every file but the large objects' own, end to end.
            true => {
                let files = std::fs::read_dir(&path).unwrap().map(Result::unwrap);
                let laid =
                    files.filter(|file| !file.file_name().to_string_lossy().starts_with("blob_"));
                laid.map(|file| file.metadata().unwrap().len()).sum()
            }
        };
        assert_eq!(check_tiling(&index.spans, size), [], "{at}");
        assert_eq!(index.blocks().count(), 0, "{at}");
        let name = path.file_stem().unwrap().to_str().unwrap();
        // A tar states no place (`docs/design/decisions.md`, "D314").
        let tar = archive.format == ArchiveFormat::Tar;
        let expected = matches!(name, "custom-pipe" | "custom-cut") || tar;
        tars += usize::from(tar);
        assert_eq!(archive.unplaced(), expected, "{at}");
        let unread = index.spans.iter().any(|span| matches!(span.body, SpanBody::Unscanned));
        assert_eq!(unread, expected, "{at}");
        unplaced += usize::from(expected && !tar);
        for span in &index.spans {
            let SpanBody::Data(DataBlock::Unread(block)) = &span.body else { continue };
            let entry = block.start.entry.as_ref().unwrap();
            let placed = match archive.entries[entry.place as usize].data {
                EntryData::At(at) => Some(at),
                EntryData::Unplaced => None,
                EntryData::None | EntryData::Cut => panic!("{at}: {entry} holds no data"),
            };
            assert_eq!(placed, (!expected).then_some(span.start), "{at}: {entry}");
            let file = archive.entries[entry.place as usize].file.as_ref();
            assert_eq!(file.is_some(), directory, "{at}: {entry}");
            if let Some(file) = file {
                let name = format!("{}.dat", entry.dump_id);
                assert_eq!(file.stated, name, "{at}: {entry}");
                let found = file.found.as_ref().unwrap();
                assert!(found.starts_with(&name), "{at}: {entry}: {found}");
                let stored = std::fs::metadata(path.join(found)).unwrap().len();
                assert_eq!(span.end - span.start, stored, "{at}: {entry}");
            }
        }
    }
    assert_eq!(unplaced, 2 * pgdt_fixtures::VERSIONS.len(), "each major's piped and cut archive");
    assert!(tars > 50, "{tars} tars");
}

/// `ddl` less what only an archive states of a database: its name, its
/// collation and its encoding.
fn unnamed(ddl: &DatabaseMetadata) -> DatabaseMetadata {
    DatabaseMetadata { name: None, collation: None, encoding: None, ..ddl.clone() }
}

/// **Each archive's map answers as its plain twin's does**: the schema, the
/// statements it is folded from and those past it, every object's kind, name,
/// schema and owner, the roles and tablespaces, and each table's blocks, their
/// columns and the partition root they go through.
#[tokio::test]
async fn every_archive_s_map_is_its_plain_twin_s() {
    let mut blocks = 0;
    for (path, _, twin) in all_archives().into_iter().chain(all_directories()).chain(all_tars()) {
        let at = path.display();
        let index = contents(&path).await;
        let source = LocalFileSource::open(&twin).unwrap();
        let plain = build_index(&source, &ScanOptions::default()).await.unwrap();

        let ddl = |index: &DumpIndex| unnamed(&index.metadata.as_ref().unwrap().databases[0]);
        assert_eq!(ddl(&index), ddl(&plain), "{at}");
        assert_eq!(index.standard_strings, plain.standard_strings, "{at}");

        let statements = |index: &DumpIndex| -> Vec<SchemaStatement> {
            let statement = |body: &SpanBody| match body {
                // Only an archive, or `--create`, holds it.
                SpanBody::Statement(SchemaStatement::Database { .. }) => None,
                SpanBody::Statement(statement) => Some(statement.clone()),
                _ => None,
            };
            index.spans.iter().filter_map(|span| statement(&span.body)).collect()
        };
        assert_eq!(statements(&index), statements(&plain), "{at}");

        // A plain dump's large-object entries are one span, the first's, and a
        // restore writes each `ACL` after every other entry.
        let objects = |index: &DumpIndex| -> BTreeMap<String, usize> {
            let owned = index.spans.iter().filter(|span| span.toc_owned);
            let owned = owned.filter_map(|span| span.toc.as_ref());
            let line = |toc: &pgdt_model::TocHeader| {
                let name = sanitized(&toc.name);
                format!("{} {:?} {name} {:?} {:?}", toc.kind, toc.schema, toc.owner, toc.tablespace)
            };
            let mut counted = BTreeMap::new();
            for toc in owned.filter(|toc| !matches!(&*toc.kind, "BLOBS" | "DATABASE")) {
                *counted.entry(line(toc)).or_default() += 1;
            }
            counted
        };
        assert_eq!(objects(&index), objects(&plain), "{at}");

        let mut roles = index.roles.clone();
        if !plain.roles.contains("postgres") {
            // The database's owner, whom no plain entry here names.
            roles.remove("postgres");
        }
        assert_eq!(roles, plain.roles, "{at}");
        assert_eq!(index.tablespaces, plain.tablespaces, "{at}");

        let listed = |index: &DumpIndex| -> Vec<_> {
            let block = |(_, block, held): (_, pgdt_model::ListedBlock<'_>, Option<_>)| {
                let held = held.map(|held: pgdt_model::TableName| held.qualified_name());
                let root = block.partition_root().map(str::to_owned);
                (block.syntax(), block.header().clone(), root, held)
            };
            index.listed().map(block).collect()
        };
        assert_eq!(listed(&index), listed(&plain), "{at}");
        blocks += index.unread().count();
    }
    assert!(blocks > 0);
}

/// **The name, the collation and the encoding an archive states are `--create`'s**, whose
/// dump of the same load states all the archive's does.
#[tokio::test]
async fn an_archive_s_database_is_the_one_a_create_dump_states() {
    for version in pgdt_fixtures::VERSIONS {
        let index = contents(&archive_fixture(version, "edge_cases", "custom").0).await;
        let source = LocalFileSource::open(edge_cases_fixture(version, "create")).unwrap();
        let created = build_index(&source, &ScanOptions::default()).await.unwrap();
        let ddl = &index.metadata.as_ref().unwrap().databases[0];
        assert!(ddl.name.is_some() && ddl.collation.is_some(), "{version}");
        assert!(ddl.encoding.is_some(), "{version}");
        assert_eq!(*ddl, created.metadata.as_ref().unwrap().databases[0], "{version}");
        assert_eq!(index.roles, created.roles, "{version}");
    }
}

/// A parse of `path` saving beside it.
async fn parsed(path: &Path) -> pgdt_core::Result<MapRun> {
    parsed_at(path, 1, ReadOptions::default()).await
}

/// [`parsed`], `jobs` readers allowed, each reading as `read` says.
async fn parsed_at(path: &Path, jobs: usize, read: ReadOptions) -> pgdt_core::Result<MapRun> {
    let origin = Origin::local(path);
    let opened = CacheMode::enabled(colocated_path(path)).open(&origin).await?;
    let (invalid, token) = (PostgresInvalidValues::Default, CancellationToken::new());
    let request = StatisticsRequest::default();
    map_file(opened, read, &arranged(jobs), invalid, &request, &token).await
}

/// **A parse of an archive holding no rows saves its map**, which loads as it
/// was saved, its schema the one its open folded.
#[tokio::test]
async fn a_parse_saves_a_map_of_no_rows() {
    let (_dir, path) =
        sandboxed(&archive_fixture(18, "edge_cases", "custom-schema-only").0, "a.dump");
    let built = contents(&path).await;
    let run = parsed(&path).await.unwrap();
    assert_eq!((run.resumed_from, run.interrupted), (0, None));
    assert_eq!(run.index, built);
    let origin = Origin::local(&path);
    let again = CacheMode::enabled(colocated_path(&path)).open(&origin).await.unwrap();
    assert!(again.contents.is_none(), "the cache holds the map");
    let Held::Loaded(loaded) = again.cache else { panic!("the parse left a cache") };
    assert!(loaded.is_complete());
    assert_eq!(loaded.index, built);
}

/// Where each entry's data of the archive at `path` starts.
async fn places(path: &Path) -> Vec<u64> {
    let archive = contents(path).await.archive.unwrap();
    let place = |entry: &pgdt_model::ArchiveEntry| match entry.data {
        EntryData::At(at) => Some(at),
        EntryData::None | EntryData::Unplaced | EntryData::Cut => None,
    };
    archive.entries.iter().filter_map(place).collect()
}

/// **Every table of a custom archive reads as its plain twin's**, over
/// every generated one but the cut one, as `pg_dump` wrote it, as a pipe
/// takes it, its entries uncompressed, cut a row a chunk and a few bytes a
/// chunk, under gzip, and under lz4 and zstd where its version names them: each
/// block's rows counted, censused, gathered and checked alike, its record the
/// plain block's whole, and its
/// offsets counted from its entry's start where the plain block's are from its
/// data's. What a parse saves loads as it was, and of an archive stating no
/// place is the map of the one stating each.
#[tokio::test]
async fn every_entry_s_rows_are_its_plain_twin_s() {
    let (mut blocks, mut runs) = (0, 0);
    for (archive, _, twin) in all_archives() {
        let index = contents(&archive).await;
        let stated = index.archive.as_ref().unwrap();
        if archive.file_stem().unwrap() == "custom-cut" {
            continue;
        }
        let gzip = matches!(stated.method, ArchiveMethod::None | ArchiveMethod::Gzip);
        let rewrites = gzip && !stated.unplaced();
        let (bytes, places) = (std::fs::read(&archive).unwrap(), places(&archive).await);
        let row =
            |rest: &[u8]| rest.iter().position(|b| *b == b'\n').map_or(rest.len(), |at| at + 1);
        let (_plain_dir, plain) = sandboxed(&twin, "plain.sql");
        let plain = parsed(&plain).await.unwrap().index;
        let mut shapes = vec![("as written", bytes.clone(), 1, 1 << 20)];
        if rewrites {
            let under =
                |to, cut: &dyn Fn(&[u8]) -> usize| recompressed_archive(&bytes, &places, to, cut);
            shapes.push(("a row a chunk", under(EntryMethod::None, &row), 1, 1 << 20));
            shapes.push(("7 bytes a chunk", under(EntryMethod::None, &|_| 7), 4, 1 << 10));
            shapes.push(("gzip", under(EntryMethod::Gzip, &|_| 100), 4, 1 << 10));
            if stated.version.minor > 14 {
                shapes.push(("lz4", under(EntryMethod::Lz4, &|_| 100), 4, 1 << 10));
                shapes.push(("zstd", under(EntryMethod::Zstd, &|_| 100), 1, 1 << 12));
            }
        }
        if !stated.unplaced() {
            let piped = unplaced_archive(&bytes, &places);
            shapes.push(("to a pipe", piped.clone(), 1, 1 << 20));
            shapes.push(("to a pipe", piped, 4, 1 << 10));
        }
        let mut placed: Option<DumpIndex> = None;
        for (shape, written, jobs, read) in shapes {
            let at = format!("{}, {shape}", archive.display());
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("a.dump");
            std::fs::write(&path, written).unwrap();
            let read = ReadOptions::default().with_chunk_size(read);
            let run = parsed_at(&path, jobs, read).await.unwrap_or_else(|e| panic!("{at}: {e}"));
            assert_eq!(run.interrupted, None, "{at}");
            assert_eq!(run.index.unread().count(), 0, "{at}");
            assert_eq!(check_tiling(&run.index.spans, run.index.scanned_through), [], "{at}");
            assert_eq!(run.index.blocks().count(), plain.blocks().count(), "{at}");
            for (read, plain) in run.index.blocks().zip(plain.blocks()) {
                let at = format!("{at}: {}", read.header.qualified_name());
                assert_eq!(read.syntax, plain.syntax, "{at}");
                assert_eq!(read.header, plain.header, "{at}");
                assert_eq!(read.partition_root, plain.partition_root, "{at}");
                assert_eq!(read.record, plain.record, "{at}");
                let (own, theirs) = (&read.address, &plain.address);
                assert!(own.entry.is_some(), "{at}");
                assert_eq!((own.header_offset, own.data_offset), (0, 0), "{at}");
                assert_eq!(own.line.get(), 1, "{at}");
                let past = |offset: u64| offset - theirs.data_offset;
                assert_eq!(own.terminator_offset, past(theirs.terminator_offset), "{at}");
                assert_eq!(own.end_offset, past(theirs.end_offset), "{at}");
                (blocks, runs) = (blocks + 1, runs + usize::from(read.syntax.is_insert()));
            }
            let mode = CacheMode::enabled(colocated_path(&path));
            let Held::Loaded(loaded) = mode.open(&Origin::local(&path)).await.unwrap().cache else {
                panic!("{at}: the parse left a cache")
            };
            // The findings are derived from the rest, no cache holding them.
            let (mut saved, mut index) = (loaded.index, run.index);
            (saved.diagnostics, index.diagnostics) = (Vec::new(), Vec::new());
            assert!(saved == index, "{at}");
            assert!(!index.archive.as_ref().unwrap().unplaced(), "{at}");
            match &placed {
                None => placed = Some(index),
                Some(placed) if shape == "to a pipe" => assert!(index == *placed, "{at}"),
                Some(_) => {}
            }
        }
    }
    assert!(blocks > 1000 && runs > 50, "{blocks} blocks, {runs} of them runs");
}

/// **An entry's check is compared before its rows are kept, wherever the reads
/// of them end**: a chunk reaching its last row's end and no further is read
/// on from, and a check that does not match refuses the parse, nothing of the
/// entry saved.
#[tokio::test]
async fn an_entry_s_check_is_compared_past_its_rows() {
    let (_dir, path) = sandboxed(&archive_fixture(16, "statistics", "custom").0, "a.dump");
    let whole = parsed(&path).await.unwrap().index;
    std::fs::remove_file(colocated_path(&path)).unwrap();
    let ordered = whole.blocks().find(|block| block.header.table == "ordered").unwrap();
    let name = ordered.address.entry.clone().unwrap();
    let EntryData::At(start) = whole.archive.as_ref().unwrap().entries[name.place as usize].data
    else {
        panic!("a placed entry")
    };
    let mut bytes = std::fs::read(&path).unwrap();
    let last = last_stored_byte(&bytes, start);
    bytes[last] ^= 1;
    std::fs::write(&path, bytes).unwrap();
    let rows = ReadOptions::default().with_chunk_size(ordered.address.end_offset as usize);
    match parsed_at(&path, 1, rows).await.map(drop) {
        Err(Error::ArchiveRefused(ArchiveRefusal::EntryUndecodable { dump_id, .. })) => {
            assert_eq!(dump_id, name.dump_id);
        }
        other => panic!("not refused so: {other:?}"),
    }
    let mode = CacheMode::enabled(colocated_path(&path));
    if let Held::Loaded(saved) = mode.open(&Origin::local(&path)).await.unwrap().cache {
        assert!(saved.index.unread().any(|block| block.start.entry.as_ref() == Some(&name)));
    }
}

/// **A line is counted from the entry's first**, as the server counts a
/// `COPY`'s: the field a parse refuses is named by its row there and by its
/// entry.
#[tokio::test]
async fn a_refused_field_is_named_by_its_entry() {
    let fixture = archive_fixture(16, "edge_cases", "custom-uncompressed").0;
    let mut bytes = std::fs::read(&fixture).unwrap();
    let plain = contents(&fixture).await;
    let widgets = |block: &&pgdt_model::UnreadBlock| block.header.table == "widgets";
    let name = plain.unread().find(widgets).unwrap().start.entry.clone().unwrap();
    let EntryData::At(start) = plain.archive.as_ref().unwrap().entries[name.place as usize].data
    else {
        panic!("a placed entry")
    };
    // Its second row's `id`, after the data block's head and the first row.
    let first = start as usize + 6;
    let len = u32::from_le_bytes(bytes[first + 1..first + 5].try_into().unwrap()) as usize;
    let second = first + 5 + len + 5;
    bytes[second] = b'x';
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.dump");
    std::fs::write(&path, bytes).unwrap();
    let refused = parsed(&path).await.map(drop).unwrap_err();
    let said = refused.to_string();
    assert!(said.contains("COPY public.widgets, line 2, column id"), "{said}");
    assert!(said.contains(&format!("offset {len} of {name}")), "{said}");
}

/// **A preamble-only run saves an archive's whole map**, every block unread,
/// which a later open loads.
#[tokio::test]
async fn a_preamble_only_run_saves_the_whole_map() {
    let (_dir, path) = sandboxed(&archive_fixture(16, "partitions", "custom").0, "a.dump");
    let built = contents(&path).await;
    let origin = Origin::local(&path);
    let mode = CacheMode::enabled(colocated_path(&path));
    let opened = mode.open(&origin).await.unwrap();
    let (metadata, _) = preamble_only(opened, &ScanOptions::default()).await.unwrap();
    assert_eq!(Some(&metadata), built.metadata.as_deref());
    let Held::Loaded(loaded) = mode.open(&origin).await.unwrap().cache else {
        panic!("the run left a cache")
    };
    assert_eq!(loaded.index, built);
}

/// The map the cache beside `path` holds.
async fn saved(path: &Path) -> DumpIndex {
    let mode = CacheMode::enabled(colocated_path(path));
    match mode.open(&Origin::local(path)).await.unwrap().cache {
        Held::Loaded(loaded) => loaded.index,
        other => panic!("{}: no cache: {other:?}", path.display()),
    }
}

/// **A parse of an archive cut short reads and saves every entry that is whole,
/// then is refused by the first that is not**, wherever the file ends: at an
/// entry's first byte, inside its head, its chunks or the length ending it,
/// among large objects too, whether the archive states its places or not. The
/// map it saves says where the file ends, and a parse over it is refused alike.
#[tokio::test]
async fn a_cut_archive_is_parsed_as_far_as_it_is_whole() {
    let mut cuts = 0;
    for (version, schema, flag_set) in [
        (13, "objects", "custom"),
        (18, "objects", "custom"),
        (16, "edge_cases", "custom"),
        (16, "edge_cases", "custom-uncompressed"),
        (16, "edge_cases", "custom-inserts"),
        (18, "edge_cases", "custom-zstd"),
    ] {
        let fixture = archive_fixture(version, schema, flag_set).0;
        let (bytes, places) = (std::fs::read(&fixture).unwrap(), places(&fixture).await);
        let whole = contents(&fixture).await.archive.unwrap();
        let held: Vec<_> = whole.entries.iter().filter(|e| e.data != EntryData::None).collect();
        let ends = places.iter().copied().skip(1).chain([bytes.len() as u64]);
        let shapes = [bytes.clone(), unplaced_archive(&bytes, &places)];
        for (nth, (&start, end)) in places.iter().zip(ends).enumerate() {
            let first = &held[nth].name;
            let tables = held[..nth].iter().filter(|entry| entry.name.table.is_some()).count();
            for cut in [start, start + 3, (start + end) / 2, end - 6, end - 1] {
                for (shape, bytes) in ["stated", "unplaced"].into_iter().zip(&shapes) {
                    let at = format!("{version} {schema}/{flag_set} at {cut}, {shape}");
                    let dir = tempfile::tempdir().unwrap();
                    let path = dir.path().join("a.dump");
                    std::fs::write(&path, &bytes[..cut as usize]).unwrap();
                    let mut left: Option<DumpIndex> = None;
                    for _ in 0..2 {
                        match parsed(&path).await.map(drop) {
                            Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(of))) => {
                                assert_eq!(of, *first, "{at}");
                            }
                            other => panic!("{at}: not refused so: {other:?}"),
                        }
                        if !colocated_path(&path).exists() {
                            // Its open found it, and nothing was read.
                            assert_eq!((nth, cut), (0, start), "{at}");
                            continue;
                        }
                        let saved = saved(&path).await;
                        assert_eq!(saved.blocks().count(), tables, "{at}");
                        assert_eq!(check_tiling(&saved.spans, cut), [], "{at}");
                        let archive = saved.archive.as_ref().unwrap();
                        assert_eq!(archive.cut(), Some(first), "{at}");
                        assert!(!archive.unplaced(), "{at}");
                        for (entry, placed) in archive.entries.iter().zip(&whole.entries) {
                            let found = entry.name.place < first.place;
                            assert!(entry.data == placed.data || !found, "{at}");
                        }
                        assert!(left.is_none_or(|left| left == saved), "{at}");
                        left = Some(saved);
                        cuts += 1;
                    }
                }
            }
        }
    }
    assert!(cuts > 500, "{cuts}");
}

/// **An archive stating no place asks of a reader the decode it asks stating
/// each**: its first entry's lies where its table of contents ends.
#[tokio::test]
async fn an_archive_to_a_pipe_is_charged_its_entries_decode() {
    for flag_set in ["custom-zstd", "custom-lz4", "custom"] {
        let fixture = archive_fixture(18, "edge_cases", flag_set).0;
        let (bytes, places) = (std::fs::read(&fixture).unwrap(), places(&fixture).await);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.dump");
        std::fs::write(&path, unplaced_archive(&bytes, &places)).unwrap();
        let mut charged = Vec::new();
        for path in [&fixture, &path] {
            charged.push(
                opened(path)
                    .await
                    .source
                    .default_worker_memory(1 << 10, pgdt_io::RowWork::Replayed)
                    .unwrap()
                    .decoder(),
            );
        }
        assert!(charged[0] > 0 && charged[0] == charged[1], "{flag_set}: {charged:?}");
    }
}

/// **A walk stopped by its caller keeps each place it found**, and the next
/// parse goes on into the map one never stopped builds.
#[tokio::test]
async fn an_interrupted_parse_keeps_the_places_it_found() {
    let fixture = archive_fixture(18, "objects", "custom").0;
    let (bytes, places) = (std::fs::read(&fixture).unwrap(), places(&fixture).await);
    let dir = tempfile::tempdir().unwrap();
    let [stated, path] = ["stated.dump", "a.dump"].map(|name| dir.path().join(name));
    std::fs::write(&stated, &bytes).unwrap();
    let expected = parsed(&stated).await.unwrap().index;
    std::fs::write(&path, unplaced_archive(&bytes, &places)).unwrap();

    // Past every table's rows, among its large objects.
    let objects = expected.archive.as_ref().unwrap().entries.iter();
    let objects =
        objects.filter(|entry| entry.name.kind == "BLOBS" && entry.data != EntryData::None);
    let EntryData::At(first) = objects.clone().next().unwrap().data else { panic!() };
    let token = CancellationToken::new();
    let file = OwnedSource::from(LocalFileSource::open(&path).unwrap());
    let cancel = token.clone();
    let source = file.wrap(|file| std::sync::Arc::new(StopsAt { file, at: first, cancel }));
    let mode = CacheMode::enabled(colocated_path(&path));
    let opened = mode.open_source(source).await.unwrap();
    let request = StatisticsRequest::default();
    let (read, invalid) = (ReadOptions::default(), PostgresInvalidValues::Default);
    let run = map_file(opened, read, &arranged(1), invalid, &request, &token).await.unwrap();
    assert_eq!(run.interrupted, Some(StoppedIn::Mapping));
    assert_eq!(run.index.unread().count(), 0);
    let left = saved(&path).await.archive.unwrap();
    assert!(left.unplaced());
    let placed = left.entries.iter().filter(|entry| matches!(entry.data, EntryData::At(_)));
    assert!(placed.count() > places.len() - objects.count());

    assert_eq!(parsed(&path).await.unwrap().index, expected);
}

/// A file whose reads fire a token at the first beginning exactly where told.
struct StopsAt {
    file: std::sync::Arc<dyn ByteRangeSource>,
    at: u64,
    cancel: CancellationToken,
}

type Reading<'a, T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = pgdt_core::Result<T>> + Send + 'a>>;

impl ByteRangeSource for StopsAt {
    fn read_range(&self, offset: u64, len: usize) -> Reading<'_, bytes::Bytes> {
        self.file.read_range(offset, len)
    }

    fn read_at_most(&self, offset: u64, len: usize) -> Reading<'_, bytes::Bytes> {
        if offset == self.at {
            self.cancel.cancel();
        }
        self.file.read_at_most(offset, len)
    }

    fn extent(&self) -> Reading<'_, pgdt_io::Extent> {
        self.file.extent()
    }
}
