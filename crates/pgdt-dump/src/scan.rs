//! Line-anchored structural scanner for `pg_dump` plain-format files.
//!
//! [`Scanner`] is a pure synchronous state machine. It owns or copies none of
//! the bytes it scans but the names a header states, an open dollar quote's tag,
//! an `INSERT` run's table prefix and the rows it writes for one ([`run`]): the
//! caller owns a buffer, hands it out as a slice, and the scanner reports how
//! much of it was consumed. That keeps the events zero-copy and lets the same
//! state machine serve every driver: the serial read loops through
//! [`ChunkedScanner`] (`chunked`), and a piece of `pgdt_mapping`'s interior
//! split over each read it makes ([`piece`]).
//!
//! Robustness rules this implements (see `docs/design/decisions.md`,
//! "D23"):
//!
//! * `COPY` detection is line-anchored. Row data may contain a literal
//!   `COPY ... TO stdout;` mid-line, and a non-anchored search would misfire.
//! * While inside a COPY block the scanner looks for nothing but the `\.`
//!   terminator, so data can never be mistaken for structure. COPY TEXT
//!   escapes a literal backslash as `\\`, so a line that *is* exactly `\.` is
//!   unambiguously the terminator. Each row's line ending is held to its
//!   block's first row's, as a restore holds it (I91), by the pass that
//!   enters the block at its header, an interior piece recording its rows'
//!   for the leader (`Endings`); a block whose first row ends in a bare CR
//!   is not held (`KD101`).
//! * psql meta-command lines (`\restrict`, `\unrestrict`, `\connect`, and any
//!   other leading-backslash line) are ordinary [`Event::Line`]s: outside a
//!   block only a line matching the full `COPY ... FROM stdin;` grammar, a
//!   bare `BEGIN;` opening the large-object region, an `INSERT INTO` opening
//!   a run, or a `TABLE DATA` entry's comment no statement follows, is
//!   structural.
//! * Outside a block and the large-object region every line is lexed
//!   ([`crate::lex`]), and only a line that begins between tokens can be
//!   structural, and only one opening a run if it touches a dollar-quoted
//!   body: one that begins inside a string, a quoted identifier or a
//!   comment is that region's content.
//! * **The scanner says where a statement ends**, on each [`Line`] it
//!   surfaces: at psql's `;`, the first outside every region at no
//!   parenthesis's depth (I96), found by the one [`StatementScan`] its lexer
//!   is part of. A statement its producer left without a `;` ends, as the
//!   map closes it, where a dollar-quoted body closes, at a `--` line between
//!   tokens, and at a `COPY` header or a large-object region's `BEGIN;`
//!   (`docs/design/decisions.md`, "D172").
//! * **An `INSERT` run is read here**, as a block is ([`run`]): recognised
//!   at a line opening `INSERT INTO` where no statement is in flight, each
//!   line of it handed to the tuple reader, whose lexer is the run's, and
//!   its start, each tuple and its end surfaced as events
//!   (`docs/design/decisions.md`, "D33"), each tuple's row written by the
//!   scanner ([`Scanner::run_row`], "D175"), and a `TABLE DATA` entry no
//!   statement follows read as a run of no rows ("D174").

mod chunked;
mod measure;
mod piece;
mod run;

use std::ops::ControlFlow;

use self::run::{Entered, Entry, Reach, Run, run_target};
use crate::insert::{DeclaredColumn, StatementScan};
use crate::lex::{Region, opens_with_line_comment, standard_conforming_strings};
use pgdt_core::{BlockHeader, is_terminator, parse_copy_header};
use pgdt_core::{Error, LINE_BOUND, LineOf, Position, Result, RowEndingRefusal};
use pgdt_io::SCAN_CHUNK_DEFAULT_SIZE_BYTES;
use pgdt_model::{BlockAddress, FileLine, RowSyntax, RunCheckpoint, StandardStrings};

pub(crate) use self::chunked::scan_in;
pub use self::chunked::{
    Absorbing, Begun, ChunkCarry, ChunkEvents, ChunkPass, ChunkedRunPiece, ChunkedScanner, Drawing,
    FieldFold, GivenUp, Here, LineMapping, Passes, PastOwn, ReadOptions, Reading, ReadsChunks,
    RunChunk, RunPieceEvents, ScanOptions, Scanned, StreamedLine, announce_read_loop,
    draw_absorbed, draw_here, draw_past_own, held_charge, line_rows, scan,
};
#[cfg(any(test, feature = "test-support"))]
pub use self::chunked::{with_checkpoint_spacing, with_line_bound};
pub use self::measure::ScannedLine;
#[cfg(any(test, feature = "test-support"))]
pub use self::piece::scan_piece;
pub use self::piece::{
    BlockEndings, PieceEntry, PieceScan, ReadScan, RunFold, RunPiece, folding, merge, scan_read,
};
pub use self::run::{
    At, BegunStatement, Checkpoint, EnteredStatement, Excess, Met, PieceEnd,
    RUN_CHECKPOINT_SPACING, RUN_ROW_FACTOR, RunEnd, RunEntry, RunExit, RunRow, RunStart, RunTuple,
    StatementEnd, StatementStart, Unwritten,
};

/// **Whether a line a read loop carries may write an `INSERT` run's rows**
/// beside it, as its scanner says at the end of each chunk: a run's line,
/// one outside a block and a run that opens `INSERT INTO`, or neither — so
/// what it holds past its chunk is charged with the rows it may write
/// ([`held_charge`]; `docs/design/decisions.md`, "D187").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum RunLine {
    /// Neither: a block's, the large-object region's, or a piece's.
    #[default]
    No,
    /// A line of the run the scanner reads.
    Run,
    /// A line outside a block and a run, a run's first where it opens
    /// `INSERT INTO`.
    Opens,
}

/// The start of a COPY data block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyStart {
    pub header: BlockHeader,
    /// Absolute file offset of the header line's first byte — the `C` in
    /// `COPY`, but where spaces or tabs come before it.
    pub header_offset: u64,
    /// Absolute file offset of the first data byte, just past the header
    /// line's newline.
    pub data_offset: u64,
    /// The line the header is on, as psql numbers it (I102).
    pub line: FileLine,
}

/// One raw data row inside a COPY block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row<'a> {
    /// Absolute file offset of the row's first byte.
    pub offset: u64,
    /// Zero-based index of the row within its COPY block.
    pub index: u64,
    /// The row line with its terminating newline stripped, and a `\r` before
    /// it unless a backslash escapes it, when it is the last field's own byte
    /// (I91). Fields are still delimiter-separated and still escaped; use
    /// [`pgdt_core::split_fields`] and [`pgdt_core::unescape_field`].
    pub raw: &'a [u8],
}

/// One data row a read loop counted without holding its bytes: a row of a
/// block whose rows are streamed ([`ChunkEvents::stream_rows`]) that a
/// whole chunk after the one it began in passed inside. Every other row of such a block is still a
/// [`Row`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamedRow {
    /// Absolute file offset of the row's first byte.
    pub offset: u64,
    /// Zero-based index of the row within its COPY block.
    pub index: u64,
    /// The row's bytes, its line ending included.
    pub len: u64,
    /// The row's fields, as [`pgdt_core::split_fields`] counts its line's,
    /// so a reader holds it to its header's width as it holds a [`Row`].
    pub fields: usize,
}

/// The end of a COPY data block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyEnd {
    /// Absolute file offset of the `\.` terminator line.
    pub terminator_offset: u64,
    /// Absolute file offset just past the terminator line.
    pub end_offset: u64,
    /// Number of data rows in the block.
    pub row_count: u64,
    /// The block's longest data line, `None` where it holds no row — of the
    /// rows read since a resume, for a scanner resumed inside the block. What
    /// its record keeps ([`pgdt_model::BlockRecord::longest_line`]) once made
    /// relative to its data ([`ScannedLine::in_block`]).
    pub longest_line: Option<ScannedLine>,
}

