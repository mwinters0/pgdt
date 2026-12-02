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
//! the run's columns ([`RunColumns::transcode`]) — or only checked, where its
//! reader reads no row, which then has none ("D193") — the scanner holding the
//! row a [`RunTuple`] stands for where a `COPY` row lends its line from its
//! chunk ([`RunRow`]), or why it wrote none ([`Unwritten`];
//! `docs/design/decisions.md`, "D175") — a tuple holding a `\v` written as
//! v17 reads it, and said so ([`RunRow::vertical_tab`]). **Its end says the first statement
//! a read cannot take as written, and the first holding a `\v`**, each by the
//! line it begins on and that line's number ("D177").
//!
//! **A `TABLE DATA` entry no statement follows is a run of no rows**
//! ([`Entry`]), as `pg_dump --inserts` writes a table holding none
//! (`docs/design/decisions.md`, "D174").
//!
//! **It places its checkpoints as it hands its tuples out** ([`Checkpoint`]):
//! the first tuple in each window of the run's data but the run's first, the
//! windows those its pass gathers the run's rows in, no wider than a spacing
//! ([`Run::gathered_at`]), with its statement's head, so a reader resumes the
//! run there ([`Run::resumed`]; `docs/design/decisions.md`, "D181").
//!
//! **A run is read in pieces as well as whole** ([`RunEntry`]): a piece
//! entered at a line's start inside it, read to its limit, answering what the
//! run's read answers over its bytes relative to where it was entered
//! (`docs/design/decisions.md`, "D194", "D195"); `crate::scan::RunPiece`
//! drives one.

use std::collections::VecDeque;
use std::ops::Range;

use pgdt_core::BlockHeader;
use pgdt_io::SCAN_CHUNK_DEFAULT_SIZE_BYTES;
use pgdt_model::{
    BlockAddress, FileLine, RowExcess, RowSyntax, RunCheckpoint, StandardStrings, StatementLine,
};

use crate::ddl::parse_qualified_parts;
use crate::insert::{
    Checking, Construct, DeclaredColumn, Header, InsertReader, Layout, Refusal, RowOut, RunColumns,
    Sizing, Stop, Tuple, Tuples, Within, listed,
};
use crate::lex::{Entry as LineEntry, is_space, opens_with_line_comment};
use crate::map::{parse_toc_header_line, partition_root_marker};

use super::chunked::LineMapping;
use super::measure::ScannedLine;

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
    /// The line `offset` begins, as psql numbers it (I102).
    pub line: FileLine,
    /// The `standard_conforming_strings` the file had stated there, which
    /// its values are read under (I50) and its block's tag records
    /// (`docs/design/decisions.md`, "D179"): the scanner reads a `SET` only
    /// outside a run, so none changes it within one.
    pub strings: StandardStrings,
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
    /// Zero-based index of the tuple within its run, or within its piece
    /// where a piece entered it (`Run::entered`).
    pub index: u64,
    /// The tuples of its statement before it.
    pub place: u64,
}

/// **The end of an `INSERT` run's statement**, handed out after its last
/// tuple and before the next statement's first: where a restore under
/// `ON_ERROR_STOP` fails the statement, so where a pass raises a field of it
/// PostgreSQL refuses (`docs/design/decisions.md`, "D183"). Not a mark on
/// the last tuple: a `;` on a line of its own ends a statement whose last
/// tuple was handed out before it was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatementEnd {
    /// The line its `;` is on, as psql numbers it (I102) — or, where the
    /// run's end closed it with none (D172), the last line it read.
    pub line: FileLine,
    /// Whether a read takes it as written under a floor on the restoring
    /// major: no tuple of it refused its row and its reader refused nothing —
    /// false for the statement [`RunEnd::unread`] names, and for any later
    /// one that would be named so.
    pub read: bool,
    /// Whether a tuple of it holds a `\v` ([`RunRow::vertical_tab`]), so
    /// what a read takes of it is a floor of 17's — true for the statement
    /// [`RunEnd::vertical_tab`] names, and for any later one that would be
    /// named so: a pass records a field of it PostgreSQL refuses rather than
    /// raising it (`docs/design/decisions.md`, "D183").
    pub vertical_tab: bool,
}

/// **The row the scanner wrote for an `INSERT` run's tuple**: its fields in
/// the run's columns as one `COPY`-text row, so a reader of a block's rows
/// reads it as it reads a `COPY` row's line, and where each field came from
/// in the file, which no position in the row says
/// (`docs/design/decisions.md`, "D209"). **Only a written tuple has one**:
/// where its reader said it reads no row
/// ([`ChunkEvents::write_run_rows`](crate::ChunkEvents::write_run_rows)),
/// a tuple checked and not refused has none, a `\v` in it said by its
/// statement's end ([`StatementEnd::vertical_tab`]).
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
    /// Absolute file offset of its first field holding an escape string's
    /// `\v`, which `raw` holds as v17 reads it, a vertical tab, and v13 to
    /// v16 read as `v` (I97): what a read takes only under a floor of 17 on
    /// the restoring major (`docs/design/decisions.md`, "D177"). `None` for
    /// a row every supported major reads alike.
    pub vertical_tab: Option<u64>,
}

/// **Why the scanner wrote no row for an `INSERT` run's tuple**: the tuple
/// is our shortfall — a constant this build does not read, a value whose
/// meaning is the restoring server's, its statement's columns refused by its
/// run, but never a `\v`, whose row is written ([`RunRow::vertical_tab`]) —
/// and still counted, so a reader refusing it names the construct and
/// where it is (`docs/design/decisions.md`, "D175").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unwritten {
    pub construct: Construct,
    /// Absolute file offset of the token refusing it: the field's, or the
    /// tuple's `(` where its statement's columns are refused.
    pub offset: u64,
}

impl From<Refusal> for Unwritten {
    fn from(refusal: Refusal) -> Self {
        Self { construct: refusal.construct, offset: refusal.at as u64 }
    }
}

/// The end of an `INSERT` run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunEnd {
    /// Absolute file offset just past the last line it read.
    pub end_offset: u64,
    /// The line `end_offset` is on: where a map spliced at the run's end
    /// numbers lines from.
    pub end_line: FileLine,
    /// The tuples it holds: each statement's, a statement the reader refuses
    /// counting those before the token refusing it, and a resumed run's those
    /// before its checkpoint, which it never handed on.
    pub row_count: u64,
    /// The columns it lists, as a `COPY` of its table would list them: those
    /// its first tuple founded — the first of a statement whose columns are
    /// not refused — or where none did, those its table declares but a
    /// generated one, or none where it was declared none. `None` for a run of
    /// no statement whose table is declared nowhere, which has no columns to
    /// give and so is no block (D174).
    pub columns: Option<Vec<String>>,
    /// The statement in flight where the run's end closed it with no `;`
    /// (D172), named by the last line it read; `None` where it ended
    /// between statements.
    pub unclosed: Option<StatementEnd>,
    /// Its first statement a read cannot take as written — one the reader
    /// refuses, or one a tuple of which was refused its row — by the line it
    /// begins on, and what refused it, at the first token that did
    /// (`docs/design/decisions.md`, "D177").
    pub unread: Option<(StatementStart, Construct)>,
    /// The line its first statement holding a tuple whose row has a `\v`
    /// ([`RunRow::vertical_tab`], [`Construct::VerticalTab`]) begins on,
    /// named as [`Self::unread`]'s is ("D177").
    pub vertical_tab: Option<StatementStart>,
    /// The tuples a reader resumes it at, in file order
    /// ([`Checkpoint`]; `docs/design/decisions.md`, "D181").
    pub checkpoints: Vec<Checkpoint>,
    /// Its longest hold, `None` where it read no line: of every line it
    /// read, the bytes from the first of the unit held before it, or else
    /// the line's start, to the line's end — a tuple's `(` to the LF of the
    /// line ending it, or a line longer than any hold — what its record keeps
    /// ([`pgdt_model::BlockRecord::longest_line`]) once made relative to its
    /// data ([`ScannedLine::in_block`]; `docs/design/decisions.md`, "D140").
    pub longest_line: Option<ScannedLine>,
    /// Its largest row excess ([`Excess`]), `None` where no row it wrote or
    /// checked passes twice its tuple: what its record keeps
    /// ([`pgdt_model::BlockRecord::row_excess`]) once made relative to its
    /// data ([`Excess::in_block`]; `docs/design/decisions.md`, "D188").
    pub row_excess: Option<Excess>,
}

/// **A row a run wrote past twice its tuple, where the scanner wrote it**:
/// its tuple's `(` by absolute offset, and the bytes the row passes twice
/// the tuple by — what its block's record keeps as a [`RowExcess`], relative
/// to its data (`docs/design/decisions.md`, "D188").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Excess {
    /// Absolute file offset of the tuple's `(`.
    pub offset: u64,
    /// The bytes its row passes [`RUN_ROW_FACTOR`] times the tuple by.
    pub bytes: u64,
}

impl Excess {
    /// The excess of a row of `row` bytes written for a tuple at `tuple`,
    /// its `(` to its `)`: `None` where the row is within
    /// [`RUN_ROW_FACTOR`] times the tuple.
    fn of(tuple: Range<u64>, row: u64) -> Option<Self> {
        let bound = (tuple.end - tuple.start).saturating_mul(RUN_ROW_FACTOR);
        let bytes = row.checked_sub(bound).filter(|&bytes| bytes > 0)?;
        Some(Self { offset: tuple.start, bytes })
    }

    /// The larger of `earlier` and `later`, which follows it in the file,
    /// and `earlier` where they are as large, as [`ScannedLine::fold`]
    /// keeps a block's longest line.
    pub(super) fn fold(earlier: Option<Self>, later: Option<Self>) -> Option<Self> {
        match (earlier, later) {
            (Some(earlier), Some(later)) if later.bytes <= earlier.bytes => Some(earlier),
            (earlier, None) => earlier,
            (_, later) => later,
        }
    }

