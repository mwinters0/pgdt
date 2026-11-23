//! **An `INSERT` run, read by the scanner** (`docs/design/decisions.md`,
//! "D33"): its statements' lines handed to the tuple reader, which says
//! where each tuple and each statement ends and what of a statement it still
//! holds, which the scanner keeps unconsumed (D173).
//!
//! A run starts at a line opening `INSERT INTO <table>` where no statement is
//! in flight — read once its start is handed out, so its reader may first say
//! what its table declares
//! ([`ChunkEvents::declare_run`](crate::ChunkEvents::declare_run)), which its
//! columns are founded over at its first tuple ([`RunColumns`]) — and goes on
//! while each statement after it restates the table, blank lines between them
//! absorbed. It ends at a line between statements
//! that does not, and, as the map closes a statement its producer left
//! without a `;` (D172), at a line beginning between tokens that opens with
//! `--`, is a `COPY` header or a bare `BEGIN;`, or at the file's end.
//!
//! **Each tuple is written as its block's row** as the reader closes it, in
//! the run's columns ([`RunColumns::transcode`]), the scanner holding the
//! row a [`RunTuple`] stands for where a `COPY` row lends its line from its
//! chunk ([`RunRow`]; `docs/design/decisions.md`, "D175").
//!
//! **A `TABLE DATA` entry no statement follows is a run of no rows**
//! ([`Entry`]), as `pg_dump --inserts` writes a table holding none
//! (`docs/design/decisions.md`, "D174").

use std::collections::VecDeque;
use std::ops::Range;

use crate::ddl::parse_qualified_parts;
use crate::insert::{
    DeclaredColumn, Header, InsertReader, Layout, Refusal, RunColumns, Tuple, Tuples, listed,
};
use crate::lex::{is_space, opens_with_line_comment};
use crate::map::{parse_toc_header_line, partition_root_marker};

/// The start of an `INSERT` run: the line opening its first statement, which
/// the scanner reads after handing this out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunStart {
    /// The schema qualifying the table that statement's `INSERT INTO`
    /// names, where it names one.
    pub schema: Option<String>,
    /// The table, unquoted and case-folded as a `COPY` header's is.
    pub table: String,
    /// Absolute file offset of the line's first byte, the `I` of `INSERT`,
    /// or, for a run of no statement, just past its entry's last comment
    /// line (`Entry`).
    pub offset: u64,
}

impl RunStart {
    /// `schema.table`, or the table alone, as the DDL's keys spell it.
    pub fn qualified_name(&self) -> String {
        qualified(self.schema.as_deref(), &self.table)
    }
}

/// One tuple of an `INSERT` run, once the reader has read its `)`: a
/// `VALUES` list's `( … )`, or the row `DEFAULT VALUES` inserts. The row the
/// scanner wrote for it is [`Scanner::run_row`](crate::Scanner::run_row)'s
/// until the next event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunTuple {
    /// Absolute file offset of its `(`, or of `DEFAULT VALUES`'s `DEFAULT`.
    pub offset: u64,
    /// Absolute file offset just past its `)`, or past `VALUES`.
    pub end: u64,
    /// Zero-based index of the tuple within its run.
    pub index: u64,
}

/// **The row the scanner wrote for an `INSERT` run's tuple**: its fields in
/// the run's columns as one `COPY`-text row, so a reader of a block's rows
/// reads it as it reads a `COPY` row's line, and where each field came from
/// in the file, which no position in the row says
/// (`docs/design/roadmap-P8-inserts.md`, "How a tuple reaches the
/// pipeline").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunRow<'s> {
    /// The fields, tab-separated, each escaped as `COPY TO` escapes it, a
    /// `NULL` as `\N`, and no newline: what a `COPY` row's
    /// [`Row::raw`](crate::Row::raw) holds.
    pub raw: &'s [u8],
    /// Absolute file offset of each field's token, a sign and a literal's
    /// prefix included, one per column in the run's order.
    pub fields: &'s [u64],
    /// The index in the row of each field PostgreSQL refuses to assign — a
    /// bare number its column's type takes from no constant, or one past
    /// what its cast takes — written as spelled, which its column's input
    /// may read, so its reader refuses it by this and not by decoding it.
    pub refused: &'s [usize],
}