/// One line encountered outside a COPY block, an `INSERT` run and the
/// large-object region that is neither a COPY header nor part of a
/// dollar-quoted string — DDL, comments,
/// blank lines, or a psql meta-command (`\connect`, `\restrict`, ...). This
/// is the raw material `crate::map::Builder::feed_line` classifies into
/// spans, using
/// `crate::ddl`'s grammar. No line reaches a `DumpMetadata` directly:
/// [`pgdt_model::DumpMetadata`] is derived from the finished spans
/// (`docs/design/decisions.md`, "D34"), never from a second pass. A COPY block's data
/// rows never reach this arm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line<'a> {
    /// Absolute file offset of the line's first byte.
    pub offset: u64,
    /// The line with its terminating newline stripped, and a `\r` before it
    /// too unless the line ends inside a quoted literal or identifier, where
    /// the `\r` is the value's own byte (I90).
    pub raw: &'a [u8],
    /// The line begins between tokens, not inside a string, a quoted
    /// identifier or a comment a line before it opened.
    pub between_tokens: bool,
    /// The line holds the `;` ending a statement: psql's, the first outside
    /// every region at no parenthesis's depth (I96), what follows it on the
    /// line being the next statement's.
    pub ends_statement: bool,
}

/// The start of a large-object data region — a `BEGIN;` line outside any
/// COPY block. `pg_backup_null.c`'s `_StartLOs()`/`_EndLOs()`
/// (`_StartBlobs()`/`_EndBlobs()` before v16) are the only emitter of a bare
/// `BEGIN;`/`COMMIT;` pair anywhere in plain `pg_dump` output (I12): a `plpgsql` `BEGIN`/`END` block never reaches this
/// arm at all, since it always sits inside a dollar-quoted function body,
/// which the scanner's dollar-quote tracking already filters out before this
/// check ever runs. Line-anchored and exact, the same rigor
/// [`is_terminator`] applies to `\.`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LargeObjectStart {
    /// Absolute file offset of the `BEGIN;` line.
    pub start_offset: u64,
}

/// The end of a large-object data region — the `COMMIT;` line closing a
/// `BEGIN;` opened by a prior [`LargeObjectStart`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LargeObjectEnd {
    /// Absolute file offset just past the `COMMIT;` line.
    pub end_offset: u64,
}

/// The point at which a dollar-quoted region closed, and nothing else.
///
/// **Position-only, deliberately.** `crate::map`'s statement accumulator
/// cannot otherwise observe that a `CREATE FUNCTION` ended: no
/// [`Event::Line`] is emitted for any line inside, entering or leaving a
/// dollar-quoted string — including the one carrying the statement's own
/// closing `;` — so without this the first such body in a TOC-comment-less
/// file absorbs every statement after it into one span. Surfacing the
/// *lines* stays rejected: it would leak a mapping concern into the scanner's event
/// contract, and span text is sliced from the file by offset anyway
/// (`docs/design/decisions.md`, "D30").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DollarQuoteEnd {
    /// Absolute file offset just past the line the region closed on — the
    /// same watermark a following span would start at.
    pub offset: u64,
}

/// An event emitted while scanning.
///
/// [`CopyStart`] and [`CopyEnd`] are boxed because either would set the
/// enum's size, and every event is moved several times on its way out of a
/// read loop. Each box costs one allocation a block and keeps every event's
/// move to a [`Row`]'s length. It is on the variant, not a `Box<BlockHeader>`
/// in [`CopyStart`]: the enum's size is the problem, and a public field keeps
/// no indirection. [`RunStart`] and [`RunEnd`] are boxed for the same reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event<'a> {
    CopyStart(Box<CopyStart>),
    Row(Row<'a>),
    StreamedRow(StreamedRow),
    CopyEnd(Box<CopyEnd>),
    RunStart(Box<RunStart>),
    RunTuple(RunTuple),
    RunStatementEnd(StatementEnd),
    RunEnd(Box<RunEnd>),
    Line(Line<'a>),
    DollarQuoteEnd(DollarQuoteEnd),
    LargeObjectStart(LargeObjectStart),
    LargeObjectEnd(LargeObjectEnd),
}

// An `Event` is no larger than a `Row` and its tag, so a variant regrowing it
// fails to build rather than lengthening every row's move.
const _: () = assert!(size_of::<Event<'static>>() <= size_of::<Row<'static>>() + size_of::<u64>());

/// **What a run's line closed, not yet handed out, as its next event**: a
/// statement's end once every tuple before it is out ([`StatementEnd`]), else
/// the next tuple.
fn closed_by_line(run: &mut Run) -> Option<Event<'static>> {
    match run.next_statement_end() {
        Some(end) => Some(Event::RunStatementEnd(end)),
        None => run.next_tuple().map(Event::RunTuple),
    }
}

/// **Whether the open run's line at `offset` ends it**, `line` its bytes
/// before the LF stripped of a CR and `unstripped` not, `advance` bytes with
/// its LF: `None` where it is a blank line between its statements, which the
/// run holds ([`Run::blank_line`]).
fn ends_run(
    run: &mut Run,
    (line, unstripped): (&[u8], &[u8]),
    offset: u64,
    advance: usize,
) -> Option<bool> {
    if run.in_statement() {
        // The map's fallbacks for a statement its producer left without a
        // `;` (D172).
        return Some(
            run.between_tokens()
                && (opens_with_line_comment(line)
                    || line == b"BEGIN;"
                    || parse_copy_header(line).is_some()),
        );
    }
    if Run::blank(unstripped) {
        run.blank_line(ScannedLine { offset, len: advance as u64 });
        return None;
    }
    Some(!run.continues(line))
}

/// How a `COPY` row's line ends, as `CopyReadLineText` reads it (I91): by the
/// first raw CR no backslash escapes, or by its LF where it holds none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowEnding {
    /// No unescaped CR: the row ends at its LF.
    Lf,
    /// The one unescaped CR is the byte before the LF.
    CrLf,
    /// An unescaped CR before the line's last byte, which ends the row where
    /// `COPY` reads it: in a block's first row, rows ending in a bare CR,
    /// which this scanner does not split (`KD101`).
    Cr,
}

impl RowEnding {
    /// How `line`, a row's bytes before its LF, ends.
    fn of(line: &[u8]) -> Self {
        match memchr::memchr_iter(b'\r', line).find(|&at| !escaped(line, at)) {
            None => Self::Lf,
            Some(at) if at + 1 == line.len() => Self::CrLf,
            Some(_) => Self::Cr,
        }
    }

    /// What a restore says of a row ending as `self` in a block whose first row
    /// ended as `block` — `CopyReadLineText`'s refusal, or `None` where it reads
    /// the row. A block of bare-CR rows is checked for nothing (`KD101`).
    pub fn refused_in(self, block: Self) -> Option<RowEndingRefusal> {
        match (block, self) {
            // deficiency: KD101 — `CopyReadLineText` splits such a block's
            // rows at each unescaped CR and ends it at `\.` CR, discarding
            // what psql sends after that up to the next line it reads as `\.`
            // (I91); here its rows are the LF-split lines, each read whole,
            // and nothing holds them to an ending. The lines a restore
            // discards are read as rows, and both resume past psql's `\.`
            // line, so only this block is misread, though a field in it may
            // be refused where PostgreSQL reads it. Not refused as a
            // shortfall: that would fail the whole parse, and this match is
            // PostgreSQL's refusals alone. Reading one needs rows framed by
            // CR in the leader's resync (`scan_piece`), a query
            // segment's (`pgdt_query`'s `first_row_start`) and a streamed row's
            // (`ChunkCarry`) too, each of which searches for an LF such a
            // block's interior does not hold.
            (Self::Cr, _) => None,
            (block, row) if block == row => None,
            (Self::CrLf, Self::Lf) => Some(RowEndingRefusal::LiteralNewline),
            _ => Some(RowEndingRefusal::LiteralCarriageReturn),
        }
    }
}

/// Whether the byte at `at` is escaped: `COPY` takes the byte after a
/// backslash as data, so a CR behind an odd run of backslashes is no line
/// ending (I91).
fn escaped(line: &[u8], at: usize) -> bool {
    line[..at].iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 1
}

/// [`RowEnding::of`] found a read at a time, over a row no buffer holds
/// whole: fed each run of the row's bytes before its LF in order, it answers
/// what `of` answers of their concatenation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EndingScan {
    /// Whether the bytes fed so far end in an odd run of backslashes, which
    /// escapes a CR the next run opens with.
    odd: bool,
    /// The first unescaped CR fed, and whether it is the last byte fed.
    cr: Option<bool>,
}