    /// This excess as the record of the run whose data starts at
    /// `data_offset` keeps it.
    pub fn in_block(self, data_offset: u64) -> RowExcess {
        debug_assert!(self.offset >= data_offset, "a tuple starts in its run's data");
        RowExcess { offset: self.offset - data_offset, bytes: self.bytes }
    }
}

/// **The line a statement of a run begins on**, by its absolute offset and
/// its number: what its block's record keeps relative to its data
/// ([`StatementLine`]; `docs/design/decisions.md`, "D177"). A resumed run's
/// first statement is named by where it was resumed: its checkpoint's tuple
/// and that tuple's line, the line its statement begins on being behind the
/// resume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatementStart {
    /// Absolute file offset of the line's first byte, or of a resumed run's
    /// checkpoint.
    pub offset: u64,
    /// The line `offset` is on, as psql numbers it (I102).
    pub line: FileLine,
}

impl StatementStart {
    /// The line as a block's record keeps it, its run's data at `data` on
    /// `line`.
    pub fn in_block(self, data: u64, line: FileLine) -> StatementLine {
        StatementLine { offset: self.offset - data, lines: self.line.get() - line.get() }
    }
}

/// **A tuple of a run its reader resumes it at**, by absolute offsets: what
/// its block's record keeps relative to its data
/// ([`pgdt_model::RunCheckpoint`]; `docs/design/decisions.md`, "D181").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checkpoint {
    /// Absolute file offset of the tuple's `(`, or, for `DEFAULT VALUES`,
    /// whose one tuple is in its head, of its statement's start.
    pub offset: u64,
    /// The line `offset` is on, as psql numbers it (I102).
    pub line: FileLine,
    /// The tuple's index in the run, or in its piece where a piece entered
    /// it ([`RunTuple::index`]).
    pub row: u64,
    /// Absolute file offset where its statement begins, as its reader began
    /// it.
    pub statement: u64,
    /// The statement's bytes from `statement` through its `VALUES`: none for
    /// `DEFAULT VALUES`, resumed between statements.
    pub head: u64,
    /// The tuples of its statement before it.
    pub place: u64,
}

impl Checkpoint {
    /// The checkpoint as a block's record keeps it, its run's data at
    /// `data` on `line`.
    pub fn in_block(self, data: u64, line: FileLine) -> RunCheckpoint {
        RunCheckpoint {
            offset: self.offset - data,
            lines: self.line.get() - line.get(),
            row: self.row,
            statement: self.statement - data,
            head: self.head,
            place: self.place,
        }
    }
}

/// **The widest window a run's checkpoints are placed in**: the first tuple
/// in each window this wide of the run's data is one, or in each of the
/// size its pass gathers the run's rows at where that is finer — the size a
/// row group is cut at by default, so a run read at the metadata level is
/// cut as finely as one gathered at the data level
/// (`docs/design/decisions.md`, "D181").
pub const RUN_CHECKPOINT_SPACING: u64 = 1 << 20;

/// **The most a tuple's row is, as a multiple of the tuple**, its `(` to
/// its `)`, for every form `pg_dump` writes: a byte `COPY TO` escapes, or a
/// standard string's backslash, written as two, and every other byte of a
/// value as at most one. Three hand-written forms pass it, each one's excess
/// drawn before it is written ("D189"). A held tuple's row is reserved and
/// charged at it (`docs/design/decisions.md`, "D187"); `insert/tests/fixtures.rs`'s `held` holds every fixture's rows
/// to it.
pub const RUN_ROW_FACTOR: u64 = 2;

pub(super) const INSERT_INTO: &[u8] = b"INSERT INTO ";

/// `schema.table`, or `table` where no schema qualifies it.
fn qualified(schema: Option<&str>, table: &str) -> String {
    match schema {
        Some(schema) => format!("{schema}.{table}"),
        None => table.to_owned(),
    }
}

/// The run a line opening `INSERT INTO <table>` at `at`, its offset and its
/// number, starts, under `strings`, and the bytes through the name as its
/// text spells them — `None` for any other line ([`target`]).
pub(super) fn run_target(
    line: &[u8],
    (offset, number): (u64, FileLine),
    strings: StandardStrings,
) -> Option<(RunStart, Box<[u8]>)> {
    let ((schema, table), prefix) = target(line)?;
    Some((RunStart { schema, table, offset, line: number, strings }, prefix))
}

/// The qualified name of the table a line opening `INSERT INTO <table>`
/// names, `None` for any other line, or one cut before its name ends.
pub(super) fn opened_table(line: &[u8]) -> Option<String> {
    let ((schema, table), _) = target(line)?;
    Some(qualified(schema.as_deref(), &table))
}

/// A table's schema, where a statement names one, and its name.
type Named = (Option<String>, String);

/// Whether `line` opens with `prefix`, a run's `INSERT INTO <table>` bytes,
/// byte for byte: the byte after it ends the identifier, or `INSERT INTO t`
/// would match a line targeting `t2`. An empty one, a run's resumed at a
/// `DEFAULT VALUES` checkpoint, restates nothing, or every line opening with
/// a space would.
fn restates(prefix: &[u8], line: &[u8]) -> bool {
    !prefix.is_empty()
        && line.starts_with(prefix)
        && line.get(prefix.len()).is_some_and(|b| b.is_ascii_whitespace() || *b == b'(')
}

/// The table a line opening `INSERT INTO <table>` names, and the bytes
/// through the name as its text spells them — `None` for any other line.
/// `pg_dump`'s `dumpTableData_insert` writes exactly this casing, at the
/// line's first byte.
fn target(line: &[u8]) -> Option<(Named, Box<[u8]>)> {
    // deficiency: KD188 — a statement inserting a table's rows that opens
    // otherwise, `WITH … INSERT INTO` or `insert into`, opens no run and is
    // no run's statement: the map holds it as a statement's span, so a read
    // of its table neither holds its rows nor refuses at it, reading short
    // where another run of the table is, and finding no such table where
    // none is. No `pg_dump` writes one.
    let rest = line.strip_prefix(INSERT_INTO)?;
    let text = String::from_utf8_lossy(rest);
    let ((schema, table), consumed) = parse_qualified_parts(&text)?;
    // The text's bytes, which are the line's where it is valid UTF-8, and
    // never match a line holding invalid UTF-8 there, whose name
    // `continues` parses again.
    let prefix = [INSERT_INTO, &text.as_bytes()[..consumed]].concat();
    Some(((schema, table), prefix.into()))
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
    /// where its run of no rows is addressed, and the line that is.
    after: (u64, FileLine),
    /// Whether a blank line has closed its comment block.
    closed: bool,
}

/// What a line between tokens, no statement in flight, is to an [`Entry`].
pub(super) enum Entered {
    /// Its comment's, or a blank line.
    Within,
    /// It ends the entry, no statement having followed: its run of no rows
    /// starts here ([`Entry::start`]), the line read after it.
    Ends,
    /// A statement follows the entry, which is no run of no rows.
    Followed,
}

const DATA_FOR_NAME: &[u8] = b"-- Data for Name: ";

impl Entry {
    /// The entry a line opens, `end` just past it, its offset and its line:
    /// a `TABLE DATA` entry's `-- Data for Name:` line, `None` for any other.
    pub fn opened(line: &[u8], end: (u64, FileLine)) -> Option<Self> {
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
    /// `end` just past it, its offset and its line.
    pub fn next(&mut self, line: &[u8], end: (u64, FileLine)) -> Entered {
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
            return Entered::Ends;
        }
        if line.trim_ascii_start().starts_with(b"\\") {
            return Entered::Ends;
        }
        Entered::Followed
    }

    /// Its run of no rows' start, under `strings`, once it has ended with no
    /// statement.
    pub fn start(&self, strings: StandardStrings) -> RunStart {
        let (schema, table) = (self.schema.clone(), self.table.clone());
        let (offset, line) = self.after;
        RunStart { schema, table, offset, line, strings }
    }
}

