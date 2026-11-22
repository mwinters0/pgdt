//! Every fixture's tuples held to its `COPY` reference's rows, byte for byte:
//! each generated `INSERT` set to its schema's `default.sql` at the same
//! major, of one load, but a table the server answers otherwise
//! (`ANSWERED_OTHERWISE`), and each hand-written dump to the `COPY` dump of
//! its restore.

use std::collections::BTreeMap;
use std::path::Path;

use pgdt_core::parse_copy_header;
use pgdt_fixtures::{
    HAND_WRITTEN_INSERTS, INSERT_FLAG_SETS, VERSIONS, fixture, fixtures_root, inserts,
};

use super::*;
use crate::lex::standard_conforming_strings;

/// A `TABLE DATA` entry: its schema and name, as its TOC comment gives them.
type Entry = (String, String);

/// The entry a `-- Data for Name: …` comment opens.
fn entry(line: &[u8]) -> Option<Entry> {
    let line = std::str::from_utf8(line).ok()?;
    let rest = line.strip_prefix("-- Data for Name: ")?;
    let (name, rest) = rest.split_once("; Type: TABLE DATA; Schema: ")?;
    let (schema, _) = rest.split_once("; Owner: ")?;
    Some((schema.into(), name.into()))
}

/// The lines of `text`, each with its offset.
fn lines(text: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    let mut at = 0;
    text.split(|&b| b == b'\n').map(move |line| {
        let start = at;
        at += line.len() + 1;
        (start, line)
    })
}

/// A `COPY` block: the columns its header lists, and its rows.
struct Block {
    columns: Vec<String>,
    rows: Vec<Vec<u8>>,
}

/// Each entry's block in a `COPY` dump.
fn copy_blocks(text: &[u8]) -> BTreeMap<Entry, Block> {
    let mut blocks = BTreeMap::new();
    let mut current = None;
    let mut open: Option<(Entry, Block)> = None;
    for (_, line) in lines(text) {
        if let Some((_, block)) = &mut open {
            if line == b"\\." {
                let (key, block) = open.take().unwrap();
                blocks.insert(key, block);
            } else {
                block.rows.push(line.to_vec());
            }
        } else if let Some(key) = entry(line) {
            current = Some(key);
        } else if let Some(header) = parse_copy_header(line) {
            // One with no entry is a function body's text (`edge_cases`).
            if let Some(key) = current.take() {
                open = Some((key, Block { columns: header.columns, rows: Vec::new() }));
            }
        }
    }
    blocks
}

/// What an `INSERT` dump says of one entry: each statement and what it read.
fn insert_runs(text: &[u8]) -> BTreeMap<Entry, Vec<(Statement, Read)>> {
    let standard =
        lines(text).find_map(|(_, line)| standard_conforming_strings(line)).unwrap_or(true);
    let mut reader = InsertReader::new(standard);
    let mut runs = BTreeMap::new();
    let mut at = 0;
    while at < text.len() {
        let eol = memchr::memchr(b'\n', &text[at..]).map_or(text.len(), |k| at + k);
        let Some(key) = entry(&text[at..eol]) else {
            at = eol + 1;
            continue;
        };
        at = eol + 1;
        // Past the comment block and a `-- load via partition root` line,
        // stopping at the next entry where this one holds no statement.
        while at < text.len() {
            let eol = memchr::memchr(b'\n', &text[at..]).map_or(text.len(), |k| at + k);
            let line = &text[at..eol];
            if !(line.is_empty() || line.starts_with(b"--")) || entry(line).is_some() {
                break;
            }
            at = eol + 1;
        }
        let mut statements = Vec::new();
        while text[at..].starts_with(b"INSERT ") || text[at..].starts_with(b"WITH ") {
            let mut collect = Collect { src: text, read: Read::default() };
            let statement = reader.statement(text, at, &mut collect);
            assert!(statement.semicolon.is_some(), "an unended statement at {at}");
            at = statement.end;
            // A comment after the `;`, then the line's end.
            let eol = memchr::memchr(b'\n', &text[at..]).map_or(text.len(), |k| at + k);
            let rest = std::str::from_utf8(&text[at..eol]).unwrap().trim_start();
            assert!(rest.is_empty() || rest.starts_with("--"), "{rest:?} after a statement");
            at = eol + 1;
            statements.push((statement, collect.read));
        }
        runs.insert(key, statements);
    }
    runs
}

/// What a dump is held to beyond its `COPY` reference's rows.
#[derive(Default)]
struct Expect<'a> {
    /// A statement refused, by its table's name and its place in the run,
    /// each holding one tuple of the reference.
    refused: &'a [(&'a str, usize, Construct)],
    /// A row whose transcoding is not the reference's bytes, by its table's
    /// name and its place: a constant `*_out` writes otherwise, which the
    /// type's input function reads as it reads the reference's.
    respelled: &'a [(&'a str, usize, &'a str)],
    /// A table whose run the server answered otherwise than its `COPY`, by
    /// its name and the rows the run holds: read and transcoded, and held to
    /// that count, which must still differ from the reference's.
    answered_otherwise: &'a [(&'a str, usize)],
}

