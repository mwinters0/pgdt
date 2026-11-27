//! Every fixture's runs held to its `COPY` reference's blocks: each run's
//! columns, as [`RunColumns`] settles them, to its block's header, and its
//! tuples to the block's rows, byte for byte, each bare number assigned by
//! its column's class: each generated `INSERT`
//! set to its schema's `default.sql` at the same major, of one load, but a
//! table the server answers otherwise (`ANSWERED_OTHERWISE`) and a float's
//! `-0`, which a restore stores as `0`, and each hand-written dump to the
//! `COPY` dump of its restore — each row within [`RUN_ROW_FACTOR`] times its
//! tuple.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

use pgdt_core::parse_copy_header;
use pgdt_fixtures::{
    HAND_WRITTEN_INSERTS, INSERT_FLAG_SETS, VERSIONS, fixture, fixtures_root, inserts,
};
use pgdt_model::{BlockRecord, DumpMetadata};

use super::*;
use crate::ddl::dump_metadata_from_spans;
use crate::lex::standard_conforming_strings;
use crate::map::Builder;
use crate::scan::{ChunkedScanner, Event, RUN_ROW_FACTOR, ReadOptions, Scanner, StatementStart};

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

/// The DDL an `INSERT` dump declares, read as the map reads it.
pub(crate) fn declared(text: &[u8]) -> DumpMetadata {
    let mut scanner = Scanner::new();
    let mut builder = Builder::new();
    while let Some(event) = scanner.next_event(text, true).unwrap() {
        match event {
            Event::Line(line) => builder.feed_line(&line),
            Event::DollarQuoteEnd(end) => builder.on_dollar_quote_end(end.offset),
            Event::LargeObjectStart(start) => builder.on_large_object_start(start.start_offset),
            Event::LargeObjectEnd(end) => builder.on_large_object_end(end.end_offset),
            Event::RunStart(start) => builder.on_run_start(*start),
            Event::RunEnd(end) => builder.on_run_end(*end, BlockRecord::default()),
            Event::RunTuple(_) | Event::RunStatementEnd(_) => {}
            other => panic!("an `INSERT` dump's {other:?}"),
        }
    }
    dump_metadata_from_spans(&builder.finish(text.len() as u64))
}

/// A run's statements, each tuple transcoded in the run's columns as
/// [`RunColumns`] settles them.
struct Run {
    /// Its columns, once a tuple has founded them.
    columns: Option<RunColumns>,
    /// Whether the DDL declares the table its founding statement names.
    declared: bool,
    statements: Vec<(Statement, Read)>,
    /// Where the line each statement begins on starts.
    lines: Vec<usize>,
}

/// What an `INSERT` dump says of one entry: each statement and what it read,
/// each of its lines handed to the reader alone but for what it holds
/// ([`fed`]).
fn insert_runs(text: &[u8]) -> BTreeMap<Entry, Run> {
    let standard =
        lines(text).find_map(|(_, line)| standard_conforming_strings(line)).unwrap_or(true);
    let metadata = declared(text);
    let database = metadata.database(None);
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
        let mut columns = None;
        let (mut statements, mut starts) = (Vec::new(), Vec::new());
        while text[at..].starts_with(b"INSERT ") || text[at..].starts_with(b"WITH ") {
            starts.push(at);
            let mut settle =
                Settle { database, columns: &mut columns, layout: None, read: Read::default() };
            let statement = fed(&mut reader, text, at, &mut settle);
            assert!(statement.semicolon.is_some(), "an unended statement at {at}");
            at = statement.end;
            // A comment after the `;`, then the line's end.
            let eol = memchr::memchr(b'\n', &text[at..]).map_or(text.len(), |k| at + k);
            let rest = std::str::from_utf8(&text[at..eol]).unwrap().trim_start();
            assert!(rest.is_empty() || rest.starts_with("--"), "{rest:?} after a statement");
            at = eol + 1;
            statements.push((statement, settle.read));
        }
        let declared = founding(&statements).is_some_and(|header| {
            database.is_some_and(|db| db.tables.contains_key(&header.qualified_name()))
        });
        runs.insert(key, Run { columns, declared, statements, lines: starts });
    }
    runs
}

/// The header of a run's founding statement, the first to hand on a tuple.
fn founding(statements: &[(Statement, Read)]) -> Option<&Header> {
    statements.iter().find(|(_, read)| !read.rows.is_empty()).and_then(|(_, r)| r.header.as_ref())
}