/// The `INSERT` run a scanner is reading.
// deficiency: KD9 — an `INSERT` run costs an order of magnitude more a byte
// than a `COPY` scan warm, and a mapping pass on one reader reads a run here,
// one line after another (`measurements.md`, `parallel-scan-throughput`'s
// one-worker row). Its pieces read on several ("D199") stay under the NVMe's
// floor cold at every count this machine's arrangement affords, the width a
// plain file's unstated `--jobs` settles at included
// (`docs/design/decisions.md`, "D2", "D201"). **(c) unowned**: promoted by a
// profile of a run's statement scan naming a cut worth taking, or a user's
// `--inserts` dump read off a device the parse falls short of.
#[derive(Debug)]
pub(super) struct Run {
    pub table: String,
    /// The `INSERT INTO <table>` bytes its first line opens with — none for a
    /// run resumed at a `DEFAULT VALUES` checkpoint, which no piece enters
    /// from — which a
    /// line restating them byte for byte continues it with, its name not
    /// parsed again.
    prefix: Box<[u8]>,
    reader: InsertReader,
    /// Tuples handed out as events, from the checkpoint's row where it
    /// resumed (`Run::resumed`).
    pub tuples: u64,
    /// Tuples a line closed not yet handed out.
    closed: VecDeque<Closed>,
    /// Statements a line closed whose ends are not yet handed out, each with
    /// how many of the run's tuples precede it.
    ends: VecDeque<(u64, StatementEnd)>,
    /// The rows written for the tuples the line last read closed.
    written: Written,
    /// The largest excess of a row it wrote or checked ([`RunEnd::row_excess`]).
    excess: Option<Excess>,
    /// **The tuple whose row's excess its read loop draws before it is
    /// written**, and that excess: set where its reader stopped at the
    /// tuple's `(` to size it, and cleared once the tuple is read again and
    /// closes, its row written, checked or refused
    /// (`docs/design/decisions.md`, "D189").
    drawn: Option<Excess>,
    /// The `(` of the tuple its reader stopped at on the line last read,
    /// where its next line is read from.
    stopped: Option<u64>,
    /// Where the row of the tuple last handed out lies in `written`, that it
    /// was only checked, or why it has none — `None` where none was handed
    /// out since the last line.
    current: Option<Result<TupleRow, Unwritten>>,
    /// Its columns, founded at its first tuple — in the order its block lists
    /// them where it is resumed ([`Run::resumed`]) — and the statement in
    /// flight's layout.
    founding: Founding,
    /// The statement in flight, and its first a read cannot take or holding
    /// a `\v`.
    findings: Findings,
    /// Just past the last line it read.
    pub end: u64,
    /// The line [`Self::end`] is on.
    pub end_line: FileLine,
    /// The tuples of the statement in flight closed so far.
    place: u64,
    /// The `(` of the tuple the last line it read ended inside, and the line
    /// that `(` is on.
    open_tuple: Option<(u64, FileLine)>,
    /// The line the statement in flight begins on.
    statement_line: FileLine,
    /// The line it last read.
    last_line: FileLine,
    /// Its block's first data byte, which its checkpoints' windows are
    /// counted from; the widest window ([`RUN_CHECKPOINT_SPACING`]) and the
    /// size its pass gathers its rows at, where it said one; the window of
    /// the tuple last handed out, `None` before the first; and the
    /// checkpoints placed.
    data: u64,
    spacing: u64,
    gathered: Option<u64>,
    last_window: Option<u64>,
    checkpoints: Vec<Checkpoint>,
    /// Whether it was resumed between statements, at a `DEFAULT VALUES`
    /// checkpoint: the line read next is its statement's, which continues it
    /// though its prefix is unknown.
    at_statement: bool,
    /// Whether it is an [`Entry`]'s run of no statement.
    statementless: bool,
    /// The longest blank line between its statements since the last line it
    /// read, the run's once a statement follows it ([`Run::blank_line`]).
    blank: Option<ScannedLine>,
    /// Where it reads a piece of its run rather than the run ([`RunEntry`]):
    /// all a piece's state, so a run's serial read asks one test of it.
    piece: Option<Box<Piece>>,
}

/// A tuple a line closed: its `(`, the byte past its `)`, and its row, that
/// it was only checked, or why it has none; once its line is read, the line its `(` is on — its
/// statement's for `DEFAULT VALUES` — its place in its statement, and where
/// that statement begins and its head ends, `None` for `DEFAULT VALUES`.
#[derive(Debug)]
struct Closed {
    offset: u64,
    end: u64,
    row: Result<TupleRow, Unwritten>,
    line: FileLine,
    place: u64,
    statement: u64,
    head_end: Option<u64>,
}

/// **The statements of a run a read cannot take as written**: its first
/// unread one and its first holding a `\v`, each by the line it begins on,
/// and the statement in flight's own (`docs/design/decisions.md`, "D177").
#[derive(Debug, Default)]
struct Findings {
    statement: Option<InFlight>,
    unread: Option<(StatementStart, Construct)>,
    vertical_tab: Option<StatementStart>,
    /// What a piece entered inside a statement met of it, once that
    /// statement closed ([`RunEntry`]): not its run's firsts, the line it
    /// begins on lying behind the piece.
    entered: Option<Met>,
}

/// What a statement in flight has met so far.
#[derive(Debug)]
struct InFlight {
    /// The line it begins on, or a resumed run's first, where it resumed it
    /// ([`StatementStart`]).
    line: StatementStart,
    /// What first refused a tuple of it its row.
    unread: Option<Construct>,
    /// Whether a tuple of it holds a `\v`.
    vertical_tab: bool,
    /// Whether it is the statement a piece was entered inside.
    entered: bool,
}

impl Findings {
    /// A statement begins on `line`.
    fn begin(&mut self, line: StatementStart) {
        self.statement = Some(InFlight { line, unread: None, vertical_tab: false, entered: false });
    }

    /// A piece was entered inside a statement, at `line` ([`RunEntry`]).
    fn enter(&mut self, line: StatementStart) {
        self.statement = Some(InFlight { line, unread: None, vertical_tab: false, entered: true });
    }

    /// What the statement in flight has met so far, its reader's refusal
    /// not yet among it.
    fn met(&self) -> Option<Met> {
        let statement = self.statement.as_ref()?;
        Some(Met { unread: statement.unread, vertical_tab: statement.vertical_tab })
    }

    /// A tuple of the statement in flight was refused its row, for
    /// `construct`, or its row holds a `\v` ([`Construct::VerticalTab`]).
    fn tuple_refused(&mut self, construct: Construct) {
        let Some(statement) = &mut self.statement else { return };
        match construct {
            Construct::VerticalTab => statement.vertical_tab = true,
            construct => _ = statement.unread.get_or_insert(construct),
        }
    }

    /// The statement in flight closed, `refused` what the reader refused it
    /// for: folded into the run's firsts, and whether a read takes it as
    /// written and whether it holds a `\v` ([`StatementEnd::read`],
    /// [`StatementEnd::vertical_tab`]).
    fn close(&mut self, refused: Option<Refusal>) -> (bool, bool) {
        let Some(InFlight { line, unread, vertical_tab, entered }) = self.statement.take() else {
            return (true, false);
        };
        // A tuple's refusal precedes the reader's, whose token closes none.
        let unread = unread.or(refused.map(|refusal| refusal.construct));
        if entered {
            self.entered = Some(Met { unread, vertical_tab });
            return (unread.is_none(), vertical_tab);
        }
        if let Some(construct) = unread {
            self.unread.get_or_insert((line, construct));
        }
        if vertical_tab {
            self.vertical_tab.get_or_insert(line);
        }
        (unread.is_none(), vertical_tab)
    }
}

/// **The rows a run wrote for the tuples one line closed, end to end**: in
/// the run's buffer while they fit its chunk, and from the tuple whose row
/// could take them past it, in a mapping of their own reserved at the rows
/// before it and that row's bound, [`RUN_ROW_FACTOR`] times its tuple, as a
/// line past its chunk is
/// ([`LineMapping`]) — so a held tuple's row grows keeping nothing it
/// outgrew, and is unmapped as the next line is read. What it holds past its
/// chunk is charged beside the line its reader holds
/// ([`held_charge`](super::held_charge); `docs/design/decisions.md`, "D187").
/// Where its reader reads no row, each tuple is checked and none written
/// ("D193").
#[derive(Debug)]
struct Written {
    /// The rows while they fit `outgrows`; empty once they are mapped.
    small: Vec<u8>,
    /// The rows once one could take them past `outgrows`.
    mapped: Option<LineMapping>,
    /// The length past which the rows leave `small`: the chunk its read
    /// loop asks for.
    outgrows: usize,
    fields: Vec<u64>,
    refused: Vec<usize>,
    /// Whether its rows are written: `false` where its reader reads none,
    /// each tuple then checked ([`Checking`]).
    keeps: bool,
}

impl Default for Written {
    fn default() -> Self {
        Self::new(SCAN_CHUNK_DEFAULT_SIZE_BYTES)
    }
}

impl RowOut for LineMapping {
    fn push(&mut self, byte: u8) {
        self.extend(&[byte]);
    }

    fn extend_from_slice(&mut self, bytes: &[u8]) {
        self.extend(bytes);
    }

    fn written(&self) -> &[u8] {
        self.as_ref()
    }
}

/// Where one tuple's row lies in a run's [`Written`], and its first field
/// holding a `\v` ([`RunRow::vertical_tab`]).
#[derive(Debug, Clone)]
struct WrittenAt {
    row: Range<usize>,
    fields: Range<usize>,
    refused: Range<usize>,
    vertical_tab: Option<u64>,
}

/// **What a run's [`Written`] made of a tuple it did not refuse**: its row,
/// or, where its reader reads none, only its check, which writes no row and
/// says its first field holding a `\v` to the run's findings alone
/// (`docs/design/decisions.md`, "D193").
#[derive(Debug, Clone)]
enum TupleRow {
    Written(WrittenAt),
    Checked { vertical_tab: Option<u64> },
}

impl TupleRow {
    /// Its first field holding a `\v`, which a read takes only under a floor
    /// of 17 ([`RunRow::vertical_tab`]).
    fn vertical_tab(&self) -> Option<u64> {
        match self {
            Self::Written(at) => at.vertical_tab,
            Self::Checked { vertical_tab } => *vertical_tab,
        }
    }
}

// Every tuple a line closes is written here before any is handed out, and
// the rows are held until the next line is read or the read loop's chunk
// runs out of events (`Run::drop_rows`): a line's rows, up to twice the
// line, which its reader draws while it reads a run (D191). Three forms pass
// twice their tuple, past the reservation and charge `RUN_ROW_FACTOR` sets —
// an `X''` string, four bytes a hex digit (`insert/transcode.rs`, `hex`); a
// bare number in a text or integer column, every digit of its value
// (`insert/number.rs`, `assign`), so `(1e131071),` writes 131,072 bytes of
// 11; a negative one in an object-identifier column, its `int4` wrapped, ten
// digits of `-1,`'s three — and the excess of each is drawn before it is
// written (`Closing::stops`, D189).
impl Written {
    /// No rows, leaving its buffer for a mapping past `outgrows` bytes.
    fn new(outgrows: usize) -> Self {
        Self {
            small: Vec::new(),
            mapped: None,
            outgrows,
            fields: Vec::new(),
            refused: Vec::new(),
            keeps: true,
        }
    }