/// The tables TimescaleDB answers `pg_dump`'s `SELECT … FROM ONLY` for
/// otherwise than its `COPY … TO`, by major: a `hypercore` chunk, whose
/// access method reads it the rows its block lacks (TS5), and a hypertable's
/// root, which a planner from 2.28 plans `ONLY` as empty (TS8).
const ANSWERED_OTHERWISE: [(u32, &str, usize); 2] =
    [(15, "_hyper_6_20_chunk", 7), (18, "metrics", 0)];

/// Hold `dump`'s tuples to `reference`'s rows, entry by entry; how many rows
/// were held.
fn held(dump: &Path, reference: &Path, expect: &Expect<'_>) -> usize {
    let runs = insert_runs(&std::fs::read(dump).unwrap());
    let blocks = copy_blocks(&std::fs::read(reference).unwrap());
    let shown = dump.display();
    assert_eq!(
        runs.keys().collect::<Vec<_>>(),
        blocks.keys().collect::<Vec<_>>(),
        "{shown}: the entries holding rows",
    );
    let mut count = 0;
    for (key, statements) in &runs {
        let block = &blocks[key];
        let name = key.1.as_str();
        let otherwise = expect.answered_otherwise.iter().find(|a| a.0 == name).map(|a| a.1);
        let mut k = 0;
        for (i, (statement, read)) in statements.iter().enumerate() {
            let refused = expect.refused.iter().find(|r| r.0 == name && r.1 == i).map(|r| r.2);
            assert_eq!(
                statement.refused.map(|r| r.construct),
                refused,
                "{shown}: {name}'s statement {i}"
            );
            if refused.is_some() {
                k += 1;
                continue;
            }
            let header = read.header.as_ref().unwrap();
            if !header.columns.is_empty() {
                assert_eq!(header.columns, block.columns, "{shown}: {name}'s columns");
            }
            for row in &read.rows {
                let row =
                    row.as_ref().unwrap_or_else(|r| panic!("{shown}: {name}'s row {k}: {r:?}"));
                if otherwise.is_some() {
                    k += 1;
                    continue;
                }
                let want = match expect.respelled.iter().find(|r| r.0 == name && r.1 == k) {
                    Some(&(_, _, respelled)) => respelled.as_bytes(),
                    None => block.rows.get(k).map_or(&b""[..], Vec::as_slice),
                };
                assert_eq!(
                    row.as_bytes(),
                    want,
                    "{shown}: {name}'s row {k}: {row:?} against {:?}",
                    String::from_utf8_lossy(want),
                );
                k += 1;
            }
        }
        if let Some(rows) = otherwise {
            assert_eq!(k, rows, "{shown}: {name}'s row count");
            assert_ne!(k, block.rows.len(), "{shown}: {name} is answered as its COPY now");
        } else {
            assert_eq!(k, block.rows.len(), "{shown}: {name}'s row count");
        }
        count += k;
    }
    count
}

#[test]
fn every_generated_insert_set_reads_as_its_copy_dump_of_one_load_but_for_a_generated_column() {
    let mut held_rows = 0;
    let mut dumps = 0;
    for version in VERSIONS {
        let mut schemas: Vec<_> = std::fs::read_dir(fixtures_root().join(version.to_string()))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        schemas.sort();
        for schema in schemas {
            for set in INSERT_FLAG_SETS {
                let dump = fixture(version, &schema, set);
                if !dump.exists() {
                    continue;
                }
                // timescaledb: TS5 — a `hypercore` chunk's run holds rows its block lacks.
                // timescaledb: TS8 — a root's run from 2.28 holds none of its block's rows.
                let answered_otherwise: Vec<_> = ANSWERED_OTHERWISE
                    .iter()
                    .filter(|a| a.0 == version && schema == "timescaledb")
                    .map(|a| (a.1, a.2))
                    .collect();
                let expect =
                    Expect { answered_otherwise: &answered_otherwise, ..Expect::default() };
                held_rows += held(&dump, &fixture(version, &schema, "default"), &expect);
                dumps += 1;
            }
        }
    }
    // Every set at every major but TimescaleDB's at its 2.28.3 pin.
    assert!(dumps > 150 && held_rows > 50_000, "{dumps} dumps, {held_rows} rows");
}

#[test]
fn every_hand_written_insert_dump_reads_as_its_restore() {
    for name in HAND_WRITTEN_INSERTS {
        let expect = match name {
            "ceiling" => Expect {
                respelled: &[("signed", 0, "1\t1\t1.5e+3"), ("signed", 1, "2\t1.5\t-2.5E-1")],
                ..Expect::default()
            },
            "refused" => Expect {
                refused: &[
                    ("cast", 0, Construct::Cast),
                    ("cast", 1, Construct::Cast),
                    ("expression", 0, Construct::Expression),
                    ("function_call", 0, Construct::FunctionCall),
                    ("insert_select", 0, Construct::Select),
                    ("on_conflict_update", 0, Construct::OnConflict),
                    ("operator", 0, Construct::Operator),
                    ("returning", 0, Construct::Returning),
                    ("with_query", 0, Construct::With),
                ],
                ..Expect::default()
            },
            _ => Expect::default(),
        };
        let (dump, reference) = inserts(name);
        assert!(held(&dump, &reference, &expect) > 0, "{name}");
    }
}