impl EndingScan {
    /// Fold the row's next `bytes` in.
    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.cr = match self.cr {
            Some(_) => Some(false),
            None => memchr::memchr_iter(b'\r', bytes)
                .find(|&at| {
                    let run = bytes[..at].iter().rev().take_while(|&&b| b == b'\\').count();
                    (run + usize::from(run == at && self.odd)) % 2 == 0
                })
                .map(|at| at + 1 == bytes.len()),
        };
        let run = bytes.iter().rev().take_while(|&&b| b == b'\\').count();
        self.odd = if run == bytes.len() { self.odd ^ (run % 2 == 1) } else { run % 2 == 1 };
    }

    /// Whether a backslash escapes the byte after `head`, the row's next
    /// bytes not yet fed.
    pub(crate) fn escapes(&self, head: &[u8]) -> bool {
        let run = head.iter().rev().take_while(|&&b| b == b'\\').count();
        (run + usize::from(run == head.len() && self.odd)) % 2 == 1
    }

    /// How the row fed so far ends.
    pub(crate) fn ending(&self) -> RowEnding {
        match self.cr {
            None => RowEnding::Lf,
            Some(true) => RowEnding::CrLf,
            Some(false) => RowEnding::Cr,
        }
    }
}

/// The rows of one piece of a block's interior, as their endings stand
/// against each other: what the leader holds against the block's first row
/// ([`BlockEndings`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PieceEndings {
    /// The ending of the piece's first row, and that row's offset.
    pub first: Option<(RowEnding, u64)>,
    /// The first row ending otherwise than `first`: its index among the
    /// piece's rows, its offset and its ending.
    pub mismatch: Option<(u64, u64, RowEnding)>,
}

impl Scanner {
    /// The same scanner, resumed at the first row of a block of `table`,
    /// holding each row to that row's ending and refusing one, as one entering
    /// the block at its header does (I91): what a reader of the whole block
    /// that no scanner entered so asks, an archive stating its header.
    pub fn holding_endings(mut self, table: String) -> Self {
        debug_assert!(
            matches!(self.state, State::InCopy { rows: 0, .. }),
            "at a block's first row"
        );
        self.endings = Endings::Refused { table, first: None };
        self
    }

    /// The same scanner, recording how the rows of the block it was resumed
    /// in end rather than checking nothing, for
    /// [`piece_endings`](Self::piece_endings): a piece of a block's interior
    /// (`scan_piece`), unable to tell its first row from the block's.
    fn recording_endings(mut self) -> Self {
        self.endings = Endings::Recorded(PieceEndings::default());
        self
    }

    /// What a scanner [`recording_endings`](Self::recording_endings) found.
    fn piece_endings(&self) -> PieceEndings {
        match &self.endings {
            Endings::Recorded(piece) => piece.clone(),
            Endings::Unchecked | Endings::Refused { .. } => PieceEndings::default(),
        }
    }
}

/// [`Scanner::longest`] before a block's first row.
const NO_ROW: ScannedLine = ScannedLine { offset: 0, len: 0 };

/// How a scanner holds a block's rows to the ending its first row fixed.
#[derive(Debug)]
enum Endings {
    /// Entered inside the block: the pass that entered it at its header
    /// checked its rows, and every replay reads a block that pass mapped.
    Unchecked,
    /// Entered at the header, or at the first row for a reader of the whole block
    /// ([`Scanner::holding_endings`]): a row ending otherwise than the first is
    /// refused, naming `table`, as a restore refuses it.
    Refused { table: String, first: Option<RowEnding> },
    /// One piece of the interior, which cannot tell its first row from the
    /// block's: recorded for the leader, which can.
    Recorded(PieceEndings),
}

impl Endings {
    /// Hold row `rows` of the open block, at `line_offset`, ending as
    /// `ending`, to its block's first row's ending; a refusal names the row's
    /// place in what `start` is in.
    // An inline hint no count pair has priced, which D108 refuses: priced by
    // `--count-pair` or removed (`docs/design/decisions.md`, "D108").
    #[inline(always)]
    fn hold(
        &mut self,
        ending: RowEnding,
        rows: u64,
        (start, line_offset): (&Position, u64),
    ) -> Result<()> {
        match self {
            Endings::Unchecked => {}
            Endings::Refused { table, first } => match *first {
                None => *first = Some(ending),
                Some(block) => {
                    if let Some(refusal) = ending.refused_in(block) {
                        return Err(Error::RowEndingRefused {
                            table: std::mem::take(table),
                            line: rows + 1,
                            line_offset: start.at(line_offset),
                            refusal,
                        });
                    }
                }
            },
            Endings::Recorded(piece) => match piece.first {
                None => piece.first = Some((ending, line_offset)),
                Some((first, _)) => {
                    if piece.mismatch.is_none() && ending != first {
                        piece.mismatch = Some((rows, line_offset, ending));
                    }
                }
            },
        }
        Ok(())
    }

    /// Whether a restore refuses `marker`, a `\.` line the file's end closes
    /// with no LF after it (I91): `\.` alone in any block, and `\.` CR where
    /// the block's first row fixed LF or CR LF — the server reads it in a
    /// block of no rows, and in one of bare-CR rows, which this scanner does
    /// not split (`KD101`). A scanner resumed inside a block reads one its
    /// mapping pass entered at the header and so held already.
    fn refuses_unended(&self, marker: &[u8]) -> bool {
        let first = match self {
            Endings::Refused { first, .. } => *first,
            Endings::Unchecked | Endings::Recorded(_) => None,
        };
        unended_refused(marker.ends_with(b"\r"), first)
    }
}

/// Whether a restore refuses a `\.` line the file's end closes, a CR after it
/// where `cr`, in a block whose first row ends as `first`
/// ([`Endings::refuses_unended`]).
fn unended_refused(cr: bool, first: Option<RowEnding>) -> bool {
    !cr || matches!(first, Some(RowEnding::Lf | RowEnding::CrLf))
}

#[derive(Debug)]
enum State {
    Outside,
    InCopy {
        rows: u64,
        header_offset: u64,
    },
    /// Between a `BEGIN;` and its `COMMIT;` — the large-object data region
    /// (`docs/design/decisions.md`, "D33").
    /// Every line in between is skipped unread, nothing surfaced where
    /// [`State::InCopy`] surfaces each row: I12 guarantees a bytea hex literal can never contain a
    /// line break, so nothing in here can be mistaken for structure.
    InLargeObjectRegion {
        start_offset: u64,
    },
    /// Inside an `INSERT` run ([`run`]): every line is its reader's, none
    /// surfaced as a [`Line`].
    InRun(Box<Run>),
}

/// Incremental, zero-copy scanner over a `pg_dump` plain-format file.
///
/// Usage: repeatedly fill a buffer, drain [`next_event`](Self::next_event)
/// until it yields `None`, then call [`take_consumed`](Self::take_consumed)
/// and drop that many bytes from the front of the buffer before refilling.
/// [`ChunkedScanner`] is that protocol done without copying the buffer, and
/// is what the serial read loops drive the scanner through; a leader piece
/// scans each of its reads as a slice of its own.
///
/// **What it has scanned and what it has consumed are two positions**: a
/// unit a line ended inside, which its reader reads whole once a later line
/// ends it, is held (`hold`), so a refilled buffer begins with
/// it, and the scanner reads on past the bytes of it already scanned
/// ([`ahead`](Self::ahead)) rather than scanning them again
/// (`docs/design/decisions.md`, "D173").
#[derive(Debug)]
pub struct Scanner {
    /// Where it was resumed, in the file or in an archive's entry: every
    /// offset it counts is in the same, and a position it names is made from
    /// this one ([`at`](Self::at)).
    start: Position,
    /// Absolute file offset that `buf[0]` corresponds to.
    base: u64,
    /// Bytes of the current buffer already scanned: turned into events, or
    /// lines of a unit it holds.
    pos: usize,
    /// The first byte of the unit it holds ([`hold`](Self::hold)), at or
    /// after `base` and at or before the scan's position: what it has not
    /// consumed, though it scanned past it — an `INSERT` run's statement or
    /// tuple its reader still reads. Never inside a block.
    held: Option<u64>,
    /// The longest unit it holds, its line ending included: I71's bound, or
    /// its read loop's ([`ReadOptions::line_bound`]).
    bound: usize,
    state: State,
    /// Where the SQL outside a `COPY` block stands — between tokens, or
    /// inside a string, identifier, comment or dollar-quoted body — the
    /// `standard_conforming_strings` the file last stated, and how deep the
    /// statement in flight's parentheses are. Always between tokens while
    /// `state` is `InCopy`: a header line begins and ends there.
    statement: StatementScan,
    /// The line it started on, and the LFs it has scanned since: what
    /// [`line`](Self::line) numbers its position from
    /// (`docs/design/decisions.md`, "D180").
    origin: FileLine,
    newlines: u64,
    /// How the open block's rows are held to its first row's ending; read
    /// only while `state` is `InCopy`.
    endings: Endings,
    /// Whether the open block's rows are streamed
    /// ([`ChunkEvents::stream_rows`]): `false` outside a block, and at every
    /// header until its reader says otherwise.
    streams_rows: bool,
    /// The open block's longest row so far, held or streamed, which its
    /// [`CopyEnd`] states, or the open run's longest hold, which its
    /// [`RunEnd`] does; reset at each header, at each run's start and by a
    /// resume. A row is never empty, its line ending or the file's end
    /// closing it, so a `len` of zero is no row yet, and each row is measured
    /// against the longest by its length alone ([`measure`](Self::measure)).
    longest: ScannedLine,
    /// The `TABLE DATA` entry whose comment no statement has followed yet,
    /// outside a block and a run.
    entry: Option<Entry>,
    /// The widest window a run's checkpoints are placed in:
    /// [`RUN_CHECKPOINT_SPACING`], or its read loop's
    /// ([`ReadOptions::checkpoint_spacing`]).
    spacing: u64,
    /// The chunk past which a run's rows leave their buffer for a mapping:
    /// [`SCAN_CHUNK_DEFAULT_SIZE_BYTES`], or its read loop's
    /// ([`ReadOptions::chunk`]).
    chunk: usize,
    /// Whether its read loop draws on a ledger, so an open run stops at a
    /// tuple whose row's excess is drawn before it is written
    /// ([`draws`](Self::draws)).
    draws: bool,
    /// Whether its read loop drew a run's line rows for the buffer it reads
    /// ([`rows_drawn`](Self::rows_drawn)), so a run opening in it need not
    /// stop.
    rows_drawn: bool,
    /// Whether the open run stopped at a tuple on the line last read, or at
    /// its opening line, so it scans nothing more of this buffer: the next
    /// begins at that tuple's `(`, which it holds, or at that line — or,
    /// reading a piece of it, at its exit.
    stopped: bool,
    /// What the piece of a run it read answers, once the run ended in it
    /// ([`RunPiece`]).
    piece_end: Option<Box<PieceEnd>>,
}