    /// Write `tuple`, of a statement laid out as `layout`, as a row in
    /// `run`'s columns, and say where it lies — or, nothing written, why its
    /// row is our shortfall ([`RunColumns::transcode`]). A `\v` refuses no
    /// row: the transcoder writes the whole row as v17 reads it before
    /// saying so, which the row then says ([`RunRow::vertical_tab`]). Where
    /// it keeps no row, the tuple is checked instead ([`check`](Self::check)).
    fn write(
        &mut self,
        run: &RunColumns,
        layout: &Layout,
        tuple: &Tuple<'_>,
    ) -> Result<TupleRow, Refusal> {
        if !self.keeps {
            return Self::check(run, layout, tuple);
        }
        self.reserve((tuple.end - tuple.start).saturating_mul(RUN_ROW_FACTOR as usize));
        let (row, fields, refused) = (self.bytes().len(), self.fields.len(), self.refused.len());
        let written = match &mut self.mapped {
            Some(mapped) => run.transcode(layout, tuple, mapped, &mut self.refused),
            None => run.transcode(layout, tuple, &mut self.small, &mut self.refused),
        };
        let vertical_tab = match written {
            Ok(()) => None,
            Err(Refusal { construct: Construct::VerticalTab, at }) => Some(at as u64),
            Err(refusal) => {
                self.truncate(row);
                self.refused.truncate(refused);
                return Err(refusal);
            }
        };
        self.fields.extend(layout.fields(tuple).map(|at| at as u64));
        Ok(TupleRow::Written(WrittenAt {
            row: row..self.bytes().len(),
            fields: fields..self.fields.len(),
            refused: refused..self.refused.len(),
            vertical_tab,
        }))
    }

    /// **Check `tuple` as [`write`](Self::write) would write it, writing
    /// nothing**: refused as its row would be, or checked, said to hold a
    /// `\v` where its row would (`docs/design/decisions.md`, "D193").
    fn check(run: &RunColumns, layout: &Layout, tuple: &Tuple<'_>) -> Result<TupleRow, Refusal> {
        match run.transcode(layout, tuple, &mut Checking::default(), &mut Vec::new()) {
            Ok(()) => Ok(TupleRow::Checked { vertical_tab: None }),
            Err(Refusal { construct: Construct::VerticalTab, at }) => {
                Ok(TupleRow::Checked { vertical_tab: Some(at as u64) })
            }
            Err(refusal) => Err(refusal),
        }
    }

    /// Make room for a row of at most `row` bytes: where that could take
    /// the rows past their chunk, they move to a mapping reserved for them
    /// and it, which later rows of the line are written into too.
    fn reserve(&mut self, row: usize) {
        if self.mapped.is_none() && self.small.len().saturating_add(row) > self.outgrows {
            let capacity = self.small.len().saturating_add(row);
            self.mapped = Some(LineMapping::reserving(capacity, &self.small));
            self.small.clear();
        }
    }

    /// The rows written, end to end.
    fn bytes(&self) -> &[u8] {
        match &self.mapped {
            Some(mapped) => mapped.as_ref(),
            None => &self.small,
        }
    }

    /// Drop every row byte past the first `len`.
    fn truncate(&mut self, len: usize) {
        match &mut self.mapped {
            Some(mapped) => mapped.truncate(len),
            None => self.small.truncate(len),
        }
    }

    /// The row written at `at`.
    fn at(&self, at: &WrittenAt) -> RunRow<'_> {
        RunRow {
            raw: &self.bytes()[at.row.clone()],
            fields: &self.fields[at.fields.clone()],
            refused: &self.refused[at.refused.clone()],
            vertical_tab: at.vertical_tab,
        }
    }

    /// Drop the rows, unmapping a mapping and keeping the buffer short ones
    /// reuse.
    fn clear(&mut self) {
        self.small.clear();
        self.mapped = None;
        self.fields.clear();
        self.refused.clear();
    }
}

/// **A run's columns, founded at its first tuple** over what its table
/// declares, as [`RunColumns::found`] founds them — at the next statement's
/// where a statement's columns are refused, as a restore inserts that one's —
/// and each statement's layout in them, settled at its own first tuple, or
/// kept from the statement before where it restates that one's header and
/// width (`docs/design/decisions.md`, "D192").
#[derive(Debug, Default, Clone)]
struct Founding {
    /// What the run's reader said its table declares
    /// ([`Run::declare`]), `None` where it declares no such table.
    declared: Option<Vec<DeclaredColumn>>,
    /// The statement in flight, until its first tuple settles its layout.
    pending: Option<Pending>,
    /// The header and first tuple's width `layout` was settled at, where it
    /// was settled as one: what a later statement keeps it by.
    kept: Option<(Header, usize)>,
    /// The columns a tuple founded.
    columns: Option<RunColumns>,
    /// The columns its block lists, in their order, where the run is
    /// resumed: what a tuple founds them in.
    listed: Option<Vec<String>>,
    /// The statement in flight's layout in the run's columns, once its first
    /// tuple has settled it: refused where its columns are not the run's,
    /// or where it founds none.
    layout: Option<Result<Layout, Refusal>>,
    /// How many layouts it settled afresh rather than kept.
    #[cfg(test)]
    settled: usize,
}

/// A statement whose first tuple has not yet settled its layout.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pending {
    /// Its header, which is not the kept one's.
    Header(Header),
    /// It restates the kept header, so its layout is kept where its first
    /// tuple is as wide as the one that settled it.
    Restated,
}

/// Founded alike: every field but the count of layouts settled, which says
/// how a run came to them.
impl PartialEq for Founding {
    fn eq(&self, other: &Self) -> bool {
        self.declared == other.declared
            && self.pending == other.pending
            && self.kept == other.kept
            && self.columns == other.columns
            && self.listed == other.listed
            && self.layout == other.layout
    }
}

impl Founding {
    /// A statement's header was read: its layout is settled at its first
    /// tuple, unless it restates the kept header.
    fn header(&mut self, header: &Header) {
        let restated = self.kept.as_ref().is_some_and(|(kept, _)| kept == header);
        self.pending =
            Some(if restated { Pending::Restated } else { Pending::Header(header.clone()) });
    }

    /// Settle the layout of the statement `tuple` is of at its first tuple,
    /// founding the run's columns there where none are yet — or keep the
    /// statement before's, where this one restates its header and `tuple` is
    /// as wide as the tuple that settled it.
    fn settle(&mut self, tuple: &Tuple<'_>) {
        let width = tuple.fields.len();
        let header = match self.pending.take() {
            None => return,
            Some(Pending::Header(header)) => header,
            Some(Pending::Restated) => match self.kept.take() {
                Some((header, kept)) if kept == width => {
                    self.kept = Some((header, kept));
                    return;
                }
                Some((header, _)) => header,
                None => {
                    debug_assert!(false, "a header restated with none kept");
                    return;
                }
            },
        };
        #[cfg(test)]
        {
            self.settled += 1;
        }
        let layout = match &self.columns {
            Some(run) => run.layout(&header, tuple),
            None => RunColumns::found(self.declared.as_deref(), &header, tuple)
                .and_then(|(run, layout)| match &self.listed {
                    // Founded at a later statement than the run's first,
                    // whose order its block lists.
                    Some(listed) => {
                        let refused = Refusal { construct: Construct::Columns, at: tuple.start };
                        let run = run.ordered(listed).ok_or(refused)?;
                        let layout = run.layout(&header, tuple)?;
                        Ok((run, layout))
                    }
                    None => Ok((run, layout)),
                })
                .map(|(run, layout)| {
                    self.columns = Some(run);
                    layout
                }),
        };
        // A refusal names its own statement's tuple, so only a layout is kept.
        self.kept = layout.is_ok().then_some((header, width));
        self.layout = Some(layout);
    }

    /// The row `tuple` is written as, in `written`, at the layout its
    /// statement settled, or why it is none.
    fn write(&mut self, tuple: &Tuple<'_>, written: &mut Written) -> Result<TupleRow, Refusal> {
        self.settle(tuple);
        match (&self.columns, &self.layout) {
            (Some(run), Some(Ok(layout))) => written.write(run, layout, tuple),
            (_, Some(Err(refusal))) => Err(*refusal),
            // The reader hands on a statement's header before its first
            // tuple, and a layout settled is the run's columns'.
            (_, layout) => {
                debug_assert!(false, "a tuple written with no layout: {layout:?}");
                Err(Refusal { construct: Construct::Syntax, at: tuple.start })
            }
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
/// closes it, the first founding the run's columns, and what refuses one
/// said to the run's findings — or, where its read loop `draws`, one whose
/// row may pass twice it sized first, the reader stopped at it where that
/// row has an excess not yet drawn (`drawn`).
struct Closing<'q> {
    closed: &'q mut VecDeque<Closed>,
    written: &'q mut Written,
    excess: &'q mut Option<Excess>,
    founding: &'q mut Founding,
    findings: &'q mut Findings,
    draws: bool,
    drawn: &'q mut Option<Excess>,
    /// The `(` of a tuple the piece before owns, read past and handed on
    /// to no one, its layout still settled ([`RunEntry`]).
    owned: &'q mut Option<u64>,
    /// Whether the reader stops past the next tuple it closes: a piece's
    /// own, read past its limit ([`RunEntry`]).
    ends: bool,
}

impl Closing<'_> {
    /// **What `tuple`'s row passes [`RUN_ROW_FACTOR`] times it by**, sized
    /// without writing it, where its lexer met a form that can (D189):
    /// `None` for any other tuple, a checked one's included (D193).
    fn sized(&mut self, tuple: &Tuple<'_>) -> Option<Excess> {
        self.founding.settle(tuple);
        let (Some(run), Some(Ok(layout))) = (&self.founding.columns, &self.founding.layout) else {
            return None;
        };
        if !tuple.may_pass_its_bound(run.holds_oid()) {
            return None;
        }
        let mut sizing = Sizing::default();
        match run.transcode(layout, tuple, &mut sizing, &mut Vec::new()) {
            Ok(()) | Err(Refusal { construct: Construct::VerticalTab, .. }) => {}
            Err(_) => return None,
        }
        Excess::of(tuple.start as u64..tuple.end as u64, sizing.len() as u64)
    }
}

impl Tuples for Closing<'_> {
    fn header(&mut self, header: &Header) {
        self.founding.header(header);
    }

