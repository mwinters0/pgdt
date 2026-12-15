//! The table of contents' reader where no fixture reaches: cut at each byte,
//! longer than a read, and damaged. What every fixture's map holds is
//! `pgdt-mapping`'s `tests/archive.rs`.

use std::sync::Arc;

use pgdt_core::{ArchiveRefusal, Error};
use pgdt_fixtures::archive_fixture;
use pgdt_io::{ByteRangeSource, LocalFileSource};
use pgdt_model::{ArchiveFormat, DataBlock, DumpIndex, EntryData, SpanBody};

use super::contents::{Contents, DataPlace, Stop};
use super::{FIRST_READ, open};
use crate::map::check_tiling;

/// The bytes of `edge_cases`' archive at v16.
fn archive() -> Vec<u8> {
    std::fs::read(archive_fixture(16, "edge_cases", "custom").0).unwrap()
}

/// `bytes` opened as a local file.
async fn opened(bytes: &[u8]) -> pgdt_core::Result<Option<DumpIndex>> {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), bytes).unwrap();
    let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(file.path()).unwrap());
    open(source.as_ref()).await
}

/// Why `bytes` are not read.
async fn refused(bytes: &[u8]) -> ArchiveRefusal {
    match opened(bytes).await {
        Err(Error::ArchiveRefused(why)) => why,
        other => panic!("not refused as an archive: {other:?}"),
    }
}

/// `WriteInt`'s encoding.
fn integer(value: i64) -> Vec<u8> {
    let magnitude = u32::try_from(value.abs()).unwrap().to_le_bytes();
    [&[u8::from(value < 0)][..], &magnitude].concat()
}

/// `WriteStr`'s.
fn string(value: &str) -> Vec<u8> {
    [integer(value.len() as i64), value.as_bytes().to_vec()].concat()
}

/// A 1.14 archive of no data holding `entries`, each a name, a kind, a section
/// and a definition.
fn written(entries: &[(&str, &str, i64, &str)]) -> Vec<u8> {
    let mut out = b"PGDMP\x01\x0e\x00\x04\x08\x01".to_vec();
    out.extend(integer(-1));
    for field in [1, 2, 3, 4, 5, 126, 0] {
        out.extend(integer(field));
    }
    for text in ["shop", "16.1", "16.2"] {
        out.extend(string(text));
    }
    out.extend(integer(entries.len() as i64));
    for (at, (tag, kind, section, defn)) in entries.iter().enumerate() {
        out.extend(integer(at as i64 + 1));
        out.extend(integer(0));
        for text in ["0", "0", tag, kind] {
            out.extend(string(text));
        }
        out.extend(integer(*section));
        for text in [*defn, "", "", "public", "", "", "ann", "false"] {
            out.extend(string(text));
        }
        out.extend(integer(-1));
        out.push(3);
        out.extend([0; 8]);
    }
    out
}

/// **Cut at any byte of its table of contents, an archive asks for more of
/// it**, at least what it needs to read on, and one whose file ends there is
/// damaged, named at the value the cut is in.
#[tokio::test]
async fn a_table_of_contents_cut_anywhere_is_damaged() {
    let bytes = archive();
    let end = Contents::read(&bytes, ArchiveFormat::Custom, 0).unwrap().end as usize;
    assert!(end < bytes.len());
    for cut in 5..end {
        match Contents::read(&bytes[..cut], ArchiveFormat::Custom, 0) {
            Err(Stop::Short { offset, through }) => {
                assert!(offset as usize <= cut && cut < through as usize, "{cut}");
            }
            other => panic!("cut at {cut}: {other:?}"),
        }
    }
    for cut in [6, 40, end - 1] {
        assert!(matches!(refused(&bytes[..cut]).await, ArchiveRefusal::Damaged { .. }), "{cut}");
    }
    // The data is another matter: one cut just past its contents opens.
    let index = opened(&bytes[..end]).await.unwrap().unwrap();
    assert!(index.unread().next().is_some());
    assert!(check_tiling(&index.spans, end as u64).is_empty());
}