impl Default for Scanner {
    fn default() -> Self {
        Self::new()
    }
}

impl Scanner {
    /// A scanner at the file's first byte.
    pub fn new() -> Self {
        Self {
            start: Position::in_file(0),
            base: 0,
            pos: 0,
            held: None,
            bound: LINE_BOUND,
            state: State::Outside,
            statement: StatementScan::new(true),
            origin: FileLine::FIRST,
            newlines: 0,
            endings: Endings::Unchecked,
            streams_rows: false,
            longest: NO_ROW,
            entry: None,
            spacing: RUN_CHECKPOINT_SPACING,
            chunk: SCAN_CHUNK_DEFAULT_SIZE_BYTES,
            draws: false,
            rows_drawn: false,
            stopped: false,
            piece_end: None,
        }
    }

    /// Resume scanning at `at`, as if `take_consumed` had just been
    /// called there. `in_copy` carries `(header_offset, rows)` when `at`
    /// falls inside an already-open COPY block — `rows` is how many data
    /// rows of that block have already been consumed, matching what
    /// [`in_copy_rows`](Self::in_copy_rows) reported at the point the caller
    /// captured this position.
    ///
    /// A resume point is a COPY block boundary (a cached block's
    /// `data_offset` or `end_offset`), a row start inside a block's data
    /// (a leader piece after its resync), a run's checkpoint
    /// ([`Self::resume_in_run`]), where an archive's entry's definition
    /// starts, or where a prepass stopped (`Preamble::end`), at a block, a run or
    /// the comment ahead of one, none of them inside a quoted region, so the
    /// lexer restarts between tokens — or a run piece's entry
    /// (`Self::enter_run`), whose run reader takes the lexer state the
    /// entry carries. It restarts under `strings`, which
    /// every caller states: the map's frontier for the mapping pass's resume
    /// (`docs/design/decisions.md`, "D176"), a run's tag for a reader resuming
    /// in it ("D179"), a run piece's entry for a piece, the entries before for an archive's
    /// definition, the scanner's own where a chunked scanner skips bytes
    /// read elsewhere (`ChunkedScanner::skip_to`), and `On` for one reading
    /// only `COPY` rows, which no setting changes. A literal `pg_dump` writes
    /// under `off` lexes alike under either (I50), and a value it holds does
    /// not.
    ///
    /// It numbers the lines past `at` from `line`, the one `at`
    /// stands on, which every caller states too: the map's frontier for the
    /// mapping pass's resume, and a block's for a reader resuming at its
    /// address (`docs/design/decisions.md`, "D180"). One resumed inside a
    /// block's rows that knows no line states [`FileLine::FIRST`], numbering
    /// from its own start, as an archive's definition does, and reads no
    /// number: a `COPY` row is one line, and
    /// a block's rows are counted by their reader.
    ///
    /// **A scanner resumed inside a block checks none of its row endings**:
    /// the pass that entered the block at its header did, and what is resumed
    /// is a block that pass mapped. One entered at a later header checks that
    /// block's, and one resumed at a block's first row can be told to
    /// ([`holding_endings`](Self::holding_endings)).
    ///
    /// **Every position it names is in what `at` is in** — the file, or an
    /// archive's entry, its offsets then that entry's
    /// (`docs/design/decisions.md`, "D298").
    pub fn resume(
        at: Position,
        in_copy: Option<(u64, u64)>,
        strings: StandardStrings,
        line: FileLine,
    ) -> Self {
        let state = match in_copy {
            Some((header_offset, rows)) => State::InCopy { rows, header_offset },
            None => State::Outside,
        };
        Self {
            base: at.offset(),
            start: at,
            pos: 0,
            held: None,
            bound: LINE_BOUND,
            state,
            statement: StatementScan::new(strings.is_on()),
            origin: line,
            newlines: 0,
            endings: Endings::Unchecked,
            streams_rows: false,
            longest: NO_ROW,
            entry: None,
            spacing: RUN_CHECKPOINT_SPACING,
            chunk: SCAN_CHUNK_DEFAULT_SIZE_BYTES,
            draws: false,
            rows_drawn: false,
            stopped: false,
            piece_end: None,
        }
    }

    /// **Resume scanning inside the `INSERT` run holding rows of `header` at
    /// `address`, written as `syntax` says, at `checkpoint`**, its table
    /// declaring `declared` and `head` the bytes
    /// its checkpoint's statement's head spans ([`RunCheckpoint::head`]),
    /// none at a `DEFAULT VALUES` one: the tuple there is the next it hands out,
    /// read as the pass that placed it read it, and the run's lines are
    /// numbered from the checkpoint's (`docs/design/decisions.md`, "D181").
    /// `None` where `syntax` is no run's or `head` reads as no statement's
    /// head. Like a scanner resumed inside a `COPY` block, it reads to the
    /// run's end, which its read loop bounds.
    pub fn resume_in_run(
        (header, address, syntax): (&BlockHeader, &BlockAddress, RowSyntax),
        checkpoint: &RunCheckpoint,
        declared: Option<Vec<DeclaredColumn>>,
        head: &[u8],
    ) -> Option<Self> {
        let run = Run::resumed((header, address, syntax), checkpoint, declared, head)?;
        let at = address.header().at(address.data_offset + checkpoint.offset);
        let line = address.line.after(checkpoint.lines);
        // The setting the run opened under, as its tag records (D179).
        let mut scanner = Self::resume(at, None, run.strings(), line);
        scanner.state = State::InRun(Box::new(run));
        Some(scanner)
    }

    /// **A scanner reading a piece of an `INSERT` run**, entered at `entry`,
    /// at `at`, the start of a line on `line`, to `limit`, there at a cut
    /// line alone where it `cuts` ([`RunPiece`]): its buffer begins at the
    /// first byte the entry holds, or else at `at`.
    pub(crate) fn enter_run(
        entry: &RunEntry,
        at: Position,
        line: FileLine,
        (limit, cuts): (u64, bool),
    ) -> Self {
        let held = entry.held_from();
        let base = held.unwrap_or(at.offset());
        let run = Run::entered(entry, at.offset(), line, (limit, cuts));
        let mut scanner = Self::resume(at.at(base), None, run.strings(), line);
        scanner.pos = (at.offset() - base) as usize;
        scanner.held = held;
        scanner.state = State::InRun(Box::new(run));
        scanner
    }