    /// Where its read loop draws, at a tuple whose row has an excess not yet
    /// drawn: the excess its loop draws before the tuple is read again
    /// (`docs/design/decisions.md`, "D189").
    fn stops(&mut self, tuple: &Tuple<'_>) -> bool {
        let offset = tuple.start as u64;
        if !self.draws || self.drawn.is_some_and(|drawn| drawn.offset == offset) {
            return false;
        }
        match self.sized(tuple) {
            // The piece before's, which writes it and draws for it (D198).
            Some(_) if *self.owned == Some(offset) => false,
            Some(excess) => {
                *self.drawn = Some(excess);
                true
            }
            None => false,
        }
    }

    fn ends(&mut self, _tuple: &Tuple<'_>) -> bool {
        self.ends
    }

    fn tuple(&mut self, tuple: &Tuple<'_>) {
        if *self.owned == Some(tuple.start as u64) {
            // The piece before's, which writes it: only its layout here.
            *self.owned = None;
            self.founding.settle(tuple);
            return;
        }
        let row = self.founding.write(tuple, self.written).map_err(|refusal| {
            self.findings.tuple_refused(refusal.construct);
            Unwritten::from(refusal)
        });
        if row.as_ref().is_ok_and(|row| row.vertical_tab().is_some()) {
            self.findings.tuple_refused(Construct::VerticalTab);
        }
        let (offset, end) = (tuple.start as u64, tuple.end as u64);
        if let Ok(row) = &row {
            let excess = match row {
                TupleRow::Written(at) => Excess::of(offset..end, at.row.len() as u64),
                // Checked, not written: sized as a row its reader stops at
                // is, the map recording its excess at every level (D193).
                TupleRow::Checked { .. } => self.sized(tuple),
            };
            debug_assert!(
                self.drawn.is_none_or(|drawn| drawn.offset != offset || excess == Some(drawn)),
                "a row sized as {:?} written as {excess:?}",
                self.drawn
            );
            *self.excess = Excess::fold(*self.excess, excess);
        }
        if self.drawn.is_some_and(|drawn| drawn.offset == offset) {
            *self.drawn = None;
        }
        // Where it lies is said once its reader returns ([`Run::read`]).
        let (line, place, statement, head_end) = (FileLine::FIRST, 0, 0, None);
        self.closed.push_back(Closed { offset, end, row, line, place, statement, head_end });
    }
}

impl Run {
    /// A run of `start`'s table, its first line opening with `prefix`, read
    /// under the setting it opened under (I50).
    pub fn new(start: &RunStart, prefix: Box<[u8]>) -> Self {
        Self {
            table: start.qualified_name(),
            prefix,
            reader: InsertReader::new(start.strings.is_on()),
            tuples: 0,
            closed: VecDeque::new(),
            ends: VecDeque::new(),
            written: Written::default(),
            excess: None,
            drawn: None,
            stopped: None,
            current: None,
            founding: Founding::default(),
            findings: Findings::default(),
            end: 0,
            end_line: start.line,
            place: 0,
            open_tuple: None,
            statement_line: start.line,
            last_line: start.line,
            data: start.offset,
            spacing: RUN_CHECKPOINT_SPACING,
            gathered: None,
            last_window: None,
            checkpoints: Vec::new(),
            at_statement: false,
            statementless: false,
            blank: None,
            piece: None,
        }
    }

    /// The same run, its rows leaving its buffer for a mapping where they
    /// could pass `chunk` bytes, its read loop's chunk ([`Written`]).
    pub fn chunked(mut self, chunk: usize) -> Self {
        self.written.outgrows = chunk;
        self
    }

    /// **Say whether its rows are written**: where `writes` is false, its
    /// reader reads none, so each tuple of a line read from here on is
    /// checked and none written (`docs/design/decisions.md`, "D193").
    // deficiency: KD201 — what its read loop draws while it reads the run is
    // unchanged: a held tuple's row beside its unit (`held_charge`, D187), a
    // line's rows at each chunk (D191), and a row's excess at the tuple's
    // `(` (`Closing::stops`, D189), all for rows no longer written. A pass's
    // reader then waits for, or is refused, room it does not use.
    // **(c) unowned**.
    pub fn write_rows(&mut self, writes: bool) {
        self.written.keeps = writes;
    }

    /// The `standard_conforming_strings` its values are read under.
    pub fn strings(&self) -> StandardStrings {
        self.reader.standard_strings().into()
    }

    /// The same run, its checkpoints' windows no wider than `spacing`.
    pub fn spaced(mut self, spacing: u64) -> Self {
        self.spacing = spacing.max(1);
        self
    }

    /// **Say the size its pass gathers its rows at** — a row group's, each
    /// starting at the first row in its window of the block's data — so a
    /// checkpoint is placed in each window of that size where it is finer
    /// than the spacing, and every group starts at one
    /// (`docs/design/decisions.md`, "D181").
    pub fn gathered_at(&mut self, group_size: u64) {
        self.gathered = Some(group_size.max(1));
    }

    /// The width of the windows its checkpoints are placed in: the smaller of
    /// the spacing and the size its pass gathers at.
    fn window(&self) -> u64 {
        self.gathered.map_or(self.spacing, |gathered| gathered.min(self.spacing))
    }

    /// **The run holding rows of `header` at `address`, written as `syntax`
    /// says, resumed at `checkpoint`**, its table
    /// declaring `declared`, `head` its checkpoint's statement's head — or
    /// `None` where `head` reads as none, the bytes not the head that
    /// checkpoint names. Its reader stands where the tuple before the
    /// checkpoint's left it: its statement's head read, so the tuple is laid
    /// out as its statement's first was — or, at a `DEFAULT VALUES`
    /// checkpoint, a head of none, between statements — its columns founded
    /// in the order `header` lists them, and its index and place counted on
    /// from the checkpoint's (`docs/design/decisions.md`, "D181").
    pub fn resumed(
        (header, address, syntax): (&BlockHeader, &BlockAddress, RowSyntax),
        checkpoint: &RunCheckpoint,
        declared: Option<Vec<DeclaredColumn>>,
        head: &[u8],
    ) -> Option<Self> {
        let RowSyntax::Insert { strings } = syntax else { return None };
        let data = address.data_offset;
        let start = RunStart {
            schema: header.schema.clone(),
            table: header.table.clone(),
            offset: data + checkpoint.offset,
            line: address.line.after(checkpoint.lines),
            strings,
        };
        let prefix = target(head).map(|(_, prefix)| prefix).unwrap_or_default();
        let mut run = Self::new(&start, prefix);
        run.data = data;
        run.statement_line = start.line;
        run.founding.declared = declared;
        run.founding.listed = Some(header.columns.clone());
        let at = data + checkpoint.statement;
        if checkpoint.head == 0 {
            // A `DEFAULT VALUES` statement's start, read as its run reads a
            // statement it continues with.
            if !head.is_empty() || checkpoint.offset != checkpoint.statement {
                return None;
            }
            run.at_statement = true;
        } else {
            let mut closing = Closing {
                closed: &mut run.closed,
                written: &mut run.written,
                excess: &mut run.excess,
                founding: &mut run.founding,
                findings: &mut run.findings,
                draws: false,
                drawn: &mut run.drawn,
                owned: &mut None,
                ends: false,
            };
            if !run.reader.read_head(head, at as usize, &mut closing) {
                return None;
            }
            // Where it resumed it: the line the statement begins on is
            // behind the resume (`StatementStart`).
            run.findings.begin(StatementStart { offset: start.offset, line: start.line });
        }
        (run.tuples, run.place) = (checkpoint.row, checkpoint.place);
        Some(run)
    }