/// Hold a run's columns to its `COPY` reference's header: the same names in
/// the same order, but `column1` … `columnN` where neither the DDL nor its
/// first statement names them, each position its first tuple holds `DEFAULT`
/// in left out, and the same set, in any order, where it is written through a
/// partition root.
fn hold_columns(shown: &str, (schema, name): &Entry, run: &Run, block: &Block) {
    let Some(columns) = &run.columns else { return };
    let names = columns.names();
    let header = founding(&run.statements).unwrap();
    if !run.declared && header.columns.is_empty() {
        let read = run.statements.iter().map(|(_, read)| read).find(|r| !r.rows.is_empty());
        let left_out = &read.unwrap().defaults[0];
        let numbered: Vec<_> = (1..=block.columns.len() + left_out.len())
            .filter(|n| !left_out.contains(&(n - 1)))
            .map(|n| format!("column{n}"))
            .collect();
        assert_eq!(names, numbered, "{shown}: {name}'s columns");
    } else if (header.schema.as_deref(), header.table.as_str()) != (Some(schema), name) {
        let sorted = |names: &[String]| {
            let mut names = names.to_vec();
            names.sort();
            names
        };
        assert_eq!(sorted(names), sorted(&block.columns), "{shown}: {name}'s columns");
    } else {
        assert_eq!(names, block.columns, "{shown}: {name}'s columns");
    }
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

/// Whether `row` is `want`, its `COPY` reference's row, field by field, but
/// for a float's `-0`, which `pg_dump` writes bare and a restore stores as the
/// integer constant `0` makes of it: `None` where it is not, and how many
/// such zeros it holds.
fn as_restored(row: &[u8], want: &[u8]) -> Option<usize> {
    let fields = |row: &[u8]| row.split(|&b| b == b'\t').map(<[u8]>::to_vec).collect::<Vec<_>>();
    let (row, want) = (fields(row), fields(want));
    if row.len() != want.len() {
        return None;
    }
    let mut zeros = 0;
    for (field, want) in row.iter().zip(&want) {
        match (field == want, field == b"0" && want == b"-0") {
            (true, _) => {}
            (false, true) => zeros += 1,
            (false, false) => return None,
        }
    }
    Some(zeros)
}

/// The tables TimescaleDB answers `pg_dump`'s `SELECT … FROM ONLY` for
/// otherwise than its `COPY … TO`, by major: a `hypercore` chunk, whose
/// access method reads it the rows its block lacks (TS5), and a hypertable's
/// root, which a planner from 2.28 plans `ONLY` as empty (TS8).
const ANSWERED_OTHERWISE: [(u32, &str, usize); 2] =
    [(15, "_hyper_6_20_chunk", 7), (18, "metrics", 0)];

/// Hold `dump`'s tuples to `reference`'s rows, entry by entry, and each run
/// of no statement to its block ([`hold_statementless`]); how many rows were
/// held, how many float `-0`s they restored as `0`, and how many runs of no
/// statement were held.
fn held(dump: &Path, reference: &Path, expect: &Expect<'_>) -> (usize, usize, usize) {
    let text = std::fs::read(dump).unwrap();
    let runs = insert_runs(&text);
    let blocks = copy_blocks(&std::fs::read(reference).unwrap());
    let shown = dump.display();
    assert_eq!(
        runs.keys().collect::<Vec<_>>(),
        blocks.keys().collect::<Vec<_>>(),
        "{shown}: the entries holding rows",
    );
    let otherwise: Vec<&str> = expect.answered_otherwise.iter().map(|a| a.0).collect();
    let statementless = hold_statementless(&shown.to_string(), &text, &runs, &blocks, &otherwise);
    let mut count = 0;
    let mut zeros = 0;
    for (key, run) in &runs {
        let block = &blocks[key];
        hold_columns(&shown.to_string(), key, run, block);
        let statements = &run.statements;
        let name = key.1.as_str();
        let otherwise = expect.answered_otherwise.iter().find(|a| a.0 == name).map(|a| a.1);
        let mut k = 0;
        for (i, (statement, read)) in statements.iter().enumerate() {
            // A row is within its bound, which a held tuple's is reserved and
            // charged at (`RUN_ROW_FACTOR`).
            for (row, tuple) in read.rows.iter().zip(&read.tuples) {
                let (row, tuple) = (row.as_ref().map_or(0, String::len), tuple.len());
                assert!(
                    row as u64 <= RUN_ROW_FACTOR * tuple as u64,
                    "{shown}: {name}'s statement {i}: a row of {row} bytes from a {tuple}-byte tuple"
                );
            }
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
            for (row, unassigned) in read.rows.iter().zip(&read.unassigned) {
                let row =
                    row.as_ref().unwrap_or_else(|r| panic!("{shown}: {name}'s row {k}: {r:?}"));
                assert_eq!(unassigned, &[] as &[usize], "{shown}: {name}'s row {k}");
                if otherwise.is_some() {
                    k += 1;
                    continue;
                }
                let want = match expect.respelled.iter().find(|r| r.0 == name && r.1 == k) {
                    Some(&(_, _, respelled)) => respelled.as_bytes(),
                    None => block.rows.get(k).map_or(&b""[..], Vec::as_slice),
                };
                zeros += as_restored(row.as_bytes(), want).unwrap_or_else(|| {
                    panic!(
                        "{shown}: {name}'s row {k}: {row:?} against {:?}",
                        String::from_utf8_lossy(want),
                    )
                });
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
    (count, zeros, statementless)
}

#[test]
fn every_generated_insert_set_reads_as_its_copy_dump_of_one_load_but_for_a_generated_column() {
    let mut held_rows = 0;
    let mut zeros = 0;
    let mut dumps = 0;
    let mut statementless = 0;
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
                let (rows, restored, empty) =
                    held(&dump, &fixture(version, &schema, "default"), &expect);
                held_rows += rows;
                zeros += restored;
                statementless += empty;
                dumps += 1;
            }
        }
    }
    // Every set at every major but TimescaleDB's at its 2.28.3 pin, and the
    // `types` and `statistics` schemas' float `-0`s at each.
    assert!(dumps > 150 && held_rows > 50_000, "{dumps} dumps, {held_rows} rows");
    assert!(zeros >= 6 * INSERT_FLAG_SETS.len(), "{zeros} float `-0`s restored");
    assert!(statementless >= dumps, "{statementless} runs of no statement");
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
        assert!(held(&dump, &reference, &expect).0 > 0, "{name}");
    }
}