/// The end of an `INSERT` run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunEnd {
    /// Absolute file offset just past the last line it read.
    pub end_offset: u64,
    /// The tuples it handed on: each statement's, a statement the reader
    /// refuses counting those before the token refusing it.
    pub row_count: u64,
    /// The columns it lists, as a `COPY` of its table would list them: those
    /// its first tuple founded — the first of a statement whose columns are
    /// not refused — or where none did, those its table declares but a
    /// generated one, or none where it was declared none. `None` for a run of
    /// no statement whose table is declared nowhere, which has no columns to
    /// give and so is no block (D174).
    pub columns: Option<Vec<String>>,
}

const INSERT_INTO: &[u8] = b"INSERT INTO ";

/// `schema.table`, or `table` where no schema qualifies it.
fn qualified(schema: Option<&str>, table: &str) -> String {
    match schema {
        Some(schema) => format!("{schema}.{table}"),
        None => table.to_owned(),
    }
}

/// The run a line opening `INSERT INTO <table>` at `offset` starts, and the
/// bytes through the name as its text spells them — `None` for any other
/// line. `pg_dump`'s `dumpTableData_insert` writes exactly this casing, at
/// the line's first byte.
pub(super) fn run_target(line: &[u8], offset: u64) -> Option<(RunStart, Box<[u8]>)> {
    let rest = line.strip_prefix(INSERT_INTO)?;
    let text = String::from_utf8_lossy(rest);
    let ((schema, table), consumed) = parse_qualified_parts(&text)?;
    // The text's bytes, which are the line's where it is valid UTF-8, and
    // never match a line holding invalid UTF-8 there, whose name
    // `continues` parses again.
    let prefix = [INSERT_INTO, &text.as_bytes()[..consumed]].concat();
    Some((RunStart { schema, table, offset }, prefix.into()))
}

/// **A `TABLE DATA` entry's comment that no statement has followed yet**
/// (I3): once its entry ends with none, the start of a run of no rows, its
/// columns those its table declares (`docs/design/decisions.md`, "D174").
/// `pg_dump --inserts` writes a table holding no rows as its entry's comment
/// alone (I100), where a `COPY` dump writes a header and `\.`.
///
/// The entry's comment block runs to its first blank line, a partition-root
/// marker after it the entry's own (I2); a `--` line after that opens the
/// next comment, and a meta-command (`\connect`, `\unrestrict`) or the
/// file's end follows the dump, each ending the entry with no statement. Any
/// other line — an `INSERT` opening its run, a `COPY` header, or a statement
/// between the entry and its data (I31) — follows it, and no run of no rows
/// is.
#[derive(Debug)]
pub(super) struct Entry {
    /// The table its `Name:` and `Schema:` fields name, or the root its
    /// partition-root marker names, as a `COPY` header through the root
    /// names it.
    schema: Option<String>,
    table: String,
    /// Just past its last comment line, the marker's where it has one:
    /// where its run of no rows is addressed.
    after: u64,
    /// Whether a blank line has closed its comment block.
    closed: bool,
}

/// What a line between tokens, no statement in flight, is to an [`Entry`].
pub(super) enum Entered {
    /// Its comment's, or a blank line.
    Within,
    /// It ends the entry, no statement having followed: its run of no rows
    /// starts here, the line read after it.
    Ends(RunStart),
    /// A statement follows the entry, which is no run of no rows.
    Followed,
}

const DATA_FOR_NAME: &[u8] = b"-- Data for Name: ";