    /// The run of no statement an [`Entry`] ended with, at `start`: its
    /// lines are the next entry's, so it ends at the first it reads.
    pub fn without_statement(start: &RunStart) -> Self {
        let run = Self::new(start, Box::default());
        Self { end: start.offset, end_line: start.line, statementless: true, ..run }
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

    /// A blank line between its statements, `line` its offset and its
    /// length: kept, the longest first, until the next line it reads takes
    /// it ([`take_blank`](Self::take_blank)) — a blank line no statement
    /// follows lies past its end, outside its block.
    pub fn blank_line(&mut self, line: ScannedLine) {
        self.blank = ScannedLine::fold(self.blank, Some(line));
    }

    /// The longest blank line since the last line it read, which the line
    /// it reads next puts inside it.
    pub fn take_blank(&mut self) -> Option<ScannedLine> {
        self.blank.take()
    }

    /// Whether `line`, between statements, continues the run: it opens
    /// `INSERT INTO` this run's table, or it is the statement a run resumed
    /// at a `DEFAULT VALUES` checkpoint stands at.
    pub fn continues(&self, line: &[u8]) -> bool {
        if self.statementless {
            return false;
        }
        if self.at_statement {
            return true;
        }
        restates(&self.prefix, line)
            || target(line).is_some_and(|((schema, table), _)| {
                qualified(schema.as_deref(), &table) == self.table
            })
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
    ///
    /// **Where its read loop `draws`, it stops at a tuple whose row has an
    /// excess not yet drawn** ([`Excess`]): the tuples before it are handed
    /// out, none after, and the `(` it stopped at is answered — where the
    /// next line is read from, the excess drawn first
    /// ([`drawn`](Self::drawn); `docs/design/decisions.md`, "D189").
    pub fn read(
        &mut self,
        buf: &[u8],
        base: u64,
        line: Range<u64>,
        (number, begins, draws): (FileLine, bool, bool),
    ) -> Option<u64> {
        debug_assert!(
            self.closed.is_empty() && self.ends.is_empty(),
            "a line read before its last's tuples and statements went out"
        );
        self.written.clear();
        self.current = None;
        self.stopped = None;
        self.at_statement = false;
        self.last_line = number;
        let (base, end) = (base as usize, line.end as usize);
        let mut from = line.start as usize;
        if begins {
            self.reader.begin(from);
            self.findings.begin(StatementStart { offset: line.start, line: number });
            self.place = 0;
            self.statement_line = number;
        }
        // A piece's: whether it reads past its limit, the tuple the piece
        // before owns, and whether the statement in flight is the one it was
        // entered inside — only ever the line's first.
        let mut unowned = None;
        let (finishing, owned, mut entering) = match self.piece.as_deref_mut() {
            None => (false, &mut unowned, false),
            Some(piece) => {
                piece.read = true;
                let entering = self.findings.statement.as_ref().is_some_and(|s| s.entered);
                (piece.finishing.is_some(), &mut piece.owned, entering)
            }
        };
        let mut closing = Closing {
            closed: &mut self.closed,
            written: &mut self.written,
            excess: &mut self.excess,
            founding: &mut self.founding,
            findings: &mut self.findings,
            draws,
            drawn: &mut self.drawn,
            owned,
            ends: finishing,
        };
        // What it read of the statement a piece was entered inside: its
        // tuples, where its head ends, and whether it closed.
        let mut entered: Option<(u64, Option<usize>, bool)> = None;
        loop {
            let before = closing.closed.len();
            let statement = self.reader.line(buf, base, from..end, &mut closing);
            // Each tuple it closed is of the statement in flight, its `(` on
            // this line or, opened on an earlier one, where that line left
            // it.
            let head_end = self.reader.head_end().map(|at| at as u64);
            for closed in closing.closed.range_mut(before..) {
                closed.line = match self.open_tuple {
                    Some((open, on)) if open == closed.offset && open < line.start => on,
                    // `DEFAULT VALUES`, whose checkpoint is its statement's.
                    _ if head_end.is_none() => self.statement_line,
                    _ => number,
                };
                closed.place = self.place;
                closed.statement = self.reader.statement_start() as u64;
                closed.head_end = head_end;
                self.place += 1;
            }
            if entering {
                entering = false;
                let tuples = (closing.closed.len() - before) as u64;
                entered = Some((tuples, self.reader.head_end(), statement.is_some()));
            }
            let Some(statement) = statement else { break };
            let (read, vertical_tab) = closing.findings.close(statement.refused);
            // Its `;` is on this line, after every tuple it closed.
            let preceding = self.tuples + closing.closed.len() as u64;
            let closed = StatementEnd { line: number, read, vertical_tab };
            self.ends.push_back((preceding, closed));
            if statement.end >= end {
                break;
            }
            from = statement.end;
            self.reader.begin(from);
            self.place = 0;
            self.statement_line = number;
            closing.findings.begin(StatementStart { offset: line.start, line: number });
        }
        if let (Some((tuples, head_end, closed)), Some(piece)) = (entered, &mut self.piece) {
            piece.entered_read(tuples, head_end.map(|at| at as u64), closed);
        }
        // A tuple left open is on this line where its `(` is.
        self.open_tuple = match self.reader.open_tuple().map(|at| at as u64) {
            Some(at) if at >= line.start => Some((at, number)),
            Some(_) => self.open_tuple,
            None => None,
        };
        self.stopped = match self.reader.stop() {
            Some(Stop::At(at)) => Some(at as u64),
            Some(Stop::Past) | None => None,
        };
        self.stopped
    }

    /// The tuple whose excess its read loop draws before the tuple is read
    /// again and written, and that excess: set where its reader stopped at
    /// it ([`read`](Self::read)), `None` once the tuple closes.
    pub fn drawn(&self) -> Option<Excess> {
        self.drawn
    }

    /// **The statement in flight, closed by the run's end** with no `;`
    /// (D172) and named by the last line it read ([`RunEnd::unclosed`]):
    /// `None` between statements.
    pub fn unclosed(&mut self) -> Option<StatementEnd> {
        debug_assert!(self.ends.is_empty(), "a run ended before its statements went out");
        if !self.in_statement() {
            return None;
        }
        let (read, vertical_tab) = self.findings.close(self.reader.refused());
        Some(StatementEnd { line: self.last_line, read, vertical_tab })
    }

    /// Its first statement a read cannot take as written and its first
    /// holding a `\v` ([`RunEnd::unread`], [`RunEnd::vertical_tab`]), the
    /// statement in flight closed where the run ends it.
    pub fn findings(&mut self) -> (Option<(StatementStart, Construct)>, Option<StatementStart>) {
        let refused = self.reader.refused();
        self.findings.close(refused);
        (self.findings.unread, self.findings.vertical_tab)
    }

    /// The first byte the next buffer must hold: the statement in flight's,
    /// or a tuple's, as the reader says, or the `(` the reader stopped at —
    /// none between statements.
    pub fn held_from(&self) -> Option<u64> {
        let reader = self.in_statement().then(|| self.reader.held_from()).flatten();
        self.stopped.or(reader.map(|at| at as u64))
    }

    /// **The end of a statement a line closed, once every tuple before it
    /// is handed out**, to hand out ahead of the next tuple
    /// ([`next_tuple`](Self::next_tuple)).
    pub fn next_statement_end(&mut self) -> Option<StatementEnd> {
        let &(_, end) = self.ends.front().filter(|(preceding, _)| *preceding == self.tuples)?;
        self.ends.pop_front();
        // The last tuple's row is its event's alone.
        self.current = None;
        Some(end)
    }

    /// The next tuple a line closed, not yet handed out, as its event, its
    /// row then [`row`](Self::row)'s — a checkpoint where it is the first in
    /// its window of the run's data, the first handed out excepted: the
    /// run's, which its header resumes at, or the checkpoint a resumed run
    /// stands at ("D181").
    pub fn next_tuple(&mut self) -> Option<RunTuple> {
        let Closed { offset, end, row, line, place, statement, head_end } =
            self.closed.pop_front()?;
        let index = self.tuples;
        self.tuples += 1;
        self.current = Some(row);
        let window = offset.saturating_sub(self.data) / self.window();
        let checkpoint = || match head_end {
            Some(head_end) => {
                let head = head_end - statement;
                Checkpoint { offset, line, row: index, statement, head, place }
            }
            // `DEFAULT VALUES`: resumed at its statement's start.
            None => Checkpoint { offset: statement, line, row: index, statement, head: 0, place },
        };
        match self.last_window {
            Some(last) if last != window => self.checkpoints.push(checkpoint()),
            Some(_) => {}
            // A piece's first, which the pieces before it decide.
            None => {
                if let Some(piece) = &mut self.piece {
                    piece.first = Some((checkpoint(), window));
                }
            }
        }
        self.last_window = Some(window);
        Some(RunTuple { offset, end, index, place })
    }

    /// **Where its next tuple starts, where the last line it read shows
    /// it**: the next tuple that line closed and not yet handed out, else the
    /// `(` of the one it ended inside — `None` where the next starts on a
    /// line not yet read.
    pub fn next_start(&self) -> Option<u64> {
        let closed = self.closed.front().map(|closed| closed.offset);
        closed.or(self.open_tuple.map(|(at, _)| at)).or(self.stopped)
    }

    /// **Drop the rows it wrote**, every tuple it closed having been handed
    /// out and its read loop's chunk having run out of events: so a row past
    /// twice its tuple is gone by the next draw, which returns its excess
    /// (`docs/design/decisions.md`, "D189").
    pub fn drop_rows(&mut self) {
        debug_assert!(self.closed.is_empty(), "rows dropped before their tuples went out");
        self.written.clear();
        self.current = None;
    }

    /// The largest excess of a row it wrote or checked ([`RunEnd::row_excess`]).
    pub fn excess(&self) -> Option<Excess> {
        self.excess
    }

    /// The checkpoints it placed ([`RunEnd::checkpoints`]).
    pub fn take_checkpoints(&mut self) -> Vec<Checkpoint> {
        std::mem::take(&mut self.checkpoints)
    }

    /// The row written for the tuple last handed out, or why none was —
    /// `None` where none was handed out since the last line, and where that
    /// tuple was checked and not refused ("D193").
    pub fn row(&self) -> Option<Result<RunRow<'_>, Unwritten>> {
        match self.current.as_ref()? {
            Ok(TupleRow::Written(at)) => Some(Ok(self.written.at(at))),
            Ok(TupleRow::Checked { .. }) => None,
            Err(unwritten) => Some(Err(*unwritten)),
        }
    }
}

// **A piece of the run** (`docs/design/decisions.md`, "D194", "D195"): where
// one is entered and where it leaves the run, what it answers, and the run's
// read as a piece's. `crate::scan::RunPiece` drives one, and
// `crate::scan::RunFold` folds the answers.

/// **Where a line's start inside a run stands in its statements**, which a
/// piece is entered at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    /// Between statements, the next line holding a token beginning one.
    Statements,
    /// Between a statement's tuples, its head read, a `(` expected next,
    /// its tuples as wide as `arity` where its column list or its first
    /// tuple says.
    Tuples { arity: Option<usize> },
    /// Inside a tuple the piece before owns, which it reads past to its `)`,
    /// then between its statement's tuples, each `arity` wide.
    Owned { arity: usize },
}