#[test]
fn a_no_ddl_run_leaves_out_a_generated_column_s_position() {
    let (dump, _) = inserts("data-only");
    let runs = insert_runs(&std::fs::read(dump).unwrap());
    let run = &runs[&("public".to_string(), "generated".to_string())];
    assert!(!run.declared);
    assert_eq!(run.columns.as_ref().unwrap().names(), ["column1", "column3"]);
}

/// A run of no statement the scanner read: the table its start names, and
/// the columns its end lists.
struct Statementless {
    entry: Entry,
    table: String,
    columns: Option<Vec<String>>,
}

/// A tuple's bounds and its row: its text, each field's token position and
/// the fields refused to assign — or, where its row is our shortfall, why.
type Written = (Range<usize>, Result<(String, Vec<usize>, Vec<usize>), Refusal>);

/// A run's first statement a read cannot take and its first holding a `\v`,
/// each by the offset of the line it begins on ([`crate::RunEnd::unread`]),
/// whose number [`scanned`] holds to psql's.
type Findings = (Option<(u64, Construct)>, Option<u64>);

/// What [`scanned`] reads: how many runs read a statement, each tuple and
/// the row written for it, each such run's columns and findings, and each
/// run of no statement.
type Scanned = (usize, Vec<Written>, Vec<(Vec<String>, Findings)>, Vec<Statementless>);