impl Entry {
    /// The entry a line opens, `end` just past it: a `TABLE DATA` entry's
    /// `-- Data for Name:` line, `None` for any other.
    pub fn opened(line: &[u8], end: u64) -> Option<Self> {
        if !line.starts_with(DATA_FOR_NAME) {
            return None;
        }
        let toc = parse_toc_header_line(&String::from_utf8_lossy(line))?;
        (toc.kind == "TABLE DATA").then_some(Self {
            schema: toc.schema,
            table: toc.name,
            after: end,
            closed: false,
        })
    }

    /// Read `line`, which begins between tokens with no statement in flight,
    /// `end` just past it.
    pub fn next(&mut self, line: &[u8], end: u64) -> Entered {
        if Run::blank(line) {
            self.closed = true;
            return Entered::Within;
        }
        if opens_with_line_comment(line) {
            let text = String::from_utf8_lossy(line);
            if let Some(root) = partition_root_marker(text.trim()) {
                if let Some(((schema, table), _)) = parse_qualified_parts(&root) {
                    (self.schema, self.table) = (schema, table);
                }
                self.after = end;
                return Entered::Within;
            }
            if !self.closed {
                self.after = end;
                return Entered::Within;
            }
            return Entered::Ends(self.start());
        }
        if line.trim_ascii_start().starts_with(b"\\") {
            return Entered::Ends(self.start());
        }
        Entered::Followed
    }

    /// Its run of no rows' start, where no statement followed it to the
    /// file's end.
    pub fn start(&self) -> RunStart {
        RunStart { schema: self.schema.clone(), table: self.table.clone(), offset: self.after }
    }
}

/// The `INSERT` run a scanner is reading.
#[derive(Debug)]
pub(super) struct Run {
    pub table: String,
    /// The `INSERT INTO <table>` bytes its first line opens with, which a
    /// line restating them byte for byte continues it with, its name not
    /// parsed again.
    prefix: Box<[u8]>,
    reader: InsertReader,
    /// Tuples handed out as events.
    pub tuples: u64,
    /// Tuples a line closed not yet handed out.
    closed: VecDeque<Closed>,
    /// The rows written for the tuples the line last read closed.
    written: Written,
    /// Where the row of the tuple last handed out lies in `written`, `None`
    /// where none was written.
    current: Option<WrittenAt>,
    /// Its columns, founded at its first tuple, and the statement in
    /// flight's layout.
    founding: Founding,
    /// Just past the last line it read.
    pub end: u64,
    /// Whether it is an [`Entry`]'s run of no statement.
    statementless: bool,
}

/// A tuple a line closed: its `(`, the byte past its `)`, and its row.
#[derive(Debug)]
struct Closed {
    offset: u64,
    end: u64,
    row: Option<WrittenAt>,
}

/// The rows a run wrote for the tuples one line closed, end to end.
#[derive(Debug, Default)]
struct Written {
    row: Vec<u8>,
    fields: Vec<u64>,
    refused: Vec<usize>,
}

/// Where one tuple's row lies in a run's [`Written`].
#[derive(Debug, Clone)]
struct WrittenAt {
    row: Range<usize>,
    fields: Range<usize>,
    refused: Range<usize>,
}

impl Written {
    /// Write `tuple`, of a statement laid out as `layout`, as a row in
    /// `run`'s columns, and say where it lies — `None`, nothing written,
    /// where its row is our shortfall ([`RunColumns::transcode`]).
    fn write(&mut self, run: &RunColumns, layout: &Layout, tuple: &Tuple<'_>) -> Option<WrittenAt> {
        let (row, fields, refused) = (self.row.len(), self.fields.len(), self.refused.len());
        if run.transcode(layout, tuple, &mut self.row, &mut self.refused).is_err() {
            self.row.truncate(row);
            self.refused.truncate(refused);
            return None;
        }
        self.fields.extend(layout.fields(tuple).map(|at| at as u64));
        Some(WrittenAt {
            row: row..self.row.len(),
            fields: fields..self.fields.len(),
            refused: refused..self.refused.len(),
        })
    }