/// **The place a cut line names**: a line beginning with `line` restating
/// `prefix`, the run's, as its statements begin, between statements; one
/// opening `\t(`, as `--rows-per-insert` begins a statement's tuples, between
/// them, as wide as `founding` kept its statements' — `None` for any other
/// line (`docs/design/decisions.md`, "D196").
fn cut_place(prefix: &[u8], founding: &Founding, line: &[u8]) -> Option<At> {
    if restates(prefix, line) {
        return Some(At::Statements);
    }
    let arity = founding.kept.as_ref().map(|(_, width)| *width);
    line.starts_with(b"\t(").then_some(At::Tuples { arity })
}

/// What a run reads every piece of it under: its table, its setting, its
/// columns and its statement in flight's layout as founded so far, and where
/// its checkpoints and rows go.
#[derive(Debug, Clone, PartialEq)]
struct RunState {
    table: String,
    prefix: Box<[u8]>,
    strings: bool,
    founding: Founding,
    data: u64,
    spacing: u64,
    gathered: Option<u64>,
    keeps: bool,
    outgrows: usize,
}

/// How a piece is entered.
#[derive(Debug, Clone)]
enum How {
    /// At a place, which a guess can name.
    Place { lexer: LineEntry, at: At },
    /// Exactly where the piece before left the run's read.
    Exact(Box<Exact>),
}

/// The run's read exactly at a line's start: its reader, the first byte it
/// holds, the tuple open there, which the piece before owns, and the line its
/// statement in flight begins on.
#[derive(Debug, Clone)]
struct Exact {
    reader: InsertReader,
    held_from: Option<u64>,
    owned: Option<u64>,
    statement_line: FileLine,
}

/// **Where a piece of a run is entered**: a place ([`RunEntry::guess`]), or
/// exactly where the piece before left the run's read ([`RunExit::exact`]).
#[derive(Debug, Clone)]
pub struct RunEntry {
    state: RunState,
    how: How,
}

impl RunEntry {
    /// **The same run entered at a place**: `at`, its lexer in `lexer` — what
    /// a guess at a line's start names.
    pub fn guess(&self, lexer: LineEntry, at: At) -> Self {
        Self { state: self.state.clone(), how: How::Place { lexer, at } }
    }

    /// **The guess a cut line names**, `line` its first bytes: the same run,
    /// no statement's header pending, entered between tokens at the place
    /// it names — `None` where it is no cut line, or where no statement of
    /// the run has kept a layout yet, which a tuple of a later one would be
    /// written in (`docs/design/decisions.md`, "D196").
    pub fn at_cut(&self, line: &[u8]) -> Option<Self> {
        self.state.founding.kept.as_ref()?;
        let at = cut_place(&self.state.prefix, &self.state.founding, line)?;
        let mut state = self.state.clone();
        state.founding.pending = None;
        Some(Self { state, how: How::Place { lexer: LineEntry::Code, at } })
    }

    /// **Whether its run opened at a statement**, not at a `TABLE DATA` entry
    /// no statement follows, a run of none (`docs/design/decisions.md`,
    /// "D174"), which has nothing to cut — and `false` for a run resumed at a
    /// `DEFAULT VALUES` checkpoint, whose prefix is none, no piece entering
    /// from it.
    pub fn opens_statement(&self) -> bool {
        !self.state.prefix.is_empty()
    }

    /// **Whether a cut line names a guess over it** ([`at_cut`](Self::at_cut)):
    /// a statement of its run has kept a layout.
    pub fn guesses(&self) -> bool {
        self.state.founding.kept.is_some()
    }

    /// **The bytes of a line's start [`at_cut`](Self::at_cut) reads**: it
    /// answers of a line's first this many, or of a shorter line whole, what
    /// it answers of the line — the run's `INSERT INTO` and the byte after
    /// it, or `\t(`.
    pub fn cut_head(&self) -> usize {
        (self.state.prefix.len() + 1).max(2)
    }

    /// The place it names, `None` where it is exact.
    pub fn place(&self) -> Option<(LineEntry, At)> {
        match self.how {
            How::Place { lexer, at } => Some((lexer, at)),
            How::Exact(_) => None,
        }
    }

    /// The lexer state a line's start it stands at is in, `None` outside the
    /// set.
    #[cfg(test)]
    pub(crate) fn lexer(&self) -> Option<LineEntry> {
        match &self.how {
            How::Place { lexer, .. } => Some(*lexer),
            How::Exact(exact) => LineEntry::of(exact.reader.lexer()),
        }
    }

    /// The first byte a piece entered here holds, which the buffer handed it
    /// begins at: the head of the statement it stands in, or the tuple, where
    /// it is exact and those begin behind it.
    pub fn held_from(&self) -> Option<u64> {
        match &self.how {
            How::Place { .. } => None,
            How::Exact(exact) => exact.held_from,
        }
    }
}

/// **Where a piece left its run**: the run's read exactly at its limit, and
/// the place it stands in there, where it is one, on the line the piece
/// numbers it.
#[derive(Debug, Clone)]
pub struct RunExit {
    exact: RunEntry,
    place: Option<RunEntry>,
    at: (u64, FileLine),
}

impl RunExit {
    /// The line's start it stands at, where the piece after it is entered.
    pub fn at(&self) -> u64 {
        self.at.0
    }

    /// The line that line's start begins, numbered as the piece numbered its
    /// lines: a piece entered there exactly is entered on it.
    pub fn line(&self) -> FileLine {
        self.at.1
    }

    /// The run's read exactly at the limit, which a piece entered there reads
    /// on from as the serial read does.
    pub fn exact(&self) -> &RunEntry {
        &self.exact
    }

    /// The place the limit stands in, where it is one: between statements,
    /// between tuples, or inside a straddling tuple, which the piece after
    /// reads past to its `)`.
    pub fn place(&self) -> Option<&RunEntry> {
        self.place.as_ref()
    }

    /// **Whether a piece entered at `guess` reads what one entered here
    /// reads**: the limit stands at the place it names, under the same
    /// columns and layout.
    pub fn settles(&self, guess: &RunEntry) -> bool {
        self.place.as_ref().is_some_and(|place| {
            place.state == guess.state && place.place().is_some() && place.place() == guess.place()
        })
    }
}

/// What a statement has met: the first refusal of a tuple's row or of the
/// statement, and whether a tuple of it holds a `\v` (`StatementEnd`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Met {
    pub unread: Option<Construct>,
    pub vertical_tab: bool,
}

/// **What a piece read of the statement it was entered inside.**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnteredStatement {
    /// Its tuples the piece handed out.
    pub tuples: u64,
    /// Where its head ends, where the piece was entered exactly and the head
    /// is read: what a guessed piece's checkpoints in it take.
    pub head_end: Option<u64>,
    /// Whether it ended in the piece, at its `;` or the run's end.
    pub closed: bool,
    pub met: Met,
}

/// **A statement begun in a piece and in flight at its exit**: the line it
/// begins on, where it begins, where its head ends once read, its
/// statement's line, its tuples so far, and what they met.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BegunStatement {
    pub start: StatementStart,
    pub statement: u64,
    pub head_end: Option<u64>,
    pub line: FileLine,
    pub tuples: u64,
    pub met: Met,
}

/// **What a piece answers of its run**, relative to its entry: its tuples
/// counted from its first, and those of the statement it was entered inside
/// from its entry.
#[derive(Debug, Clone)]
pub struct PieceEnd {
    /// Where it left its run, `None` where the run ended in it.
    pub exit: Option<RunExit>,
    /// The run's end where it ended in it, as the piece reads it.
    pub end: Option<Box<RunEnd>>,
    /// Whether it was entered exactly, so the statement it was entered
    /// inside has its start and head in its reader.
    pub exact: bool,
    /// The tuples it handed out.
    pub tuples: u64,
    /// What it read of the statement it was entered inside, `None` where it
    /// was entered between statements.
    pub entered: Option<EnteredStatement>,
    /// A statement it began, in flight at its exit.
    pub begun: Option<BegunStatement>,
    /// Its first statement a read cannot take, and its first holding a `\v`,
    /// among those it began and ended.
    pub unread: Option<(StatementStart, Construct)>,
    pub vertical_tab: Option<StatementStart>,
    /// Its first tuple's checkpoint and window: one where the tuple before it
    /// is in another window.
    pub first: Option<(Checkpoint, u64)>,
    /// Its other checkpoints, and the window of its last tuple.
    pub checkpoints: Vec<Checkpoint>,
    pub last_window: Option<u64>,
    /// Its longest hold, and the blank lines between statements at its exit,
    /// which the run's are once a statement follows them.
    pub longest_line: Option<ScannedLine>,
    pub blank: Option<ScannedLine>,
    /// Past its last line, that line's end's line and its own, `None` where
    /// it read none.
    pub last_line: Option<(u64, FileLine, FileLine)>,
    pub row_excess: Option<Excess>,
}

/// **A run's read, a piece's**: its limit, how it was entered, and where it
/// stands against both (`Run::piece`).
#[derive(Debug)]
pub(super) struct Piece {
    limit: u64,
    /// Whether it stops only at a cut line at or past its limit, reading on
    /// over any other ("D196").
    cuts: bool,
    exact: bool,
    /// The `(` of the tuple the piece before it owns, which it reads past
    /// and hands on to no one.
    owned: Option<u64>,
    /// The statement it was entered inside: the tuples it read of it, where
    /// its head ends as read, and whether a `;` closed it.
    entered: Option<(u64, Option<u64>, bool)>,
    /// Past its limit inside a tuple it owns: the run's read at the limit,
    /// the lexer's state there, and that line's start and number.
    finishing: Option<(RunEntry, Option<LineEntry>, (u64, FileLine))>,
    exit: Option<RunExit>,
    done: bool,
    /// Whether it read a line.
    read: bool,
    first: Option<(Checkpoint, u64)>,
}

