//! **An archive's map is whole at its open** (`docs/design/decisions.md`,
//! "D303"): over every generated archive, its entries those `pg_restore -l`
//! lists and its schema, its tables and its objects those of the plain dump of
//! the same load, read off its table of contents alone; and every entry's rows
//! read as that dump's block is ("D304"), or refused by entry.

use std::collections::BTreeMap;
use std::path::Path;

use pgdt_core::{ArchiveRefusal, Error};
use pgdt_dump::cache::{CacheMode, Held, Opened, colocated_path};
use pgdt_dump::{ReadOptions, ScanOptions, check_tiling, preamble_only};
use pgdt_fixtures::{
    EntryMethod, all_archives, archive_fixture, arranged, build_index, edge_cases_fixture,
    last_stored_byte, recompressed_archive, sandboxed,
};
use pgdt_io::{LocalFileSource, Origin};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{MapRun, map_file};
use pgdt_model::{
    ArchiveMethod, DataBlock, DatabaseMetadata, DumpIndex, EntryData, PostgresInvalidValues,
    SchemaStatement, SpanBody,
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
    let mut unplaced = 0;
    for (path, listing, _) in all_archives() {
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

        let size = std::fs::metadata(&path).unwrap().len();
        assert_eq!(check_tiling(&index.spans, size), [], "{at}");
        assert_eq!(index.blocks().count(), 0, "{at}");
        let name = path.file_stem().unwrap().to_str().unwrap();
        let expected = matches!(name, "custom-pipe" | "custom-cut");
        assert_eq!(archive.unplaced(), expected, "{at}");
        let tail = matches!(index.spans.last().unwrap().body, SpanBody::Unscanned);
        assert_eq!(tail, expected, "{at}");
        unplaced += usize::from(expected);
        for span in &index.spans {
            let SpanBody::Data(DataBlock::Unread(block)) = &span.body else { continue };
            let entry = block.start.entry.as_ref().unwrap();
            let placed = match archive.entries[entry.place as usize].data {
                EntryData::At(at) => Some(at),
                EntryData::Unplaced => None,
                EntryData::None => panic!("{at}: {entry} holds no data"),
            };
            assert_eq!(placed, (!expected).then_some(span.start), "{at}: {entry}");
        }
    }
    assert_eq!(unplaced, 12, "each major's piped and cut archive");
}

/// `ddl` less what only an archive states of a database: its name and its
/// collation.
fn unnamed(ddl: &DatabaseMetadata) -> DatabaseMetadata {
    DatabaseMetadata { name: None, collation: None, ..ddl.clone() }
}

/// **Each archive's map answers as its plain twin's does**: the schema, the
/// statements it is folded from and those past it, every object's kind, name,
/// schema and owner, the roles and tablespaces, and each table's blocks, their
/// columns and the partition root they go through.
#[tokio::test]
async fn every_archive_s_map_is_its_plain_twin_s() {
    let mut blocks = 0;
    for (path, _, twin) in all_archives() {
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

/// **The name and the collation an archive states are `--create`'s**, whose
/// dump of the same load states all the archive's does.
#[tokio::test]
async fn an_archive_s_database_is_the_one_a_create_dump_states() {
    for version in 13..=18 {
        let index = contents(&archive_fixture(version, "edge_cases", "custom").0).await;
        let source = LocalFileSource::open(edge_cases_fixture(version, "create")).unwrap();
        let created = build_index(&source, &ScanOptions::default()).await.unwrap();
        let ddl = &index.metadata.as_ref().unwrap().databases[0];
        assert!(ddl.name.is_some() && ddl.collation.is_some(), "{version}");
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
/// was saved, its schema the one its open folded; one whose rows are where it
/// does not say is refused at the first entry of them, saving nothing.
#[tokio::test]
async fn a_parse_saves_a_map_of_no_rows_and_refuses_what_it_does_not_read() {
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

    let (_dir, path) = sandboxed(&archive_fixture(18, "edge_cases", "custom-pipe").0, "b.dump");
    match parsed(&path).await.map(drop) {
        Err(Error::ArchiveRefused(ArchiveRefusal::EntryUnplaced(entry))) => {
            assert_eq!(entry.kind, "TABLE DATA");
            assert!(entry.table.is_some());
        }
        other => panic!("not refused so: {other:?}"),
    }
    assert!(!colocated_path(&path).exists());
}

/// Where each entry's data of the archive at `path` starts.
async fn places(path: &Path) -> Vec<u64> {
    let archive = contents(path).await.archive.unwrap();
    let place = |entry: &pgdt_model::ArchiveEntry| match entry.data {
        EntryData::At(at) => Some(at),
        EntryData::None | EntryData::Unplaced => None,
    };
    archive.entries.iter().filter_map(place).collect()
}

/// **Every table of an archive reads as its plain twin's**, over
/// every generated archive whose places are stated, as `pg_dump` wrote it, its
/// entries uncompressed, cut a row a chunk and a few bytes a chunk, and under
/// lz4 and zstd where its version names them: each block's rows counted, censused,
/// gathered and checked alike, its record the plain block's whole, and its
/// offsets counted from its entry's start where the plain block's are from its
/// data's. What a parse saves loads as it was.
#[tokio::test]
async fn every_entry_s_rows_are_its_plain_twin_s() {
    let (mut blocks, mut runs) = (0, 0);
    for (archive, _, twin) in all_archives() {
        let index = contents(&archive).await;
        let stated = index.archive.as_ref().unwrap();
        if stated.unplaced() {
            continue;
        }
        let rewrites = matches!(stated.method, ArchiveMethod::None | ArchiveMethod::Gzip);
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
            if stated.version.minor > 14 {
                shapes.push(("lz4", under(EntryMethod::Lz4, &|_| 100), 4, 1 << 10));
                shapes.push(("zstd", under(EntryMethod::Zstd, &|_| 100), 1, 1 << 12));
            }
        }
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