/// **A table of contents longer than the first read is read whole**, one
/// definition alone passing it.
#[tokio::test]
async fn a_table_of_contents_past_the_first_read_is_read_whole() {
    let long = format!("CREATE TABLE public.t (\n{}    last integer\n);\n", {
        let column = |i| format!("    column_{i} integer,\n");
        (0..FIRST_READ / 20).map(column).collect::<String>()
    });
    assert!(long.len() > FIRST_READ);
    let bytes =
        written(&[("t", "TABLE", 2, &long), ("u", "TABLE", 2, "CREATE TABLE public.u ();\n")]);
    let index = opened(&bytes).await.unwrap().unwrap();
    let ddl = &index.metadata.as_ref().unwrap().databases[0];
    assert_eq!(ddl.tables["public.t"].columns.len(), FIRST_READ / 20 + 1);
    assert!(ddl.tables.contains_key("public.u"));
    assert!(check_tiling(&index.spans, bytes.len() as u64).is_empty());
}

/// **The schema is what is stated ahead of the data section**: an entry past
/// it is a span, and one stating no section is where the last put it.
#[tokio::test]
async fn the_schema_ends_at_the_first_entry_past_the_pre_data_section() {
    let add = |label| format!("ALTER TYPE public.mood ADD VALUE '{label}';\n");
    let bytes = written(&[
        ("mood", "TYPE", 2, "CREATE TYPE public.mood AS ENUM (\n    'sad'\n);\n"),
        ("mood", "COMMENT", 1, &add("ahead")),
        ("s", "SEQUENCE SET", 3, "SELECT pg_catalog.setval('public.s', 1, true);\n"),
        ("mood", "COMMENT", 1, &add("behind")),
    ]);
    let index = opened(&bytes).await.unwrap().unwrap();
    let ddl = &index.metadata.as_ref().unwrap().databases[0];
    assert_eq!(ddl.name.as_deref(), Some("shop"));
    assert_eq!(
        (ddl.server_version.as_deref(), ddl.pg_dump_version.as_deref()),
        (Some("16.1"), Some("16.2"))
    );
    let kind = format!("{:?}", ddl.types[0].kind);
    assert!(kind.contains("ahead") && !kind.contains("behind"), "{kind}");
    let statements = index.spans.iter().filter(|s| matches!(s.body, SpanBody::Statement(_)));
    assert_eq!(statements.count(), 3);
}

/// **An entry of several statements is a span each**, its fields the first's
/// to own and the rest's to inherit, each holding its own statement's text.
#[tokio::test]
async fn an_entry_of_two_statements_is_two_spans() {
    let (first, second) =
        ("ALTER TABLE public.t\n    OWNER TO bob;\n", "GRANT ALL ON TABLE public.t TO eve;\n");
    let bytes = written(&[("t", "TABLE", 2, &format!("{first}{second}"))]);
    let index = opened(&bytes).await.unwrap().unwrap();
    let [_, one, two] = &index.spans[..] else { panic!("{:?}", index.spans) };
    assert_eq!((one.toc_owned, two.toc_owned), (true, false));
    assert_eq!(one.toc, two.toc);
    let text = |span: &pgdt_model::Span| span.text.as_ref().unwrap().text.clone();
    assert_eq!((text(one).as_str(), text(two).as_str()), (first, second));
    assert_eq!(index.roles.iter().map(String::as_str).collect::<Vec<_>>(), ["ann", "bob", "eve"]);
}