/// What the scanner reads in `text`, through a read loop in `chunk_size`
/// chunks, told what each run's table declares in `metadata` as a mapping
/// pass tells it: how many runs read a statement, each tuple's bounds and the
/// row the scanner wrote for it or why it wrote none, each run's end counting
/// its tuples, and the columns and findings each such run's end lists; and
/// each run of no statement, by the entry whose comment precedes it.
fn scanned(text: &[u8], metadata: &DumpMetadata, chunk_size: usize) -> Scanned {
    let read = ReadOptions::default().with_chunk_size(chunk_size);
    let mut chunked = ChunkedScanner::new(Scanner::new(), text.len() as u64, read);
    let (mut runs, mut tuples, mut since, mut columns) = (0, Vec::new(), 0, Vec::new());
    let (mut started, mut statementless) = (None, Vec::new());
    loop {
        let mut chunk = chunked.next_chunk_of(text).unwrap();
        while let Some(event) = chunk.next_event().unwrap() {
            match event {
                Event::RunStart(start) => {
                    since = tuples.len();
                    let table = start.qualified_name();
                    chunk.declare_run(declared_of(metadata.database(None), &table));
                    started = Some((start.offset, table));
                }
                Event::RunTuple(tuple) => {
                    assert_eq!(tuple.index as usize, tuples.len() - since);
                    let row = chunk.run_row().expect("a tuple's row");
                    let row = row
                        .map(|row| {
                            let text = String::from_utf8(row.raw.to_vec()).unwrap();
                            let fields = row.fields.iter().map(|&at| at as usize).collect();
                            (text, fields, row.refused.to_vec())
                        })
                        .map_err(|unwritten| Refusal {
                            construct: unwritten.construct,
                            at: unwritten.offset as usize,
                        });
                    tuples.push((tuple.offset as usize..tuple.end as usize, row));
                }
                Event::RunEnd(end) => {
                    assert_eq!(end.row_count as usize, tuples.len() - since);
                    let (offset, table) = started.take().unwrap();
                    // A run of no statement is addressed where it ends.
                    if offset == end.end_offset {
                        assert_eq!(end.row_count, 0);
                        assert_eq!((end.unread, end.vertical_tab), (None, None));
                        let entry = entry_before(text, offset as usize);
                        statementless.push(Statementless { entry, table, columns: end.columns });
                    } else {
                        runs += 1;
                        let listed = end.columns.expect("a run of a statement lists columns");
                        // Each named on the line psql numbers its offset on.
                        let offset = |at: StatementStart| {
                            let on = pgdt_model::FileLine::FIRST.past(&text[..at.offset as usize]);
                            assert_eq!(at.line, on, "the line {} begins", at.offset);
                            at.offset
                        };
                        let unread = end.unread.map(|(at, construct)| (offset(at), construct));
                        columns.push((listed, (unread, end.vertical_tab.map(offset))));
                    }
                }
                _ => {}
            }
        }
        if chunked.at_end() {
            return (runs, tuples, columns, statementless);
        }
    }
}

/// Each tuple a statement's reference reading handed on, and the row it
/// wrote.
fn written_by(read: &Read) -> impl Iterator<Item = Written> + '_ {
    let rows = read.rows.iter().zip(&read.fields).zip(&read.unassigned);
    read.tuples.iter().zip(rows).map(|(tuple, ((row, fields), refused))| {
        let row = row.as_ref().map(|row| (row.clone(), fields.clone(), refused.clone()));
        (tuple.clone(), row.map_err(|refusal| *refusal))
    })
}

/// **A run's findings as its statements' reference readings give them**:
/// the line of the first a read cannot take — one the reader refuses, or a
/// tuple of which the transcoder refuses for anything but a `\v` — with its
/// first such construct, and the line of the first a tuple of which it
/// refuses for a `\v`, whose row the scanner writes as v17 reads it
/// (`docs/design/decisions.md`, "D177"). A `WITH … INSERT` opens no
/// run and is none's statement (`KD188`), so it is passed over.
fn findings_of(run: &Run) -> Findings {
    let (mut unread, mut vertical_tab) = (None, None);
    for ((statement, read), &line) in run.statements.iter().zip(&run.lines) {
        if statement.refused.is_some_and(|refusal| refusal.construct == Construct::With) {
            continue;
        }
        let refusals = || read.rows.iter().filter_map(|row| row.as_ref().err());
        let first = refusals()
            .find(|r| r.construct != Construct::VerticalTab)
            .or(statement.refused.as_ref());
        if let Some(refusal) = first {
            unread.get_or_insert((line as u64, refusal.construct));
        }
        if refusals().any(|r| r.construct == Construct::VerticalTab) {
            vertical_tab.get_or_insert(line as u64);
        }
    }
    (unread, vertical_tab)
}

/// The entry whose `-- Data for Name:` line is the last before `at`.
fn entry_before(text: &[u8], at: usize) -> Entry {
    lines(&text[..at]).filter_map(|(_, line)| entry(line)).last().expect("an entry before it")
}