impl Piece {
    /// A line it read handed out `tuples` of the statement it was entered
    /// inside, all told, its head ending at `head_end`, and `closed` it.
    pub(super) fn entered_read(&mut self, tuples: u64, head_end: Option<u64>, closed: bool) {
        if let Some(entered) = &mut self.entered {
            *entered = (entered.0 + tuples, head_end, closed);
        }
    }
}

/// What a line at or past a piece's limit is to it.
pub(super) enum Reach {
    /// Its line, or a line of the tuple it owns.
    Read,
    /// The next piece's: it stops before it.
    Stop,
}

impl Run {
    /// **A run's piece entered at `entry`, at `at`, a line's start on
    /// `line`, read to `limit`**, stopping only at a cut line there where it
    /// `cuts`.
    pub(super) fn entered(
        entry: &RunEntry,
        at: u64,
        line: FileLine,
        (limit, cuts): (u64, bool),
    ) -> Self {
        let state = &entry.state;
        let strings = state.strings;
        let (reader, owned, statement_line) = match &entry.how {
            How::Place { lexer, at: At::Statements } => {
                debug_assert_eq!(*lexer, LineEntry::Code, "between statements between tokens");
                (InsertReader::new(strings), None, line)
            }
            How::Place { lexer, at: At::Tuples { arity } } => {
                let within = Within::Tuples { arity: *arity };
                (InsertReader::entered(strings, *lexer, at as usize, within), None, line)
            }
            How::Place { lexer, at: At::Owned { arity } } => {
                let within = Within::Owned { arity: *arity };
                (InsertReader::entered(strings, *lexer, at as usize, within), None, line)
            }
            How::Exact(exact) => (exact.reader.clone(), exact.owned, exact.statement_line),
        };
        let start = RunStart {
            schema: None,
            table: state.table.clone(),
            offset: at,
            line,
            strings: strings.into(),
        };
        let mut run = Self::new(&start, state.prefix.clone());
        run.reader = reader;
        run.founding = state.founding.clone();
        run.written = Written { keeps: state.keeps, ..Written::new(state.outgrows) };
        (run.data, run.spacing, run.gathered) = (state.data, state.spacing, state.gathered);
        (run.end, run.statement_line) = (at, statement_line);
        let inside = run.in_statement();
        if inside {
            run.findings.enter(StatementStart { offset: at, line });
        }
        let exact = matches!(entry.how, How::Exact(_));
        run.piece = Some(Box::new(Piece {
            limit,
            cuts,
            exact,
            owned,
            entered: inside.then_some((0, None, false)),
            finishing: None,
            exit: None,
            done: false,
            read: false,
            first: None,
        }));
        run
    }

    fn state(&self) -> RunState {
        RunState {
            table: self.table.clone(),
            prefix: self.prefix.clone(),
            strings: self.reader.standard_strings(),
            founding: self.founding.clone(),
            data: self.data,
            spacing: self.spacing,
            gathered: self.gathered,
            keeps: self.written.keeps,
            outgrows: self.written.outgrows,
        }
    }

    /// **Its read exactly at the line's start it stands at**, between two
    /// lines: what a piece entered there reads on from.
    pub(super) fn entry(&self) -> RunEntry {
        let exact = Exact {
            reader: self.reader.clone(),
            held_from: self.held_from(),
            owned: self.reader.open_tuple().map(|at| at as u64),
            statement_line: self.statement_line,
        };
        RunEntry { state: self.state(), how: How::Exact(Box::new(exact)) }
    }

    /// The place the line's start it stands at is in, where it is one.
    fn place_here(&self) -> Option<RunEntry> {
        let lexer = LineEntry::of(self.reader.lexer())?;
        let at = if self.in_statement() {
            match self.reader.within()? {
                Within::Tuples { arity } => At::Tuples { arity },
                Within::Owned { arity } => At::Owned { arity },
            }
        } else {
            (lexer == LineEntry::Code).then_some(At::Statements)?
        };
        Some(RunEntry { state: self.state(), how: How::Place { lexer, at } })
    }

    /// **What the line at `offset`, on `number` and beginning with `line`,
    /// is to its piece**: read where it starts before the limit, or is of a
    /// tuple it owns, or, where the piece stops only at a cut line, is none;
    /// at the first past it, its exit is taken, and it stops there unless a
    /// tuple it owns is open.
    pub(super) fn reach(&mut self, offset: u64, number: FileLine, line: &[u8]) -> Reach {
        let Some(piece) = &self.piece else { return Reach::Read };
        if piece.done {
            return Reach::Stop;
        }
        if piece.finishing.is_some() || offset < piece.limit {
            return Reach::Read;
        }
        if piece.cuts && cut_place(&self.prefix, &self.founding, line).is_none() {
            return Reach::Read;
        }
        let exact = self.entry();
        let open = self.reader.open_tuple().is_some();
        let (lexer, place) = (LineEntry::of(self.reader.lexer()), self.place_here());
        let piece = self.piece.as_mut().expect("a piece");
        if open {
            piece.finishing = Some((exact, lexer, (offset, number)));
            return Reach::Read;
        }
        piece.exit = Some(RunExit { exact, place, at: (offset, number) });
        piece.done = true;
        Reach::Stop
    }

    /// **A line of a tuple it owns past its limit was read**: done once the
    /// tuple's `)` is, its exit the place inside it at the limit, or once its statement is
    /// refused, its exit no place — not where it stopped at the tuple to draw
    /// its row's excess, reading it again (`docs/design/decisions.md`,
    /// "D189").
    pub(super) fn after_line(&mut self) {
        let Some(piece) = &mut self.piece else { return };
        if piece.finishing.is_none() || self.stopped.is_some() {
            return;
        }
        let place = if self.reader.stop() == Some(Stop::Past) {
            let (_, lexer, _) = piece.finishing.as_ref().expect("finishing");
            let at = self.reader.arity().map(|arity| At::Owned { arity });
            match (lexer, at) {
                (Some(lexer), Some(at)) => Some((*lexer, at)),
                _ => None,
            }
        } else if self.reader.open_tuple().is_none() {
            None
        } else {
            return;
        };
        let state = place.is_some().then(|| self.state());
        let piece = self.piece.as_mut().expect("a piece");
        let (exact, _, at) = piece.finishing.take().expect("finishing");
        let place = place
            .zip(state)
            .map(|((lexer, at), state)| RunEntry { state, how: How::Place { lexer, at } });
        piece.exit = Some(RunExit { exact, place, at });
        piece.done = true;
    }

    /// **Its run ends before a tuple it owns past its limit closes**: the
    /// piece after it reads that end, and its exit is no place.
    pub(super) fn finish_short(&mut self) {
        let Some(piece) = &mut self.piece else { return };
        let (exact, _, at) = piece.finishing.take().expect("finishing");
        piece.exit = Some(RunExit { exact, place: None, at });
        piece.done = true;
    }

    /// Whether it reads a piece past its limit, inside a tuple it owns.
    pub(super) fn finishing(&self) -> bool {
        self.piece.as_ref().is_some_and(|piece| piece.finishing.is_some())
    }

    /// Whether it reads a piece that has reached its exit.
    pub(super) fn piece_done(&self) -> bool {
        self.piece.as_ref().is_some_and(|piece| piece.done)
    }

    /// Whether it reads a piece.
    pub(super) fn is_piece(&self) -> bool {
        self.piece.is_some()
    }

    /// **What its piece answers**, `longest_line` its longest hold and `end`
    /// the run's end where it ended in it.
    pub(super) fn piece_end(
        &mut self,
        longest_line: Option<ScannedLine>,
        end: Option<Box<RunEnd>>,
    ) -> PieceEnd {
        let piece = self.piece.take().expect("a piece");
        let exact = piece.exact;
        let in_flight = self.findings.statement.as_ref();
        let entered = piece.entered.map(|(tuples, read_head, by_semicolon)| {
            let closed = self.findings.entered.is_some();
            let met = match self.findings.entered {
                Some(met) => met,
                None => self.findings.met().unwrap_or_default(),
            };
            let head =
                if by_semicolon { read_head } else { self.reader.head_end().map(|at| at as u64) };
            EnteredStatement { tuples, head_end: head.filter(|_| exact), closed, met }
        });
        let begun =
            in_flight.filter(|statement| !statement.entered).map(|statement| BegunStatement {
                start: statement.line,
                statement: self.reader.statement_start() as u64,
                head_end: self.reader.head_end().map(|at| at as u64),
                line: self.statement_line,
                tuples: self.place,
                met: Met { unread: statement.unread, vertical_tab: statement.vertical_tab },
            });
        // Taken for the run's end where it ended in the piece.
        let checkpoints = match &end {
            Some(end) => end.checkpoints.clone(),
            None => std::mem::take(&mut self.checkpoints),
        };
        PieceEnd {
            exit: piece.exit,
            end,
            exact,
            tuples: self.tuples,
            entered,
            begun,
            unread: self.findings.unread,
            vertical_tab: self.findings.vertical_tab,
            first: piece.first,
            checkpoints,
            last_window: self.last_window,
            longest_line,
            blank: self.blank,
            last_line: piece.read.then_some((self.end, self.end_line, self.last_line)),
            row_excess: self.excess,
        }
    }
}

// After every reader's keyword. `emitter_register.py` reads this file only to
// its first `#[cfg(test)]`, a field's well above, so it collects no keyword
// past that line.
#[cfg(test)]
impl Run {
    /// The row bytes it keeps allocated, its buffer's capacity and what it
    /// maps ([`Written`]).
    pub fn written_allocated(&self) -> (usize, Option<usize>) {
        let written = &self.written;
        (written.small.capacity(), written.mapped.as_ref().map(LineMapping::mapped))
    }

    /// How many of its statements' layouts it settled afresh, the rest kept
    /// from the statement before ([`Founding`]).
    pub fn layouts_settled(&self) -> usize {
        self.founding.settled
    }
}