/// **What is no archive this build reads is refused by what it is**: another
/// version, another format's table of contents, and a header or an entry
/// holding what none does, at the byte it is at.
#[tokio::test]
async fn an_archive_not_read_is_refused_by_what_it_is() {
    let bytes = archive();
    let with = |at: usize, byte: u8| {
        let mut changed = bytes.clone();
        changed[at] = byte;
        changed
    };
    for (major, minor, revision) in [(1, 13, 0), (1, 17, 0), (2, 15, 0), (1, 15, 1)] {
        let mut changed = bytes.clone();
        changed[5..8].copy_from_slice(&[major, minor, revision]);
        let why = refused(&changed).await;
        assert_eq!(why, ArchiveRefusal::Version((major, minor, revision)));
        let said = why.to_string();
        assert!(said.contains(&format!("{major}.{minor}.{revision}")), "{said}");
        assert!(said.contains("13 to 18"), "{said}");
    }
    let toc_dat = refused(&with(10, 3)).await;
    assert_eq!(toc_dat, ArchiveRefusal::ContentsAlone { directory: None });
    assert!(toc_dat.to_string().contains("directory"), "{toc_dat}");
    assert_eq!(refused(&with(10, 2)).await, ArchiveRefusal::Format(2));
    for (at, byte) in [(8, 8), (9, 4), (11, 9), (12, 2)] {
        match refused(&with(at, byte)).await {
            ArchiveRefusal::Damaged { offset, .. } => {
                assert!(offset as usize <= at && at - offset as usize <= 1, "{at}: {offset}");
            }
            other => panic!("{at}: {other:?}"),
        }
    }
    // A plain dump, and a file shorter than the magic.
    assert!(opened(b"--\n-- PostgreSQL database dump\n--\n").await.unwrap().is_none());
    assert!(opened(b"PGD").await.unwrap().is_none());
}

/// **Data placed ahead of what precedes it is damage**, and a file cut inside
/// its data, its places set, opens with every block listed: the ones past its
/// end known to be, spans of no bytes there.
#[tokio::test]
async fn a_cut_archive_lists_every_block() {
    let bytes = archive();
    let contents = Contents::read(&bytes, ArchiveFormat::Custom, 0).unwrap();
    let places: Vec<u64> = contents
        .entries
        .iter()
        .filter_map(|entry| match entry.data {
            DataPlace::At(at) => Some(at),
            DataPlace::None | DataPlace::Unplaced | DataPlace::File(_) => None,
        })
        .collect();
    assert!(places.len() > 3);
    let whole = opened(&bytes).await.unwrap().unwrap();
    for cut in [places[1], places[2] + 1, places[places.len() - 1] - 1] {
        let index = opened(&bytes[..cut as usize]).await.unwrap().unwrap();
        assert_eq!(index.unread().count(), whole.unread().count(), "{cut}");
        assert_eq!(check_tiling(&index.spans, cut), [], "{cut}");
        let [own, whole] = [&index, &whole].map(|index| index.archive.as_ref().unwrap());
        for (own, whole) in own.entries.iter().zip(&whole.entries) {
            match whole.data {
                EntryData::At(at) if at >= cut => assert_eq!(own.data, EntryData::Cut, "{cut}"),
                _ => assert_eq!(own, whole, "{cut}"),
            }
        }
    }

    // The second data entry's place moved back to the first's.
    let (from, to) = (places[1].to_le_bytes(), places[0].to_le_bytes());
    let at = bytes.windows(8).position(|w| w == from).unwrap();
    let mut moved = bytes.clone();
    moved[at..at + 8].copy_from_slice(&to);
    assert!(matches!(refused(&moved).await, ArchiveRefusal::Damaged { .. }));
}

/// A block an archive lists is in its entry: from that entry's own start, and
/// ordered by the entry's place.
#[tokio::test]
async fn a_listed_block_is_addressed_in_its_entry() {
    let index = opened(&archive()).await.unwrap().unwrap();
    let entries = &index.archive.as_ref().unwrap().entries;
    let mut last = None;
    for span in &index.spans {
        let SpanBody::Data(DataBlock::Unread(block)) = &span.body else { continue };
        let data = block.start.data();
        let entry = data.entry().unwrap();
        assert_eq!(data.offset(), 0);
        assert_eq!(*entries[entry.place as usize].name, *entry);
        assert_eq!(entries[entry.place as usize].data, EntryData::At(span.start));
        assert!(last.as_ref().is_none_or(|last| *last < data), "{data}");
        last = Some(data);
    }
    assert!(last.is_some());
}