/// **A run of no statement reads as its entry's `COPY` block of no rows**:
/// every entry of `runs` holding no statement is one, its columns those of
/// `blocks`' header — the same set, in any order, where it names a root (I2)
/// — or none where `metadata` declares no table it names, which is
/// then no block (`docs/design/decisions.md`, "D174"). `otherwise` names the
/// tables whose `COPY` holds rows their run does not.
fn hold_statementless(
    shown: &str,
    text: &[u8],
    runs: &BTreeMap<Entry, Run>,
    blocks: &BTreeMap<Entry, Block>,
    otherwise: &[&str],
) -> usize {
    let metadata = declared(text);
    let (_, _, _, statementless) = scanned(text, &metadata, 1 << 16);
    let empty: Vec<&Entry> =
        runs.iter().filter(|(_, run)| run.statements.is_empty()).map(|(key, _)| key).collect();
    let read: Vec<&Entry> = statementless.iter().map(|run| &run.entry).collect();
    assert_eq!(read, empty, "{shown}: the entries holding no statement");
    for Statementless { entry, table, columns } in &statementless {
        let block = &blocks[entry];
        let name = entry.1.as_str();
        if !otherwise.contains(&name) {
            assert!(block.rows.is_empty(), "{shown}: {name}'s block holds rows");
        }
        let declared = metadata.database(None).is_some_and(|db| db.tables.contains_key(table));
        let Some(columns) = columns else {
            assert!(!declared, "{shown}: {name} is declared and lists no columns");
            continue;
        };
        assert!(declared, "{shown}: {name} is declared nowhere and lists columns");
        if *table == format!("{}.{}", entry.0, entry.1) {
            assert_eq!(columns, &block.columns, "{shown}: {name}'s columns");
        } else {
            let sorted = |names: &[String]| {
                let mut names = names.to_vec();
                names.sort();
                names
            };
            assert_eq!(sorted(columns), sorted(&block.columns), "{shown}: {name}'s columns");
        }
    }
    statementless.len()
}

/// The columns a run's block lists: those [`RunColumns`] founded, or where
/// none were, those its table declares but a generated one.
fn listed_by(run: &Run, metadata: &DumpMetadata) -> Vec<String> {
    if let Some(columns) = &run.columns {
        return columns.names().to_vec();
    }
    let Some(header) = run.statements.first().and_then(|(_, read)| read.header.as_ref()) else {
        return Vec::new();
    };
    let declared = declared_of(metadata.database(None), &header.qualified_name());
    declared.as_deref().map(listed).unwrap_or_default()
}

/// **The scanner reads every fixture's runs as the reader reads them**: a
/// run for each entry holding a statement, each tuple at the bounds the
/// reader gives it, wherever the chunks fall — a tuple across lines held
/// across them — each run's columns founded as [`RunColumns`] founds them
/// over what its table declares, and each tuple written as the row the
/// reference reader writes, laid out by its statement's columns, the fields
/// it refuses to assign and each field's offset with it, or refused where
/// that reader's is (`docs/design/decisions.md`, "D33", "D173", "D175").
#[test]
fn the_scanner_reads_every_fixture_s_runs_as_the_reader_reads_them() {
    let mut dumps: Vec<_> = HAND_WRITTEN_INSERTS.iter().map(|name| inserts(name).0).collect();
    for version in VERSIONS {
        for entry in std::fs::read_dir(fixtures_root().join(version.to_string())).unwrap() {
            let schema = entry.unwrap().file_name().into_string().unwrap();
            for set in INSERT_FLAG_SETS {
                dumps.push(fixture(version, &schema, set));
            }
        }
    }
    let mut tuples = 0;
    for dump in dumps.iter().filter(|dump| dump.exists()) {
        let text = std::fs::read(dump).unwrap();
        let metadata = declared(&text);
        let runs = insert_runs(&text);
        let mut want: Vec<Written> = runs
            .values()
            .flat_map(|run| run.statements.iter().flat_map(|(_, read)| written_by(read)))
            .collect();
        want.sort_by_key(|(tuple, _)| tuple.start);
        let mut read: Vec<&Run> = runs.values().filter(|run| !run.statements.is_empty()).collect();
        read.sort_by_key(|run| run.statements[0].0.end);
        let listed: Vec<(Vec<String>, Findings)> =
            read.iter().map(|run| (listed_by(run, &metadata), findings_of(run))).collect();
        for chunk_size in [64, 1 << 16] {
            let shown = format!("{} in {chunk_size}-byte chunks", dump.display());
            let (scanned_runs, got, columns, _) = scanned(&text, &metadata, chunk_size);
            assert_eq!(scanned_runs, read.len(), "{shown}: its runs");
            assert_eq!(got, want, "{shown}: its tuples");
            assert_eq!(columns, listed, "{shown}: its runs' columns and findings");
        }
        tuples += want.len();
    }
    assert!(tuples > 50_000, "{tuples} tuples");
}