    /// **The open run's read exactly at the line's start it stands at**,
    /// which a piece of it entered there reads on from ([`RunEntry`]):
    /// `None` outside a run.
    pub fn run_entry(&self) -> Option<RunEntry> {
        match &self.state {
            State::InRun(run) => Some(run.entry()),
            _ => None,
        }
    }

    /// Whether the piece of a run it reads has reached its exit or its run's
    /// end.
    pub(crate) fn piece_ended(&self) -> bool {
        match &self.state {
            State::InRun(run) => run.piece_done(),
            _ => self.piece_end.is_some(),
        }
    }

    /// What the piece of a run it reads answers, once it has ended.
    pub(crate) fn take_piece_end(&mut self) -> Option<PieceEnd> {
        if let Some(end) = self.piece_end.take() {
            return Some(*end);
        }
        let longest = self.longest();
        match &mut self.state {
            State::InRun(run) if run.piece_done() => Some(run.piece_end(longest, None)),
            _ => None,
        }
    }

    /// The same scanner, placing a run's checkpoints in windows no wider
    /// than `spacing` in place of [`RUN_CHECKPOINT_SPACING`] — the run it is
    /// resumed in included: its read loop's
    /// ([`ReadOptions::checkpoint_spacing`]).
    pub(crate) fn spaced(mut self, spacing: u64) -> Self {
        self.spacing = spacing;
        if let State::InRun(run) = self.state {
            self.state = State::InRun(Box::new(run.spaced(spacing)));
        }
        self
    }

    /// The same scanner, a run's rows leaving their buffer for a mapping
    /// where they could pass `chunk` bytes — the run it is resumed in
    /// included: its read loop's chunk ([`ReadOptions::chunk`];
    /// `docs/design/decisions.md`, "D187").
    pub(crate) fn chunked(mut self, chunk: usize) -> Self {
        self.chunk = chunk;
        if let State::InRun(run) = self.state {
            self.state = State::InRun(Box::new(run.chunked(chunk)));
        }
        self
    }

    /// **Say whether its read loop draws on a ledger**: where it does, an
    /// open run's reader stops at a tuple whose row passes
    /// [`RUN_ROW_FACTOR`] times it by an excess not yet drawn, at the tuple's
    /// `(`, and this scans nothing more of its buffer
    /// ([`stopped`](Self::stopped)), so the loop draws the excess
    /// ([`run_drawn`](Self::run_drawn)) before the next buffer, beginning
    /// there, reads the tuple again and writes it
    /// (`docs/design/decisions.md`, "D189").
    pub(crate) fn draws(&mut self, draws: bool) {
        self.draws = draws;
    }

    /// **Say whether its read loop drew a run's line rows** for the buffer
    /// it reads next — the term a line within its chunk writes, drawn where
    /// the line it carries in writes a run's rows (`ChunkCarry::writes_rows`).
    /// Where its loop draws and drew none, a run opening in the buffer stops
    /// it at the run's opening line, as at a sized tuple, so its loop draws
    /// the term before the run writes a row; once drawn, the term covers
    /// every run the buffer opens (`docs/design/decisions.md`, "D191").
    pub(crate) fn rows_drawn(&mut self, drawn: bool) {
        self.rows_drawn = drawn;
    }

    /// Whether the open run stopped at a tuple on the line last read, or at
    /// its opening line: it holds that tuple's `(`, or stands at that line,
    /// has scanned nothing past it, and hands out nothing more of this
    /// buffer but what the line closed before it ([`draws`](Self::draws), [`rows_drawn`](Self::rows_drawn)).
    pub(crate) fn stopped(&self) -> bool {
        self.stopped
    }

    /// **The tuple of the open run whose row's excess its read loop draws**
    /// before the tuple is written, and that excess: set from where the run
    /// stopped at it until its row is written (`docs/design/decisions.md`,
    /// "D189"). `None` outside a run.
    pub fn run_drawn(&self) -> Option<Excess> {
        match &self.state {
            State::InRun(run) => run.drawn(),
            _ => None,
        }
    }

    /// Drop the rows the open run wrote, its read loop's chunk having run
    /// out of events ([`Run::drop_rows`]).
    pub(crate) fn drop_run_rows(&mut self) {
        if let State::InRun(run) = &mut self.state {
            run.drop_rows();
        }
    }

    /// **Whether the line it stands at may write an `INSERT` run's rows**
    /// beside it, which a read loop holding that line past its chunk charges
    /// it with ([`held_charge`]): a run's, or any outside a block and a run,
    /// which the read loop narrows to one opening `INSERT INTO` ([`RunLine`]).
    pub(crate) fn line_kind(&self) -> RunLine {
        match self.state {
            State::InRun(_) => RunLine::Run,
            State::Outside => RunLine::Opens,
            State::InCopy { .. } | State::InLargeObjectRegion { .. } => RunLine::No,
        }
    }

    /// The `standard_conforming_strings` the file last stated, `On` before
    /// it states one, or what it was resumed under.
    pub fn standard_strings(&self) -> StandardStrings {
        self.statement.standard_strings().into()
    }

    /// **The line its [`position`](Self::position) stands on**, as psql
    /// numbers a file's lines (I102): the one it started on, past each LF it
    /// has scanned.
    pub fn line(&self) -> FileLine {
        self.origin.after(self.newlines)
    }

    /// The same scanner, holding a unit to `bound` in place of I71's: its
    /// read loop's ([`ReadOptions::line_bound`]).
    pub(crate) fn held_to(mut self, bound: usize) -> Self {
        self.bound = bound;
        self
    }

    /// A position in what it reads, the file or an entry, which each one a
    /// read loop driving it names is made from.
    pub(crate) fn within(&self) -> &Position {
        &self.start
    }

    /// The position `offset` bytes into what it reads.
    pub(crate) fn at(&self, offset: u64) -> Position {
        self.start.at(offset)
    }

    /// Absolute file offset of the next byte it scans: past the last event
    /// it handed out, and the next it has not consumed but where it holds a
    /// unit, which [`held_from`](Self::held_from) says.
    pub fn position(&self) -> u64 {
        self.base + self.pos as u64
    }

    /// Absolute file offset of the first byte it has not consumed: the first
    /// of the unit it holds, or else [`position`](Self::position).
    pub fn held_from(&self) -> u64 {
        self.held.unwrap_or_else(|| self.position())
    }

    /// Bytes it has scanned past the first it has not consumed: none but
    /// where it holds a unit. Once [`take_consumed`](Self::take_consumed)
    /// has dropped the bytes before them, the next buffer begins with these,
    /// which it reads on past.
    pub fn ahead(&self) -> usize {
        (self.position() - self.held_from()) as usize
    }

    /// **Hold the bytes from `from` on** — a unit a line it scanned ended
    /// inside, which its reader reads whole once a later line ends it — or
    /// none, so a read loop keeps them: what
    /// [`take_consumed`](Self::take_consumed) leaves, and what the next
    /// buffer begins with. `from` lies in the buffer, at or before
    /// [`position`](Self::position). **A unit is held to the bound as a line
    /// is**: one it stops holding, measured to the end of the line that
    /// ended it, is refused at its start past the bound
    /// ([`Error::LineTooLong`]), as one a read loop carries past it is
    /// before the read is absorbed (`docs/design/decisions.md`, "D164").
    pub(crate) fn hold(&mut self, from: Option<u64>) -> Result<()> {
        debug_assert!(!self.in_copy_block(), "a unit held inside a block");
        debug_assert!(
            from.is_none_or(|from| (self.base..=self.position()).contains(&from)),
            "a unit is held from a byte of the buffer it has scanned"
        );
        if let Some(held) = self.held
            && from != Some(held)
            && self.position() - held > self.bound as u64
        {
            let table = self.line_of();
            let offset = self.at(held);
            return Err(Error::LineTooLong { offset, table, bound: self.bound });
        }
        self.held = from;
        Ok(())
    }

    /// Whether the scanner is currently inside a COPY data block.
    pub fn in_copy_block(&self) -> bool {
        matches!(self.state, State::InCopy { .. })
    }

    /// The qualified name of the table whose block the scanner is inside,
    /// where it entered the block at its header or was told the table
    /// ([`Self::holding_endings`]) — `None` outside a block, and inside any
    /// other it was resumed in, whose reader knows the table.
    pub fn copy_table(&self) -> Option<&str> {
        match (&self.state, &self.endings) {
            (State::InCopy { .. }, Endings::Refused { table, .. }) => Some(table),
            _ => None,
        }
    }