    /// The row written at `at`.
    fn at(&self, at: &WrittenAt) -> RunRow<'_> {
        RunRow {
            raw: &self.row[at.row.clone()],
            fields: &self.fields[at.fields.clone()],
            refused: &self.refused[at.refused.clone()],
        }
    }

    fn clear(&mut self) {
        self.row.clear();
        self.fields.clear();
        self.refused.clear();
    }
}

/// **A run's columns, founded at its first tuple** over what its table
/// declares, as [`RunColumns::found`] founds them — at the next statement's
/// where a statement's columns are refused, as a restore inserts that one's —
/// and each statement's layout in them, settled at its own first tuple.
#[derive(Debug, Default)]
struct Founding {
    /// What the run's reader said its table declares
    /// ([`Run::declare`]), `None` where it declares no such table.
    declared: Option<Vec<DeclaredColumn>>,
    /// The header of the statement in flight, until its first tuple settles
    /// its layout.
    header: Option<Header>,
    /// The columns a tuple founded.
    columns: Option<RunColumns>,
    /// The statement in flight's layout in the run's columns, once its first
    /// tuple has settled it: refused where its columns are not the run's,
    /// or where it founds none.
    layout: Option<Result<Layout, Refusal>>,
}

impl Founding {
    /// A statement's header was read: its layout is settled afresh.
    fn header(&mut self, header: &Header) {
        self.header = Some(header.clone());
        self.layout = None;
    }

    /// Settle the layout of the statement `tuple` is of at its first tuple,
    /// founding the run's columns there where none are yet.
    fn settle(&mut self, tuple: &Tuple<'_>) {
        if self.layout.is_some() {
            return;
        }
        let Some(header) = self.header.take() else { return };
        let layout = match &self.columns {
            Some(run) => run.layout(&header, tuple),
            None => {
                RunColumns::found(self.declared.as_deref(), &header, tuple).map(|(run, layout)| {
                    self.columns = Some(run);
                    layout
                })
            }
        };
        self.layout = Some(layout);
    }

    /// The row `tuple` is written as, in `written`, at the layout its
    /// statement settled.
    fn write(&mut self, tuple: &Tuple<'_>, written: &mut Written) -> Option<WrittenAt> {
        self.settle(tuple);
        match (&self.columns, &self.layout) {
            (Some(run), Some(Ok(layout))) => written.write(run, layout, tuple),
            _ => None,
        }
    }

    /// The columns the run lists ([`RunEnd::columns`]).
    fn names(&self) -> Vec<String> {
        match &self.columns {
            Some(run) => run.names().to_vec(),
            None => self.declared.as_deref().map(listed).unwrap_or_default(),
        }
    }
}

/// A statement's tuples, each written as its row and queued as the reader
/// closes it, the first founding the run's columns.
struct Closing<'q> {
    closed: &'q mut VecDeque<Closed>,
    written: &'q mut Written,
    founding: &'q mut Founding,
}

impl Tuples for Closing<'_> {
    fn header(&mut self, header: &Header) {
        self.founding.header(header);
    }

    fn tuple(&mut self, tuple: &Tuple<'_>) {
        let row = self.founding.write(tuple, self.written);
        self.closed.push_back(Closed { offset: tuple.start as u64, end: tuple.end as u64, row });
    }
}

impl Run {
    /// A run of `start`'s table, its first line opening with `prefix`, read
    /// under the dump's `standard_conforming_strings` (I50).
    pub fn new(start: &RunStart, prefix: Box<[u8]>, standard_strings: bool) -> Self {
        Self {
            table: start.qualified_name(),
            prefix,
            reader: InsertReader::new(standard_strings),
            tuples: 0,
            closed: VecDeque::new(),
            written: Written::default(),
            current: None,
            founding: Founding::default(),
            end: 0,
            statementless: false,
        }
    }

    /// The run of no statement an [`Entry`] ended with, at `start`: its
    /// lines are the next entry's, so it ends at the first it reads.
    pub fn without_statement(start: &RunStart) -> Self {
        let run = Self::new(start, Box::default(), true);
        Self { end: start.offset, statementless: true, ..run }
    }