/// A run as a mapping pass read it: its block, as the map records it — none
/// for a run resumed, which states no start — its end's checkpoints, and each
/// tuple's bounds, index and row.
struct Mapped {
    block: Option<pgdt_model::Block>,
    checkpoints: Vec<crate::scan::Checkpoint>,
    tuples: Vec<ResumedTuple>,
}

/// A tuple's `(`, the byte past its `)`, its index and its row as text, or
/// why it has none.
type ResumedTuple = (u64, u64, u64, String);

/// The runs `chunked` reads to its end, told what each run's table declares
/// in `metadata`, each holding the tuples it hands out before the index
/// `stop` names, or all of them.
fn read_runs(
    mut chunked: ChunkedScanner,
    text: &[u8],
    metadata: &DumpMetadata,
    stop: Option<u64>,
) -> Vec<Mapped> {
    let (mut runs, mut started, mut tuples) = (Vec::new(), None, Vec::new());
    loop {
        let mut chunk = chunked.next_chunk_of(text).unwrap();
        while let Some(event) = chunk.next_event().unwrap() {
            match event {
                Event::RunStart(start) => {
                    let table = start.qualified_name();
                    chunk.declare_run(declared_of(metadata.database(None), &table));
                    started = Some(*start);
                }
                Event::RunTuple(tuple) => {
                    if stop.is_some_and(|stop| tuple.index >= stop) {
                        runs.push(Mapped { block: None, checkpoints: Vec::new(), tuples });
                        return runs;
                    }
                    let row = match chunk.run_row().expect("a tuple's row") {
                        Ok(row) => format!("{:?} {:?} {:?}", row.raw, row.fields, row.refused),
                        Err(unwritten) => format!("{unwritten:?}"),
                    };
                    tuples.push((tuple.offset, tuple.end, tuple.index, row));
                }
                Event::RunEnd(end) => {
                    let tuples = std::mem::take(&mut tuples);
                    let Some(start) = started.take() else {
                        // A resumed run states its end and no start.
                        runs.push(Mapped { block: None, checkpoints: Vec::new(), tuples });
                        continue;
                    };
                    let Some(columns) = end.columns.clone() else { continue };
                    let block = pgdt_model::Block {
                        syntax: pgdt_model::RowSyntax::Insert { strings: start.strings },
                        header: pgdt_core::BlockHeader {
                            schema: start.schema.clone(),
                            table: start.table.clone(),
                            columns,
                        },
                        partition_root: None,
                        address: pgdt_model::BlockAddress {
                            header_offset: start.offset,
                            line: start.line,
                            data_offset: start.offset,
                            terminator_offset: end.end_offset,
                            end_offset: end.end_offset,
                        },
                        record: Default::default(),
                    };
                    let checkpoints = end.checkpoints.clone();
                    runs.push(Mapped { block: Some(block), checkpoints, tuples });
                }
                _ => {}
            }
        }
        if chunked.at_end() {
            return runs;
        }
    }
}