    /// The qualified name of the table whose `INSERT` run the scanner
    /// reads, `None` outside one.
    pub(crate) fn run_table(&self) -> Option<String> {
        match &self.state {
            State::InRun(run) => Some(run.table.clone()),
            _ => None,
        }
    }

    /// What the line or unit the scanner stands in is part of, where it
    /// knows: a block whose table it knows ([`Self::copy_table`]), or the
    /// `INSERT` run it is reading ([`Error::LineTooLong`]).
    pub(crate) fn line_of(&self) -> Option<LineOf> {
        match &self.state {
            State::InRun(run) => Some(LineOf::Insert(run.table.clone())),
            _ => self.copy_table().map(|table| LineOf::Copy(table.to_owned())),
        }
    }

    /// Data rows consumed so far in the current COPY block, or `None` when
    /// not inside one.
    pub fn in_copy_rows(&self) -> Option<u64> {
        match self.state {
            State::InCopy { rows, .. } => Some(rows),
            State::Outside | State::InLargeObjectRegion { .. } | State::InRun(_) => None,
        }
    }

    /// Whether the open block's rows are streamed: set by
    /// [`stream_rows`](Self::stream_rows), cleared as the block ends.
    pub(crate) fn streams_rows(&self) -> bool {
        self.streams_rows
    }

    /// Say whether the open block's rows are streamed: where `streams`, its
    /// reader holds none of a row's bytes — it counts it and its fields, or
    /// folds them as they go by — so a read loop may count a row without
    /// holding its bytes
    /// ([`ChunkEvents::stream_rows`]). Undone by the block's end.
    pub(crate) fn stream_rows(&mut self, streams: bool) {
        debug_assert!(!streams || self.in_copy_block(), "rows streamed outside a block");
        self.streams_rows = streams && self.in_copy_block();
    }

    /// **Say what the open run's table declares**, `None` where the DDL
    /// declares no such table — what its columns are founded over at its
    /// first tuple ([`RunEnd::columns`]). Said between its [`RunStart`] and
    /// the next event, before its first line is read; a run nothing is said
    /// of is founded as one whose table is declared nowhere.
    pub(crate) fn declare_run(&mut self, declared: Option<Vec<DeclaredColumn>>) {
        match &mut self.state {
            State::InRun(run) => run.declare(declared),
            _ => debug_assert!(false, "a run declared outside one"),
        }
    }

    /// **Say the size the open run's rows are gathered at**, each row group
    /// starting at the first row in its window of the block's data: its
    /// checkpoints are then placed in windows of that size where it is finer
    /// than the spacing, so every group starts at one
    /// (`docs/design/decisions.md`, "D181"). Said as
    /// [`declare_run`](Self::declare_run) is; a run nothing is said of is
    /// one no pass gathers, placed at the spacing.
    pub(crate) fn gather_run(&mut self, group_size: u64) {
        match &mut self.state {
            State::InRun(run) => run.gathered_at(group_size),
            _ => debug_assert!(false, "a run gathered outside one"),
        }
    }

    /// **Say whether the open run's rows are written**: where `writes` is
    /// false, its reader reads none — nothing it records folds a row or
    /// holds one — so each tuple of a line read from here on is checked, as
    /// writing its row would refuse it, its excess sized as before, and none
    /// written, a tuple not refused having no [`run_row`](Self::run_row)
    /// (`docs/design/decisions.md`, "D193"). A run nothing is said of writes
    /// every row.
    pub(crate) fn write_run_rows(&mut self, writes: bool) {
        match &mut self.state {
            State::InRun(run) => run.write_rows(writes),
            _ => debug_assert!(false, "a run's rows said outside one"),
        }
    }