    /// Say what its table declares, `None` where the DDL declares no such
    /// table: what its columns are founded over. Said before its first line
    /// is read, which founds none before it.
    pub fn declare(&mut self, declared: Option<Vec<DeclaredColumn>>) {
        debug_assert!(self.tuples == 0 && self.closed.is_empty(), "declared after a tuple");
        self.founding.declared = declared;
    }

    /// The columns it lists ([`RunEnd::columns`]).
    pub fn columns(&self) -> Option<Vec<String>> {
        let undeclared = self.statementless && self.founding.declared.is_none();
        (!undeclared).then(|| self.founding.names())
    }

    /// Whether a statement is in flight: a token of one read since the last
    /// `;`, or a region left open past it.
    pub fn in_statement(&self) -> bool {
        self.reader.in_flight() || self.reader.in_quote()
    }

    /// Whether `line`, between statements, holds no token: absorbed, as
    /// psql collects nothing ahead of a statement's first (I96).
    pub fn blank(line: &[u8]) -> bool {
        line.iter().all(|&b| is_space(b))
    }

    /// Whether `line`, between statements, continues the run: it opens
    /// `INSERT INTO` this run's table.
    pub fn continues(&self, line: &[u8]) -> bool {
        if self.statementless {
            return false;
        }
        // The byte after the prefix ends the identifier, or `INSERT INTO t`
        // would match a line targeting `t2`.
        let restated = line.starts_with(&self.prefix)
            && line.get(self.prefix.len()).is_some_and(|b| b.is_ascii_whitespace() || *b == b'(');
        restated
            || run_target(line, 0).is_some_and(|(start, _)| start.qualified_name() == self.table)
    }

    /// Whether a line mid-statement begins between tokens, where a `--`
    /// line, a `COPY` header or `BEGIN;` ends the run.
    pub fn between_tokens(&self) -> bool {
        !self.reader.in_quote()
    }

    /// Read the run's next line, at file offsets `line`, its LF excluded,
    /// out of `buf`, whose first byte is at `base` and which holds every byte
    /// [`held_from`](Self::held_from) says: a statement's first line where
    /// `begins`. A statement after a `;` on the line is read from there.
    /// The tuples the line before closed have all been handed out, so the
    /// rows written for them are dropped.
    pub fn read(&mut self, buf: &[u8], base: u64, line: Range<u64>, begins: bool) {
        debug_assert!(self.closed.is_empty(), "a line read before its last's tuples went out");
        self.written.clear();
        self.current = None;
        let (base, end) = (base as usize, line.end as usize);
        let mut from = line.start as usize;
        if begins {
            self.reader.begin(from);
        }
        let mut closing = Closing {
            closed: &mut self.closed,
            written: &mut self.written,
            founding: &mut self.founding,
        };
        while let Some(statement) = self.reader.line(buf, base, from..end, &mut closing) {
            if statement.end >= end {
                break;
            }
            from = statement.end;
            self.reader.begin(from);
        }
    }

    /// The first byte the next buffer must hold: the statement in flight's,
    /// or a tuple's, as the reader says — none between statements.
    pub fn held_from(&self) -> Option<u64> {
        self.in_statement().then(|| self.reader.held_from()).flatten().map(|at| at as u64)
    }

    /// The next tuple a line closed, not yet handed out, as its event, its
    /// row then [`row`](Self::row)'s.
    pub fn next_tuple(&mut self) -> Option<RunTuple> {
        let Closed { offset, end, row } = self.closed.pop_front()?;
        let index = self.tuples;
        self.tuples += 1;
        self.current = row;
        Some(RunTuple { offset, end, index })
    }

    /// The row written for the tuple last handed out, `None` where its row
    /// is our shortfall or none was handed out since the last line.
    pub fn row(&self) -> Option<RunRow<'_>> {
        self.current.as_ref().map(|at| self.written.at(at))
    }
}