/// **Every fixture's runs resume at each of their checkpoints as they were
/// read** (`docs/design/decisions.md`, "D181"): the checkpoints are the
/// first tuple in each window of the run's data but the run's first, each a
/// tuple's `(` with its statement's head ending at `VALUES`, or a `DEFAULT
/// VALUES` statement's start with a head of none, on the line psql numbers
/// it, at its index; and a scanner resumed there, told what the run's table
/// declares and handed that head, hands out each tuple up to the next
/// checkpoint at the bounds, index and row the run's forward read gave it,
/// wherever the chunks fall — a resumed statement's columns laid out as its
/// first tuple laid them, in the run's order.
#[test]
fn every_fixture_run_resumes_at_each_checkpoint_as_it_was_read() {
    let mut dumps: Vec<_> = HAND_WRITTEN_INSERTS.iter().map(|name| inserts(name).0).collect();
    for version in VERSIONS {
        for entry in std::fs::read_dir(fixtures_root().join(version.to_string())).unwrap() {
            let schema = entry.unwrap().file_name().into_string().unwrap();
            for set in INSERT_FLAG_SETS {
                dumps.push(fixture(version, &schema, set));
            }
        }
    }
    let mut resumed = 0;
    for dump in dumps.iter().filter(|dump| dump.exists()) {
        let text = std::fs::read(dump).unwrap();
        let metadata = declared(&text);
        for (spacing, chunk_size) in [(1u64, 4096), (512, 64)] {
            let shown = format!("{} at spacing {spacing}", dump.display());
            let read = crate::scan::with_checkpoint_spacing(
                ReadOptions::default().with_chunk_size(chunk_size),
                spacing,
            );
            let whole = ChunkedScanner::new(Scanner::new(), text.len() as u64, read);
            for run in read_runs(whole, &text, &metadata, None) {
                let Some(block) = &run.block else {
                    unreachable!("a run read whole states its start")
                };
                let (data, line) = (block.address.data_offset, block.address.line);
                let window = |offset: u64| (offset - data) / spacing;
                let firsts: Vec<u64> = (1..run.tuples.len())
                    .filter(|&i| window(run.tuples[i].0) != window(run.tuples[i - 1].0))
                    .map(|i| i as u64)
                    .collect();
                let rows: Vec<u64> = run.checkpoints.iter().map(|c| c.row).collect();
                assert_eq!(rows, firsts, "{shown}: the first tuple in each window");
                let stops = run.checkpoints.iter().skip(1).map(|c| Some(c.row)).chain([None]);
                for (checkpoint, stop) in run.checkpoints.iter().zip(stops) {
                    let at = checkpoint.offset as usize;
                    let on = pgdt_model::FileLine::FIRST.past(&text[..at]);
                    assert_eq!(checkpoint.line, on, "{shown}: the line {at} is on");
                    let kept = checkpoint.in_block(data, line);
                    let from = checkpoint.statement as usize;
                    let head = &text[from..from + kept.head as usize];
                    if kept.head == 0 {
                        assert_eq!(from, at, "{shown}: a `DEFAULT VALUES` checkpoint at {at}");
                        let statement = text[at..].trim_ascii_start().to_ascii_uppercase();
                        assert!(statement.starts_with(b"INSERT INTO"), "{shown}: {at}");
                        let to = statement.iter().position(|&b| b == b';').unwrap();
                        let default = statement[..to].windows(14).any(|w| w == b"DEFAULT VALUES");
                        assert!(default, "{shown}: {at}");
                    } else {
                        assert_eq!(text[at], b'(', "{shown}: a checkpoint at {at}");
                        let values = head.to_ascii_uppercase().ends_with(b"VALUES");
                        assert!(values, "{shown}: {at}'s head");
                    }
                    let declared =
                        declared_of(metadata.database(None), &block.header.qualified_name());
                    let scanner = Scanner::resume_in_run(
                        (&block.header, &block.address, block.syntax),
                        &kept,
                        declared,
                        head,
                    )
                    .unwrap_or_else(|| panic!("{shown}: no resume at {at}"));
                    let end = block.address.end_offset;
                    let chunked = ChunkedScanner::new(scanner, end, read);
                    let got = read_runs(chunked, &text[..end as usize], &metadata, stop);
                    let row = checkpoint.row as usize;
                    let end = stop.map_or(run.tuples.len(), |stop| stop as usize);
                    assert_eq!(got.len(), 1, "{shown}: one run resumed at {at}");
                    assert_eq!(got[0].tuples, run.tuples[row..end], "{shown}: resumed at {at}");
                    resumed += 1;
                }
            }
        }
    }
    assert!(resumed > 50_000, "{resumed} checkpoints resumed at");
}

/// When a run's reader says its rows are not written, as a mapping pass
/// whose recorder reads none says it (`ChunkEvents::write_run_rows`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    /// Never: every row is written.
    Never,
    /// At its start, before its first line is read, so no row is written.
    AtStart,
    /// At its first tuple, as the forward pass says it: its first line's
    /// rows are written, and the rest checked.
    AtFirstTuple,
}

