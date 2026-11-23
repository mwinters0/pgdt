//! **An `INSERT` run, read by the scanner** (`docs/design/decisions.md`,
//! "D33"): its statements' lines handed to the tuple reader, which says
//! where each tuple and each statement ends and what of a statement it still
//! holds, which the scanner keeps unconsumed (D173).
//!
//! A run starts at a line opening `INSERT INTO <table>` where no statement is
//! in flight, and goes on while each statement after it restates the table,
//! blank lines between them absorbed. It ends at a line between statements
//! that does not, and, as the map closes a statement its producer left
//! without a `;` (D172), at a line beginning between tokens that opens with
//! `--`, is a `COPY` header or a bare `BEGIN;`, or at the file's end.

use std::collections::VecDeque;
use std::ops::Range;

use crate::ddl::parse_qualified_name;
use crate::insert::{Header, InsertReader, Tuple, Tuples};
use crate::lex::is_space;

/// The start of an `INSERT` run: the line opening its first statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunStart {
    /// The table that statement's `INSERT INTO` names, schema-qualified
    /// where it is, as the DDL's keys spell it.
    pub table: String,
    /// Absolute file offset of the line's first byte, the `I` of `INSERT`.
    pub offset: u64,
}

/// One tuple of an `INSERT` run, once the reader has read its `)`: a
/// `VALUES` list's `( … )`, or the row `DEFAULT VALUES` inserts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunTuple {
    /// Absolute file offset of its `(`, or of `DEFAULT VALUES`'s `DEFAULT`.
    pub offset: u64,
    /// Absolute file offset just past its `)`, or past `VALUES`.
    pub end: u64,
    /// Zero-based index of the tuple within its run.
    pub index: u64,
}

/// The end of an `INSERT` run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunEnd {
    /// Absolute file offset just past the last line it read.
    pub end_offset: u64,
    /// The tuples it handed on: each statement's, a statement the reader
    /// refuses counting those before the token refusing it.
    pub row_count: u64,
}

const INSERT_INTO: &[u8] = b"INSERT INTO ";

/// The table a line opening `INSERT INTO <table>` targets, and the bytes
/// through the name as its text spells them — `None` for any other line.
/// `pg_dump`'s `dumpTableData_insert` writes exactly this casing, at the
/// line's first byte.
pub(super) fn run_target(line: &[u8]) -> Option<(String, Box<[u8]>)> {
    let rest = line.strip_prefix(INSERT_INTO)?;
    let text = String::from_utf8_lossy(rest);
    let (name, consumed) = parse_qualified_name(&text)?;
    // The text's bytes, which are the line's where it is valid UTF-8, and
    // never match a line holding invalid UTF-8 there, whose name
    // `continues` parses again.
    let prefix = [INSERT_INTO, &text.as_bytes()[..consumed]].concat();
    Some((name, prefix.into()))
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
    /// Tuples a line closed not yet handed out: each one's `(` and the byte
    /// past its `)`.
    closed: VecDeque<(u64, u64)>,
    /// Just past the last line it read.
    pub end: u64,
}

/// A statement's tuples, queued as the reader closes them.
struct Closing<'q>(&'q mut VecDeque<(u64, u64)>);

impl Tuples for Closing<'_> {
    fn header(&mut self, _: &Header) {}

    fn tuple(&mut self, tuple: &Tuple<'_>) {
        self.0.push_back((tuple.start as u64, tuple.end as u64));
    }
}

impl Run {
    /// A run of `table`, its first line opening with `prefix`, read under
    /// the dump's `standard_conforming_strings` (I50).
    pub fn new(table: String, prefix: Box<[u8]>, standard_strings: bool) -> Self {
        Self {
            table,
            prefix,
            reader: InsertReader::new(standard_strings),
            tuples: 0,
            closed: VecDeque::new(),
            end: 0,
        }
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
        // The byte after the prefix ends the identifier, or `INSERT INTO t`
        // would match a line targeting `t2`.
        let restated = line.starts_with(&self.prefix)
            && line.get(self.prefix.len()).is_some_and(|b| b.is_ascii_whitespace() || *b == b'(');
        restated || run_target(line).is_some_and(|(table, _)| table == self.table)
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
    pub fn read(&mut self, buf: &[u8], base: u64, line: Range<u64>, begins: bool) {
        let (base, end) = (base as usize, line.end as usize);
        let mut from = line.start as usize;
        if begins {
            self.reader.begin(from);
        }
        while let Some(statement) =
            self.reader.line(buf, base, from..end, &mut Closing(&mut self.closed))
        {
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

    /// The next tuple a line closed, not yet handed out, as its event.
    pub fn next_tuple(&mut self) -> Option<RunTuple> {
        let (offset, end) = self.closed.pop_front()?;
        let index = self.tuples;
        self.tuples += 1;
        Some(RunTuple { offset, end, index })
    }
}