    /// **The row the scanner wrote for the [`RunTuple`] it last handed out**,
    /// in its run's columns, where a `COPY` row's [`Row::raw`] is its line
    /// in the buffer (`docs/design/decisions.md`, "D175"), or, where that
    /// tuple's row is our shortfall, why ([`Unwritten`]): a constant only
    /// writing it finds this build does not read, a value whose meaning is
    /// the restoring server's, or a statement's columns its run refuses.
    /// `None` outside a run's tuple, and for one checked and not refused
    /// where its run's rows are not written
    /// (`write_run_rows`). Held until the next event.
    pub fn run_row(&self) -> Option<std::result::Result<RunRow<'_>, Unwritten>> {
        match &self.state {
            State::InRun(run) => run.row(),
            _ => None,
        }
    }

    /// **Where the open run's next tuple starts**, where the lines it has
    /// read show it: one a line closed and not yet handed out, or one a line
    /// ended inside — at or before [`position`](Self::position), which a line
    /// may hold several tuples past. `None` outside a run, or where the next
    /// starts on a line not yet read, so at or past `position`.
    pub fn run_next_tuple(&self) -> Option<u64> {
        match &self.state {
            State::InRun(run) => run.next_start(),
            _ => None,
        }
    }

    /// **The columns the open run lists**, in its order: those founded at the
    /// first tuple whose statement's columns can be read ([`RunEnd::columns`]),
    /// whether or not its row was written, its table's declared ones
    /// before it. `None` outside a run, and in a run of no statement whose
    /// table nothing declares.
    pub fn run_columns(&self) -> Option<Vec<String>> {
        match &self.state {
            State::InRun(run) => run.columns(),
            _ => None,
        }
    }

    /// Consume a row of the open block its read loop counted without holding
    /// it ([`StreamedLine`]): `len` bytes from [`position`](Self::position),
    /// which stands at a buffer's start, of `fields` fields, ending as
    /// `ending`, which is held to the block's first row's ending as a row's
    /// is, an LF ending it where `terminated`. Never the terminator: a loop
    /// streams only a line longer than `\.` with a CR.
    pub(crate) fn streamed_row(
        &mut self,
        len: u64,
        ending: RowEnding,
        fields: usize,
        terminated: bool,
    ) -> Result<Event<'static>> {
        debug_assert_eq!(self.pos, 0, "a streamed row is consumed between two buffers");
        let State::InCopy { rows, header_offset } = self.state else {
            unreachable!("a row streamed outside a block");
        };
        let line_offset = self.position();
        self.endings.hold(ending, rows, (&self.start, line_offset))?;
        self.measure(line_offset, len);
        self.base += len;
        self.newlines += u64::from(terminated);
        self.state = State::InCopy { rows: rows + 1, header_offset };
        Ok(Event::StreamedRow(StreamedRow { offset: line_offset, index: rows, len, fields }))
    }

    /// Measure a row of the open block, or what the open run holds at a
    /// line's end ([`measure_hold`](Self::measure_hold)), `len` bytes at
    /// `offset`, against its longest so far: kept only where strictly longer,
    /// so the earliest of the longest stands, as [`ScannedLine::fold`]
    /// answers (`docs/design/decisions.md`, "D140").
    fn measure(&mut self, offset: u64, len: u64) {
        debug_assert!(len > 0, "a row is never empty");
        if len > self.longest.len {
            self.longest = ScannedLine { offset, len };
        }
    }

    /// The open block's longest row so far, `None` before its first.
    fn longest(&self) -> Option<ScannedLine> {
        (self.longest.len > 0).then_some(self.longest)
    }

    /// **Measure what the open run holds once the line at `offset` is
    /// scanned**: from the first byte of the unit it held before the line, or
    /// else the line's start, to the line's end — the carry's measure, which
    /// the bound and the draw take too (`docs/design/decisions.md`, "D173"),
    /// so a run's longest is a tuple's `(` to the LF of the line ending it,
    /// and a line longer than any hold where one is ("D140"). Not a tuple's
    /// `(` to its LF alone: the line opening it begins earlier — the header
    /// under `--inserts`, the `\t` under `--rows-per-insert` — and is read whole.
    fn measure_hold(&mut self, offset: u64) {
        let from = self.held.unwrap_or(offset);
        self.measure(from, self.position() - from);
    }

    /// Hand the open run its line at `offset`, `line` its bytes before the
    /// LF, which `buf` holds, and hold what its reader still reads, which
    /// the next buffer then begins with — measured first, blank lines
    /// between its statements before it, which are the run's only once a
    /// statement follows them ([`Run::blank_line`]).
    fn run_line(
        &mut self,
        buf: &[u8],
        (offset, number): (u64, FileLine),
        line: &[u8],
    ) -> Result<()> {
        let blank = match &mut self.state {
            State::InRun(run) => run.take_blank(),
            _ => unreachable!("a line read outside a run"),
        };
        if let Some(blank) = blank {
            self.measure(blank.offset, blank.len);
        }
        self.measure_hold(offset);
        let end_line = self.line();
        let State::InRun(run) = &mut self.state else { unreachable!("a line read outside a run") };
        let begins = !run.in_statement();
        let line = offset..offset + line.len() as u64;
        let stopped = run.read(buf, self.base, line, (number, begins, self.draws));
        run.end = self.base + self.pos as u64;
        run.end_line = end_line;
        let held = run.held_from();
        self.hold(held)?;
        if let Some(at) = stopped {
            // Back to the tuple's `(`, the lines past it read again.
            let from = (at - self.base) as usize;
            self.newlines -= memchr::memchr_iter(b'\n', &buf[from..self.pos]).count() as u64;
            self.pos = from;
            self.stopped = true;
        }
        Ok(())
    }

    /// **Read the line at `offset` of the run's piece**, `line` its bytes
    /// before the LF stripped of a CR and `unstripped` not, which `buf`
    /// holds, `unread` what stepping back over it takes: on to the next line,
    /// or out of [`next_event`](Self::next_event) with what it returns —
    /// stopped at its exit or where a tuple it owns is cut short, or the
    /// run's end.
    fn piece_line(
        &mut self,
        buf: &[u8],
        (offset, number): (u64, FileLine),
        (line, unstripped): (&[u8], &[u8]),
        unread: (usize, u64),
    ) -> Result<ControlFlow<Option<Event<'static>>>> {
        let State::InRun(run) = &mut self.state else { unreachable!("a piece read outside a run") };
        if let Reach::Stop = run.reach(offset, number, line) {
            // The next piece's, read again there.
            self.step_back(unread);
            self.stopped = true;
            return Ok(ControlFlow::Break(None));
        }
        let Some(ends) = ends_run(run, (line, unstripped), offset, unread.0) else {
            return Ok(ControlFlow::Continue(()));
        };
        if ends && run.finishing() {
            // The piece after it reads the run's end.
            run.finish_short();
            self.step_back(unread);
            self.stopped = true;
            return Ok(ControlFlow::Break(None));
        }
        if ends {
            // The line is read again outside the run.
            self.step_back(unread);
            return self.end_run().map(|end| ControlFlow::Break(Some(end)));
        }
        self.run_line(buf, (offset, number), unstripped)?;
        if let State::InRun(run) = &mut self.state {
            run.after_line();
            self.stopped |= run.piece_done();
        }
        Ok(ControlFlow::Continue(()))
    }

    /// Step back over the line just scanned, `advance` bytes holding
    /// `newline` LFs, so it is read again.
    fn step_back(&mut self, (advance, newline): (usize, u64)) {
        self.pos -= advance;
        self.newlines -= newline;
    }

    /// Start the run of no statement an [`Entry`] ended with, at `start`.
    fn start_statementless(&mut self, start: RunStart) -> Event<'static> {
        self.longest = NO_ROW;
        self.state = State::InRun(Box::new(Run::without_statement(&start)));
        Event::RunStart(Box::new(start))
    }

    /// End the open run, releasing what it held: its end, the line it
    /// stands at being outside it.
    fn end_run(&mut self) -> Result<Event<'static>> {
        self.hold(None)?;
        let State::InRun(mut run) = std::mem::replace(&mut self.state, State::Outside) else {
            unreachable!("a run ended outside one")
        };
        // Where the map closes a statement no `;` ended, as the run does.
        self.statement.abandon();
        let unclosed = run.unclosed();
        let (unread, vertical_tab) = run.findings();
        let end = Box::new(RunEnd {
            end_offset: run.end,
            end_line: run.end_line,
            row_count: run.tuples,
            columns: run.columns(),
            unclosed,
            unread,
            vertical_tab,
            checkpoints: run.take_checkpoints(),
            longest_line: self.longest(),
            row_excess: run.excess(),
        });
        if run.is_piece() {
            self.piece_end = Some(Box::new(run.piece_end(self.longest(), Some(end.clone()))));
        }
        Ok(Event::RunEnd(end))
    }

    /// Bytes of the buffer consumed so far: those before the unit it holds,
    /// or else every byte it scanned. Moves the scanner's buffer cursor back
    /// by as many, so the caller must drop exactly this many bytes from the
    /// front of the buffer before calling [`next_event`](Self::next_event)
    /// again: the next buffer begins with the [`ahead`](Self::ahead) bytes it
    /// scanned past them, then the bytes it has not scanned.
    pub fn take_consumed(&mut self) -> usize {
        let used = (self.held_from() - self.base) as usize;
        self.base += used as u64;
        self.pos -= used;
        // The next buffer begins at the tuple the run stopped at.
        self.stopped = false;
        used
    }

    /// Produce the next event from `buf`, which holds the file bytes from the
    /// first the caller has not been told are consumed
    /// ([`take_consumed`](Self::take_consumed)).
    ///
    /// `eof` must be true only when `buf` runs to the true end of the file.
    /// Returns `None` when more data is needed (or, at EOF, when the file is
    /// exhausted), and of an `INSERT` run where it stopped at a tuple for its
    /// read loop to draw first, or its piece is read.
    ///
    /// **Its frame is every line's**: what a run's piece checks here take of it
    /// a `COPY` row's line pays too (`docs/design/decisions.md`, "D108").
    pub fn next_event<'b>(&mut self, buf: &'b [u8], eof: bool) -> Result<Option<Event<'b>>> {
        loop {
            if self.pos >= buf.len() {
                if eof && let State::InCopy { header_offset, .. } = self.state {
                    let header_offset = self.at(header_offset);
                    return Err(Error::UnterminatedCopyBlock { header_offset });
                }
                if eof && let State::InLargeObjectRegion { start_offset } = self.state {
                    let start_offset = self.at(start_offset);
                    return Err(Error::UnterminatedLargeObjectRegion { start_offset });
                }
                // An entry the file's end follows ends with no statement.
                if eof && let Some(entry) = self.entry.take() {
                    let start = entry.start(self.standard_strings());
                    return Ok(Some(self.start_statementless(start)));
                }
                if let State::InRun(run) = &mut self.state {
                    if let Some(event) = closed_by_line(run) {
                        return Ok(Some(event));
                    }
                    if run.is_piece() {
                        if run.piece_done() {
                            return Ok(None);
                        }
                        if eof && run.finishing() {
                            // The piece after it reads the run's end.
                            run.finish_short();
                            self.stopped = true;
                            return Ok(None);
                        }
                    }
                    if eof {
                        return self.end_run().map(Some);
                    }
                }
                return Ok(None);
            }

            let rest = &buf[self.pos..];
            // A row's line is found by whichever of CR and LF comes first, so
            // a row holding no CR is read in one pass and known to end in LF.
            // deficiency: KD104 — a backslash before a raw LF makes it data,
            // the row running on past it, as one before a raw tab makes that
            // data too (I91); here every LF ends a row, and `split_fields`
            // splits, and a streamed row's count counts (`delimiters`) and
            // its fold folds (`FieldFold`), at every tab. `pg_dump` escapes
            // both (I15).
            let (line, advance, holds_cr) = match self.state {
                State::InCopy { .. } => match memchr::memchr2(b'\n', b'\r', rest) {
                    Some(nl) if rest[nl] == b'\n' => (&rest[..nl], nl + 1, false),
                    Some(cr) => match memchr::memchr(b'\n', &rest[cr..]) {
                        Some(nl) => (&rest[..cr + nl], cr + nl + 1, true),
                        None if eof => (rest, rest.len(), true),
                        None => return Ok(None),
                    },
                    None if eof => (rest, rest.len(), false),
                    None => return Ok(None),
                },
                State::Outside | State::InLargeObjectRegion { .. } | State::InRun(_) => {
                    // A run's tuples a line closed come out before the next
                    // line is read, off the path a block's rows take.
                    if let State::InRun(run) = &mut self.state
                        && let Some(event) = closed_by_line(run)
                    {
                        return Ok(Some(event));
                    }
                    // Stopped at a tuple: its read loop draws before the
                    // next buffer, beginning there, reads it again.
                    if self.stopped {
                        return Ok(None);
                    }
                    match memchr::memchr(b'\n', rest) {
                        Some(nl) => (&rest[..nl], nl + 1, false),
                        None if eof => (rest, rest.len(), false),
                        None => return Ok(None),
                    }
                }
            };
            // A raw CR before the newline is stripped from a line that ends
            // outside a quoted region, psql reading one between tokens as
            // whitespace; inside a literal or a quoted identifier it is the
            // value's own byte, kept below (I90). A row strips its own (I91).
            let unstripped = line;
            let line = line.strip_suffix(b"\r").unwrap_or(line);

            let line_offset = self.position();
            let line_at = self.line();
            // Each LF scanned puts the position on the next line, and a line
            // stepped back over to be read again takes its LF back
            // (`step_back`).
            let newline = u64::from(advance > unstripped.len());
            self.pos += advance;
            self.newlines += newline;
            let unread = (advance, newline);

            match self.state {
                State::Outside => {
                    let between_tokens = *self.statement.region() == Region::Code;
                    let next_token = between_tokens && !self.statement.in_flight();
                    let end = (self.position(), self.line());
                    if let Some(entry) = &mut self.entry {
                        match next_token.then(|| entry.next(line, end)) {
                            Some(Entered::Within) => {}
                            Some(Entered::Ends) => {
                                let start = entry.start(self.statement.standard_strings().into());
                                self.entry = None;
                                // Read again, ending the run of no rows.
                                self.step_back(unread);
                                return Ok(Some(self.start_statementless(start)));
                            }
                            Some(Entered::Followed) | None => self.entry = None,
                        }
                    } else if next_token {
                        self.entry = Entry::opened(line, end);
                    }
                    // A run starts only where no statement is in flight, so
                    // a line of another statement never opens one.
                    let strings = self.standard_strings();
                    if next_token
                        && let Some((start, prefix)) =
                            run_target(line, (line_offset, line_at), strings)
                    {
                        let run = Run::new(&start, prefix).spaced(self.spacing).chunked(self.chunk);
                        self.state = State::InRun(Box::new(run));
                        self.longest = NO_ROW;
                        // Read again inside the run, once its reader has
                        // said what its table declares (`declare_run`) —
                        // in the next buffer, where its loop draws the
                        // rows its lines write and drew none for this one
                        // (D191).
                        self.step_back(unread);
                        self.stopped = self.draws && !self.rows_drawn;
                        return Ok(Some(Event::RunStart(Box::new(start))));
                    }
                    if between_tokens && opens_with_line_comment(line) {
                        // The map's fallback for a statement its producer
                        // left without a `;`: a `--` line ends it.
                        self.statement.abandon();
                    }
                    let fed = self.statement.feed_line(unstripped);
                    let ends_statement = fed.semicolon.is_some();
                    // A CR opens and closes no region, so the region the line
                    // ends in is the one its last byte lies in.
                    let surfaced = match self.statement.region() {
                        Region::Quoted(_) | Region::Identifier => unstripped,
                        _ => line,
                    };
                    if fed.lex.dollar {
                        // Inside, entering, or leaving a dollar-quoted
                        // string: this line is body text or quoting syntax,
                        // never structure, regardless of what it looks like.
                        // A line that leaves one still reports *where* it did
                        // — see `DollarQuoteEnd` — and ends the statement in
                        // flight with it; the line itself stays unsurfaced.
                        if !matches!(self.statement.region(), Region::Dollar(_)) {
                            self.statement.abandon();
                            return Ok(Some(Event::DollarQuoteEnd(DollarQuoteEnd {
                                offset: self.position(),
                            })));
                        }
                        continue;
                    }
                    if !between_tokens {
                        // The continuation of a string, a quoted identifier
                        // or a comment: content, surfaced as the statement's
                        // next line and never read as structure.
                        return Ok(Some(Event::Line(Line {
                            offset: line_offset,
                            raw: surfaced,
                            between_tokens,
                            ends_statement,
                        })));
                    }

                    // Line-anchored: only a line that both starts with `COPY`,
                    // past spaces and tabs, and matches the full header
                    // grammar is structural.
                    // Everything else — SQL, comments, psql meta-commands —
                    // is surfaced as a line and never as structure, a bare
                    // `BEGIN;` aside (below).
                    if let Some(header) = parse_copy_header(line) {
                        self.statement.abandon();
                        self.state = State::InCopy { rows: 0, header_offset: line_offset };
                        self.streams_rows = false;
                        self.longest = NO_ROW;
                        self.endings =
                            Endings::Refused { table: header.qualified_name(), first: None };
                        return Ok(Some(Event::CopyStart(Box::new(CopyStart {
                            header,
                            header_offset: line_offset,
                            data_offset: self.position(),
                            line: line_at,
                        }))));
                    }
                    // Line-anchored and exact, the same as `\.` below — see
                    // `LargeObjectStart`'s docs for why a bare `BEGIN;` is
                    // unambiguous.
                    if line == b"BEGIN;" {
                        self.statement.abandon();
                        self.state = State::InLargeObjectRegion { start_offset: line_offset };
                        return Ok(Some(Event::LargeObjectStart(LargeObjectStart {
                            start_offset: line_offset,
                        })));
                    }
                    // I50: the literal syntax every line after this one is
                    // written in.
                    if let Some(on) = standard_conforming_strings(line) {
                        self.statement.set_standard_strings(on);
                    }
                    return Ok(Some(Event::Line(Line {
                        offset: line_offset,
                        raw: surfaced,
                        between_tokens,
                        ends_statement,
                    })));
                }
                State::InCopy { rows, header_offset } => {
                    // The `\.` line is psql's to find, which it does whatever
                    // the block's rows end in, and only where an LF follows
                    // it (I91).
                    if is_terminator(line) {
                        if advance == unstripped.len() && self.endings.refuses_unended(unstripped) {
                            return Err(Error::UnendedCopyTerminator {
                                offset: self.at(line_offset),
                                table: self.copy_table().map(str::to_owned),
                            });
                        }
                        self.state = State::Outside;
                        self.streams_rows = false;
                        return Ok(Some(Event::CopyEnd(Box::new(CopyEnd {
                            terminator_offset: line_offset,
                            end_offset: self.position(),
                            row_count: rows,
                            longest_line: self.longest(),
                        }))));
                    }
                    let ending = if holds_cr { RowEnding::of(unstripped) } else { RowEnding::Lf };
                    self.endings.hold(ending, rows, (&self.start, line_offset))?;
                    // A CR a backslash escapes is the last field's byte; one
                    // ending a bare-CR block's line is stripped (`KD101`).
                    let raw = match unstripped.split_last() {
                        Some((b'\r', head)) if !escaped(unstripped, head.len()) => head,
                        _ => unstripped,
                    };
                    // Its length as I71 measures it, the line ending
                    // included (`docs/design/decisions.md`, "D140").
                    self.measure(line_offset, advance as u64);
                    self.state = State::InCopy { rows: rows + 1, header_offset };
                    return Ok(Some(Event::Row(Row { offset: line_offset, index: rows, raw })));
                }
                State::InRun(ref mut run) => {
                    // A piece's line, read by its own path, so the run's
                    // serial read asks one test of it.
                    if run.is_piece() {
                        let at = (line_offset, line_at);
                        match self.piece_line(buf, at, (line, unstripped), unread)? {
                            ControlFlow::Continue(()) => continue,
                            ControlFlow::Break(event) => return Ok(event),
                        }
                    }
                    let Some(ends) = ends_run(run, (line, unstripped), line_offset, advance) else {
                        continue;
                    };
                    if ends {
                        // The line is read again outside the run.
                        self.step_back(unread);
                        return self.end_run().map(Some);
                    }
                    self.run_line(buf, (line_offset, line_at), unstripped)?;
                    continue;
                }
                State::InLargeObjectRegion { .. } => {
                    if line == b"COMMIT;" {
                        self.state = State::Outside;
                        return Ok(Some(Event::LargeObjectEnd(LargeObjectEnd {
                            end_offset: self.position(),
                        })));
                    }
                    // Contents are never parsed (`crate::map`, "Bulk
                    // regions"): there is nothing in a `lo_open`/`lowrite`/
                    // `lo_close` line a query engine wants, so it is skipped
                    // unread rather than surfaced as an event.
                    continue;
                }
            }
        }
    }
}

#[cfg(test)]
impl Scanner {
    /// The row bytes the open run keeps allocated, its buffer's capacity and
    /// what it maps — `None` outside a run.
    pub(crate) fn run_written(&self) -> Option<(usize, Option<usize>)> {
        match &self.state {
            State::InRun(run) => Some(run.written_allocated()),
            _ => None,
        }
    }

    /// How many layouts the open run settled afresh ([`Run::layouts_settled`])
    /// — `None` outside a run.
    pub(crate) fn run_layouts_settled(&self) -> Option<usize> {
        match &self.state {
            State::InRun(run) => Some(run.layouts_settled()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