/// A tuple as a reader of no row sees it: its `(`, the byte past its `)`,
/// its index, and the field holding its row's `\v` — `None` for one checked,
/// which has no row — or why it has no row.
type Checked = (u64, u64, u64, std::result::Result<Option<u64>, crate::scan::Unwritten>);

/// Every run `text` holds, read in `chunk_size` chunks, told what its table
/// declares in `metadata` and, as `says` says, that its rows are not
/// written: each tuple as [`Checked`] has it, and the run's end.
fn checked(
    text: &[u8],
    metadata: &DumpMetadata,
    chunk_size: usize,
    says: Says,
) -> Vec<(Vec<Checked>, crate::scan::RunEnd)> {
    let read = ReadOptions::default().with_chunk_size(chunk_size);
    let mut chunked = ChunkedScanner::new(Scanner::new(), text.len() as u64, read);
    let (mut runs, mut tuples) = (Vec::new(), Vec::new());
    loop {
        let mut chunk = chunked.next_chunk_of(text).unwrap();
        while let Some(event) = chunk.next_event().unwrap() {
            match event {
                Event::RunStart(start) => {
                    let table = start.qualified_name();
                    chunk.declare_run(declared_of(metadata.database(None), &table));
                    if says == Says::AtStart {
                        chunk.write_run_rows(false);
                    }
                }
                Event::RunTuple(tuple) => {
                    let row = match chunk.run_row() {
                        Some(Ok(row)) if says == Says::AtStart => panic!("a row written: {row:?}"),
                        Some(row) => row.map(|row| row.vertical_tab),
                        None if says == Says::Never => panic!("a written tuple's row"),
                        None => Ok(None),
                    };
                    tuples.push((tuple.offset, tuple.end, tuple.index, row));
                    if says == Says::AtFirstTuple && tuple.index == 0 {
                        chunk.write_run_rows(false);
                    }
                }
                Event::RunEnd(end) => runs.push((std::mem::take(&mut tuples), *end)),
                _ => {}
            }
        }
        if chunked.at_end() {
            return runs;
        }
    }
}

/// **A run whose reader reads no row is checked as it would be written**
/// (`docs/design/decisions.md`, "D193"): every fixture's runs, told from
/// their start or, as a mapping pass tells them, from their first tuple
/// that no row is read, hand out each tuple at the bounds and index, with
/// the refusal, that writing every row gives, wherever the chunks fall, a
/// tuple checked and not refused having no row, and end as they do written — the first statement a read
/// cannot take and the first holding a `\v`, the largest row excess, the
/// checkpoints, the longest hold and the columns. No fixture holds a `\v`
/// or a row past twice its tuple, which
/// `a_run_whose_reader_reads_no_row_is_checked_as_it_would_be_written` holds.
#[test]
fn every_fixture_run_is_checked_as_it_is_written() {
    let mut dumps: Vec<_> = HAND_WRITTEN_INSERTS.iter().map(|name| inserts(name).0).collect();
    for version in VERSIONS {
        for entry in std::fs::read_dir(fixtures_root().join(version.to_string())).unwrap() {
            let schema = entry.unwrap().file_name().into_string().unwrap();
            for set in INSERT_FLAG_SETS {
                dumps.push(fixture(version, &schema, set));
            }
        }
    }
    let (mut tuples, mut unread) = (0, 0);
    for dump in dumps.iter().filter(|dump| dump.exists()) {
        let text = std::fs::read(dump).unwrap();
        let metadata = declared(&text);
        for chunk_size in [64, 1 << 16] {
            let shown = format!("{} in {chunk_size}-byte chunks", dump.display());
            let written = checked(&text, &metadata, chunk_size, Says::Never);
            for says in [Says::AtStart, Says::AtFirstTuple] {
                let got = checked(&text, &metadata, chunk_size, says);
                assert_eq!(got, written, "{shown}, said {says:?}");
            }
            if chunk_size == 64 {
                tuples += written.iter().map(|(tuples, _)| tuples.len()).sum::<usize>();
                unread += written.iter().filter(|(_, end)| end.unread.is_some()).count();
            }
        }
    }
    assert!(tuples > 50_000, "{tuples} tuples");
    assert!(unread > 0, "{unread} runs holding an unread statement");
}
