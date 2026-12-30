//! **A block's piece read, and the pieces folded in file order**: a `COPY`
//! block's interior or an `INSERT` run, from a point inside it to a limit,
//! answering what the block's serial read answers over its bytes, each
//! shape's fold the scanner's own rules for it. Where a block is cut, how its
//! pieces are dispatched, and the settle and the re-read are `pgdt_mapping`'s
//! interior split's.
//!
//! **A `COPY` block's piece** is one piece of its open interior: what a
//! worker answers of it on its own, and how the pieces fold back into the
//! block's totals (`docs/design/decisions.md`, "D52"). [`scan_piece`] is what one worker
//! runs and [`merge`] what the leader does with the answers; both are
//! synchronous and do no I/O, [`scan_piece`] taking a `&[u8]` rather than
//! a source.
//!
//! **Two invariants make the split sound, and no third is needed.** I15 puts a
//! literal LF among the escaped things in COPY TEXT output, so every LF byte
//! inside a data region is a row boundary; I7 says `LF 5C 2E` cannot open a
//! data line, so the first line of the interior that *is* `\.` is the
//! terminator. Both are about a **line start**, which is why a piece resyncs
//! to one rather than being handed a mid-row byte ([`PieceEntry`]).
//!
//! **A piece is not a byte range, exactly as a replay segment is not**
//! (`docs/design/decisions.md`, "D51"): its `limit` is not where reading
//! stops, the piece running through the line that *ends* at the first LF at or
//! after `limit` — the row the next piece's resync then skips. So a row
//! straddling a cut belongs to the piece before it, once.
//!
//! **An `INSERT` run's piece** is the run's lines from a line's start inside
//! it to a limit, read by a scanner entered there, answering what the run's
//! serial read answers over its bytes, relative to where it was entered
//! (`docs/design/decisions.md`, "D194").
//!
//! **A piece is entered** ([`RunEntry`]) in one of three places a line's
//! start can be in — between statements, between a statement's tuples, or
//! inside a tuple the piece before owns — its lexer in one of three states
//! ([`Entry`](crate::lex::Entry)), the run's columns and its statement's layout as founded
//! before it: a place a guess can name. Or it is entered exactly where the
//! piece before left the run's read, wherever that is, the statement in
//! flight's head or the tuple it stands in held from where it begins.
//!
//! **A piece cut anywhere is entered at a cut line** — one restating the
//! run's `INSERT INTO`, or opening `\t(` — guessed from it, and reads to the
//! next piece's, numbering its lines from the line it is handed
//! ([`RunPiece::cut`], [`RunEntry::at_cut`]; `docs/design/decisions.md`,
//! "D196").
//!
//! **A piece reads every line starting before its limit, and a tuple
//! straddling the limit is its own**: it reads on past the limit to that
//! tuple's `)`, hands it out, and stops there. The piece after it is entered
//! at the limit inside that tuple, which it reads past handing nothing out.
//! **Where it leaves the run is its exit** ([`RunExit`]): the run's read
//! exactly at the limit, and the place it stands in there where it is one —
//! for a straddling tuple, the place inside it at the limit, which the piece
//! after reads past (`docs/design/decisions.md`, "D195").
//!
//! **What it answers is relative to its entry** ([`PieceEnd`]): its tuples
//! counted from its first, the statement it was entered inside counted from
//! its entry, its first tuple a checkpoint only where the pieces before it
//! leave it the first in its window. [`RunFold`] folds the pieces' answers
//! in file order into what the run's serial read answers ("D194").
//! Synchronous, and no I/O: a piece is read out of a buffer its caller hands
//! it.

use pgdt_core::{COPY_BLOCK_TERMINATOR, Error, Position, Result};
use pgdt_model::internal::{Recorder, RowObserver};
use pgdt_model::{Construct, FileLine, StandardStrings};

use super::{
    BegunStatement, Checkpoint, ChunkCarry, ChunkPass, CopyEnd, Event, Excess, FieldFold, Met,
    PieceEnd, PieceEndings, RowEnding, RunEnd, RunEntry, RunRow, RunTuple, ScannedLine, Scanner,
    StatementEnd, StatementStart, StreamedLine, Unwritten, is_terminator, unended_refused,
};

/// Where a piece's first byte sits relative to the rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PieceEntry {
    /// The piece begins exactly on a row start — the block's own
    /// `data_offset`, just past the header line's LF, or where the piece
    /// before it read through — and needs no resync.
    RowStart,
    /// The piece begins at a cut that knows nothing about rows: its first row
    /// is the one starting just past the first LF at or after the cut.
    ///
    /// A piece inside a long line searches its own range for one, holding
    /// nothing, beside the others, and so learns it is empty.
    /// Handing that piece to the leader, or merging empty pieces into their
    /// predecessor, would save only pieces not yet cut, the leader cutting as
    /// many ahead as its width.
    Resync,
}

/// What one worker found in its piece of a `COPY` block's interior.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceScan {
    /// Data rows this piece owns: every line it consumed before the
    /// terminator, or every line it consumed at all.
    pub rows: u64,
    /// `(terminator_offset, end_offset)` where this piece held the `\.` line.
    ///
    /// **A piece past the block's end can report one too**, having scanned DDL
    /// as if it were rows. [`merge`] takes the **earliest** piece that reports
    /// one, and every piece before the true terminator is inside the block,
    /// where I7 makes a `\.` line unambiguous.
    pub terminator: Option<(u64, u64)>,
    /// Absolute offset just past the last line this piece consumed: where a
    /// contiguous next piece's resync lands, and what a caller checks the
    /// tiling against.
    pub through: u64,
    /// The line from [`PieceScan::through`] on that the file's end closes with
    /// no LF, where this piece read there and the line is its own.
    pub unended: Option<Unended>,
    /// How this piece's rows end against each other, which [`BlockEndings`]
    /// holds against the block's first row.
    pub endings: PieceEndings,
    /// The longest of the rows this piece owns, which [`merge`] folds in file
    /// order into the block's.
    pub longest_line: Option<ScannedLine>,
    /// How a piece continuing from [`PieceScan::through`] must enter.
    ///
    /// **[`PieceEntry::RowStart`] almost always, and the exception is why this
    /// is reported rather than inferred.** A piece that consumed a line
    /// boundary leaves `through` just past an LF, a row start; a
    /// [`PieceEntry::Resync`] piece that found no LF leaves it mid-row, and the
    /// two can produce the same `(rows, through)` pair.
    pub next: PieceEntry,
}

impl PieceScan {
    /// `(terminator_offset, end_offset)` where the block ends in this piece: at
    /// its [`terminator`](Self::terminator), or at a `\.` line the file's end
    /// closes, once [`BlockEndings::hold`] has refused it not.
    fn end(&self) -> Option<(u64, u64)> {
        self.terminator.or(match self.unended {
            Some(Unended::Marker { cr }) => Some((
                self.through,
                self.through + COPY_BLOCK_TERMINATOR.len() as u64 + u64::from(cr),
            )),
            Some(Unended::Row(_)) | None => None,
        })
    }
}

/// **A line the file's end closes with no LF after it**, read by the piece it
/// begins in and consumed by none. The serial scanner reads it as the block's
/// last row or as its `\.` line, which only the block's first row can judge, so
/// it is told to the leader ([`BlockEndings::hold`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unended {
    /// `\.`, and a CR after it where `cr`.
    Marker { cr: bool },
    /// A row, by how its bytes end.
    Row(RowEnding),
}

impl Unended {
    /// What `tail` is, a line's start to the file's end; `None` where the file
    /// ends at a line's.
    fn of(tail: &[u8]) -> Option<Self> {
        let line = tail.strip_suffix(b"\r").unwrap_or(tail);
        match tail {
            [] => None,
            _ if is_terminator(line) => Some(Self::Marker { cr: line.len() < tail.len() }),
            _ => Some(Self::Row(RowEnding::of(tail))),
        }
    }
}

/// Scan one piece of an open `COPY` block's interior.
///
/// `bytes` are the file's bytes starting at absolute offset `base`, and they
/// must run **past** `limit` far enough to complete the line that straddles it
/// — the caller's job. A piece handed exactly `[base, limit)` is one whose
/// last line was cut short and therefore not counted.
///
/// Every row the piece owns is handed to `recorder`, the piece's
/// ([`Recorder::piece`]), which records it as its block records a row: its
/// census, where the block is at the data level, and its observer, where it
/// gathers or checks (`docs/design/decisions.md`, "D35", "D169").
/// **Synchronous and free of I/O**: [`scan_read`], which
/// a blocking thread runs once per read of the piece, calls it on each
/// span of the read it holds, so it takes a slice
/// rather than a source (`docs/design/decisions.md`, "D52").
pub fn scan_piece(
    bytes: &[u8],
    base: u64,
    entry: PieceEntry,
    limit: u64,
    recorder: &mut Recorder<dyn RowObserver>,
) -> Result<PieceScan> {
    let empty = |through: u64, next: PieceEntry| PieceScan {
        rows: 0,
        terminator: None,
        through,
        unended: None,
        endings: PieceEndings::default(),
        longest_line: None,
        next,
    };

    // The resync, a real forward read rather than a scanner started one byte
    // early: I7's guarantee is about a *line start*, and a row's own tail can
    // be `\.`, which a scanner entered mid-row would read as the terminator.
    let (start, skip) = match entry {
        PieceEntry::RowStart => (base, 0usize),
        PieceEntry::Resync => match memchr::memchr(b'\n', bytes) {
            Some(nl) => (base + nl as u64 + 1, nl + 1),
            // No line boundary anywhere in this piece: one row spans the whole
            // of it and belongs to the piece before this one. The resync is
            // unfinished, so a continuation must go on looking for the LF.
            None => return Ok(empty(base + bytes.len() as u64, PieceEntry::Resync)),
        },
    };
    // Two cuts fell inside one row. The row belongs to the piece before this
    // one, so this piece is empty rather than a duplicate.
    if start > limit {
        return Ok(empty(start, PieceEntry::RowStart));
    }

    let span = &bytes[skip..];
    // `header_offset` is only read back out of `Error::UnterminatedCopyBlock`,
    // which this loop cannot raise: it never claims end of file, so a piece
    // out of bytes reports no terminator rather than an unterminated block.
    // Deciding that is the leader's, the only party that knows.
    // A `COPY` block's rows, which no `standard_conforming_strings` reads,
    // numbered from the piece's own start: each is a line, so the leader
    // counts the region's lines from its rows. Nor does it raise an error
    // naming a position, an ending being recorded for the leader and no
    // buffer its last, so it is told of none but its own offsets.
    let at = Position::in_file(start);
    let mut scanner =
        Scanner::resume(at, Some((0, 0)), StandardStrings::On, FileLine::FIRST).recording_endings();
    let mut rows = 0u64;
    let mut terminator = None;

    while let Some(event) = scanner.next_event(span, false)? {
        match event {
            Event::Row(row) => {
                rows += 1;
                recorder.row(row.offset, row.raw);
            }
            Event::CopyEnd(end) => {
                terminator = Some((end.terminator_offset, end.end_offset));
                break;
            }
            // Unreachable: the scanner is in its `InCopy` state from the first
            // byte and leaves it only on the terminator, which breaks above,
            // and a streamed row is the serial read loop's
            // (`Scanner::streamed_row`), never `next_event`'s.
            Event::StreamedRow(_)
            | Event::CopyStart(_)
            | Event::RunStart(_)
            | Event::RunTuple(_)
            | Event::RunStatementEnd(_)
            | Event::RunEnd(_)
            | Event::Line(_)
            | Event::DollarQuoteEnd(_)
            | Event::LargeObjectStart(_)
            | Event::LargeObjectEnd(_) => {}
        }
        // The line just consumed ended at or past this piece's limit, so it
        // was its last. Checked *after* the event, the straddling row being
        // this piece's.
        if scanner.position() > limit {
            break;
        }
    }

    // The scanner only ever stops just past an LF, so every offset it can
    // report here is a row start; the `Resync`-found-no-LF arm above is the
    // sole exception.
    Ok(PieceScan {
        rows,
        terminator,
        through: scanner.position(),
        unended: None,
        endings: scanner.piece_endings(),
        longest_line: scanner.longest(),
        next: PieceEntry::RowStart,
    })
}

/// The piece a row streamed from `base` stands for ([`StreamedLine`]), as
/// [`scan_piece`] answers a span holding that row alone: one row, its ending
/// recorded, through its LF, its fields recorded as they went by — or, where
/// the file's end ended it, nothing consumed and the row told as
/// [`PieceScan::unended`], never the `\.` line, which is shorter than any row
/// streamed. What the recorder folded of such a row is past any block, a piece
/// ending in the file's end with no terminator before it being either past
/// the one an earlier piece holds, and discarded with everything there
/// (`pgdt_mapping`'s `interior::run_region`), or the block unterminated.
fn streamed_piece(base: u64, line: StreamedLine) -> PieceScan {
    let ended = line.terminated();
    PieceScan {
        rows: u64::from(ended),
        terminator: None,
        through: if ended { base + line.bytes() } else { base },
        unended: (!ended).then(|| Unended::Row(line.ending())),
        endings: PieceEndings { first: ended.then_some((line.ending(), base)), mismatch: None },
        longest_line: ended.then_some(ScannedLine { offset: base, len: line.bytes() }),
        next: PieceEntry::RowStart,
    }
}

/// What one read of a piece answered: its scans in file order, whether the
/// piece is finished, and how what follows it must enter.
#[derive(Debug)]
pub struct ReadScan {
    pub scans: Vec<PieceScan>,
    /// The piece read the line ending at or past its limit, found the
    /// terminator, or — resyncing — found no row start at or before its limit.
    pub done: bool,
    pub next: PieceEntry,
}

/// What a piece's streamed rows fold into: its recorder, where any part of
/// it folds a field — what [`scan_read`] hands its carry, and what a draw for
/// that carry asks which fields it holds.
pub fn folding(recorder: &mut Recorder<dyn RowObserver>) -> Option<&mut dyn FieldFold> {
    recorder.folds().then_some(recorder as &mut dyn FieldFold)
}

/// Scan `chunk`, the piece's bytes from absolute offset `offset`, after the
/// line `carry` holds from the read before: that line completed by the
/// chunk's first line-terminated prefix, then the rest of the chunk where it
/// lies, each a `scan_piece` of its own, and what the chunk leaves
/// unconsumed carried into the next read (`ChunkCarry`).
///
/// **So a piece reads each of its bytes once**: a line longer than a read
/// goes by read by read, its bytes searched for a newline only as each read
/// brings them, and is scanned once a read ends it, or streamed (below). `eof` is
/// whether `chunk` ends the file, which alone hands an unfinished line to
/// the scanner — never consumed, a `scan_piece` never claiming end of
/// file, but told where it is the piece's own ([`PieceScan::unended`]).
///
/// **A block streams its rows**: a row outgrowing its read is counted
/// without its bytes being kept ([`ChunkCarry`]), its fields folded into
/// `recorder` as they go by, a piece of its own (`streamed_piece`), so the
/// worker holds no line at any length, and a census and an observer only the
/// fields they read whole.
pub fn scan_read(
    carry: &mut ChunkCarry,
    chunk: &[u8],
    offset: u64,
    eof: bool,
    mut entry: PieceEntry,
    limit: u64,
    recorder: &mut Recorder<dyn RowObserver>,
) -> Result<ReadScan> {
    let line_base = offset - carry.carried() as u64;
    let mut passes = carry.absorb(chunk, eof, line_base, folding(recorder));
    passes.streams(true);
    let mut scans = Vec::new();
    if let Some(line) = passes.streamed() {
        debug_assert_eq!(entry, PieceEntry::RowStart, "a resync carries no line");
        let scan = streamed_piece(line_base, line);
        let done = scan.through > limit;
        if scan.through > line_base || eof {
            scans.push(scan);
        }
        if done {
            return Ok(ReadScan { scans, done, next: entry });
        }
    }
    for pass in [ChunkPass::Carry, ChunkPass::InPlace] {
        let (span, _) = passes.span(pass);
        if span.is_empty() {
            continue;
        }
        let base = match pass {
            ChunkPass::Carry => line_base,
            ChunkPass::InPlace => offset + (chunk.len() - span.len()) as u64,
        };
        let mut scan = scan_piece(span, base, entry, limit, recorder)?;
        // A resync that found no line boundary short of the limit has none
        // in the piece at all: whatever row runs through it is an earlier
        // piece's.
        let done = scan.terminator.is_some()
            || scan.through > limit
            || (scan.next == PieceEntry::Resync && scan.through >= limit);
        let used = (scan.through - base) as usize;
        // A resync that found no LF went through it all, telling no line.
        if eof && !done {
            scan.unended = Unended::of(&span[used..]);
        }
        passes.consumed(pass, used);
        entry = scan.next;
        if scan.through > base || done || eof {
            scans.push(scan);
        }
        if done {
            return Ok(ReadScan { scans, done, next: entry });
        }
    }
    Ok(ReadScan { scans, done: false, next: entry })
}

/// **The block's rows held to its first row's ending, piece by piece in file
/// order** (I91): a piece's own rows are held to its first, which is held to
/// the block's, so the first refusal found is the one a serial scan meets, a
/// line the file's end closes held last. Nothing past the piece the block ends
/// in is held, being past the block.
#[derive(Debug, Default)]
pub struct BlockEndings {
    /// The block's first row's ending, once a piece has held a row.
    first: Option<RowEnding>,
    /// The block's rows in the pieces held so far.
    rows: u64,
    /// Whether the block ended in a piece held so far.
    closed: bool,
}

impl BlockEndings {
    /// Hold `piece`, the next in file order of the block of `table` whose
    /// header is at `header`: the first line of it a restore refuses for its
    /// ending, a row or a `\.` line the file's end closes, raised as the serial
    /// scanner raises it.
    pub fn hold(&mut self, piece: &PieceScan, (header, table): (&Position, &str)) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        let before = self.rows;
        self.rows += piece.rows;
        self.closed = piece.end().is_some();
        if let Some((ending, offset)) = piece.endings.first {
            self.first.get_or_insert(ending);
            let mismatch = piece.endings.mismatch;
            let odd = mismatch.map(|(index, offset, ending)| (before + index, offset, ending));
            for row in [Some((before, offset, ending)), odd].into_iter().flatten() {
                self.hold_row(row, (header, table))?;
            }
        }
        match piece.unended {
            Some(Unended::Row(ending)) => {
                self.hold_row((self.rows, piece.through, ending), (header, table))
            }
            Some(Unended::Marker { cr }) if unended_refused(cr, self.first) => {
                let offset = header.at(piece.through);
                Err(Error::UnendedCopyTerminator { offset, table: Some(table.to_owned()) })
            }
            Some(Unended::Marker { .. }) | None => Ok(()),
        }
    }

    /// Hold the block's row `index`, at `offset`, ending as `ending`, to its
    /// first's: the first row itself, where it has held none.
    fn hold_row(
        &self,
        (index, offset, ending): (u64, u64, RowEnding),
        (header, table): (&Position, &str),
    ) -> Result<()> {
        match self.first.and_then(|first| ending.refused_in(first)) {
            Some(refusal) => Err(Error::RowEndingRefused {
                table: table.to_owned(),
                line: index + 1,
                line_offset: header.at(offset),
                refusal,
            }),
            None => Ok(()),
        }
    }
}

/// Fold `pieces` — one open `COPY` block's interior, in file order — into the
/// `CopyEnd` the serial scanner would have emitted, byte for byte
/// (`docs/design/decisions.md`, "D52"), stopping at the first piece the block
/// ends in, each held to the block first ([`BlockEndings::hold`]). `None` where
/// it ends in none of them: they stop short of its end, and the leader must hand
/// out more of the interior.
///
/// **The fold is order-dependent in where it stops, and in which of two
/// lines as long is the longest.** Row counts sum. What the order decides is
/// which pieces are *in* the fold, everything past the terminator not being
/// part of the block at all, and that the earliest of the longest lines
/// stands ([`ScannedLine::fold`]). What the pieces recorded folds in the same
/// order and stops at the same piece (`pgdt_mapping`'s `interior::run_region`).
pub fn merge(pieces: &[PieceScan]) -> Option<CopyEnd> {
    let mut row_count = 0u64;
    let mut longest_line = None;
    for piece in pieces {
        row_count += piece.rows;
        longest_line = ScannedLine::fold(longest_line, piece.longest_line);
        if let Some((terminator_offset, end_offset)) = piece.end() {
            return Some(CopyEnd { terminator_offset, end_offset, row_count, longest_line });
        }
    }
    None
}

/// **A piece of an `INSERT` run read out of a buffer of the file's**: a scanner entered at
/// its [`RunEntry`], handing out its tuples and statement ends as the run's
/// read does, relative to its entry, until its limit or the run's end.
#[derive(Debug)]
pub struct RunPiece {
    scanner: Scanner,
    done: bool,
}

impl RunPiece {
    /// **The piece entered at `entry`, at `at`, the start of a line on
    /// `line` inside the run, to `limit`**: it reads every line starting
    /// before `limit`, and past it a tuple straddling it.
    pub fn new(entry: &RunEntry, at: u64, line: FileLine, limit: u64) -> Self {
        Self {
            scanner: Scanner::enter_run(entry, Position::in_file(at), line, (limit, false)),
            done: false,
        }
    }

    /// **The piece entered at `entry`, at `at`, a line's start it numbers
    /// `line`, to the first cut line at or past `limit`**: it reads every
    /// line before that one, and past it a tuple straddling it — so pieces
    /// cut anywhere, each entered at the first cut line at or past its cut
    /// ([`RunEntry::at_cut`]), tile their run (`docs/design/decisions.md`,
    /// "D196").
    pub fn cut(entry: &RunEntry, at: u64, line: FileLine, limit: u64) -> Self {
        Self {
            scanner: Scanner::enter_run(entry, Position::in_file(at), line, (limit, true)),
            done: false,
        }
    }

    /// The absolute offset the buffer it reads must begin at: the first
    /// byte its entry holds, or where it was entered.
    pub fn base(&self) -> u64 {
        self.scanner.held_from()
    }

    /// **Its next tuple or statement end**, out of `buf`, the bytes from
    /// [`base`](Self::base) on, `eof` where they run to the file's end —
    /// `None` once it has reached its exit or its run's end, or where it
    /// needs bytes `buf` does not hold.
    pub fn next_event<'b>(&mut self, buf: &'b [u8], eof: bool) -> Result<Option<Event<'b>>> {
        if self.done {
            return Ok(None);
        }
        match self.scanner.next_event(buf, eof)? {
            Some(Event::RunEnd(_)) => {
                self.done = true;
                Ok(None)
            }
            event => {
                self.done = event.is_none() && self.scanner.piece_ended();
                Ok(event)
            }
        }
    }

    /// The row written for the tuple it last handed out, as
    /// [`Scanner::run_row`] has it.
    pub fn run_row(&self) -> Option<std::result::Result<RunRow<'_>, Unwritten>> {
        self.scanner.run_row()
    }

    /// The columns its run lists, as [`Scanner::run_columns`] has them: what
    /// a recorder opened at a tuple it handed out records its rows under.
    pub fn run_columns(&self) -> Option<Vec<String>> {
        self.scanner.run_columns()
    }

    /// Whether it writes its tuples' rows from its next line, or only
    /// checks each ([`ChunkEvents::write_run_rows`](crate::ChunkEvents::write_run_rows)):
    /// what a recorder opened at a tuple it handed out says, and its exit
    /// carries.
    pub fn write_run_rows(&mut self, writes: bool) {
        self.scanner.write_run_rows(writes);
    }

    /// **What it answers**, once it has handed out its last event: `None`
    /// before.
    pub fn end(mut self) -> Option<PieceEnd> {
        self.done.then(|| self.scanner.take_piece_end()).flatten()
    }
}

/// **A run's pieces folded in file order**: each one's tuples and statement
/// ends made the run's ([`tuple`](Self::tuple),
/// [`statement_end`](Self::statement_end)), then its answers
/// ([`piece`](Self::piece)), and the run's end as its serial read states it
/// ([`end`](Self::end)) — each piece's lines numbered as the run's from the
/// line it was entered on ([`enter`](Self::enter)).
#[derive(Debug, Default)]
pub struct RunFold {
    /// The LFs the run's numbering stands ahead of the piece being folded's.
    lines: u64,
    /// The run's line the piece being folded was entered on.
    entered: Option<FileLine>,
    /// The run's line at the last piece's exit, where the next is entered.
    next: Option<FileLine>,
    tuples: u64,
    /// The statement in flight at the last piece's exit.
    statement: Option<BegunStatement>,
    /// Whether the piece folded next was entered inside it, until its end.
    entering: bool,
    last_window: Option<u64>,
    blank: Option<ScannedLine>,
    longest: Option<ScannedLine>,
    excess: Option<Excess>,
    unread: Option<(StatementStart, Construct)>,
    vertical_tab: Option<StatementStart>,
    checkpoints: Vec<Checkpoint>,
    last_line: Option<(u64, FileLine, FileLine)>,
}

impl RunFold {
    /// **The piece folded next was entered on `line`, as it numbers its
    /// lines**, at the last piece's exit: each line it answers is moved to
    /// the run's numbering by as many as the exit's stands past `line` — by
    /// none for the run's first piece, entered on the run's own line
    /// (`docs/design/decisions.md`, "D196").
    pub fn enter(&mut self, line: FileLine) {
        self.lines = self.next.map_or(0, |next| next.get() - line.get());
        self.entered = Some(self.next.unwrap_or(line));
    }

    /// **Where the piece folded next stands in the run**, once
    /// [`enter`](Self::enter)ed and before any of its statement ends is
    /// folded: the tuples of the statement it was entered inside before its
    /// entry — none where it was entered between statements — and the run's
    /// line it was entered on. What a recorder of the piece's tuples is
    /// folded by (`docs/design/decisions.md`, "D197").
    pub fn entered(&self) -> (u64, FileLine) {
        let entered = self.statement.as_ref().filter(|_| self.entering);
        let line = self.entered.expect("a piece entered");
        (entered.map_or(0, |statement| statement.tuples), line)
    }

    /// A line the piece being folded answers, as the run numbers it.
    fn line(&self, line: FileLine) -> FileLine {
        line.after(self.lines)
    }

    /// A statement's start the piece being folded answers, as the run
    /// numbers its line.
    fn start(&self, start: StatementStart) -> StatementStart {
        StatementStart { line: self.line(start.line), ..start }
    }

    /// The run's tuple a piece's `tuple` is.
    pub fn tuple(&self, tuple: RunTuple) -> RunTuple {
        let entered = self.statement.as_ref().filter(|_| self.entering);
        let place = tuple.place + entered.map_or(0, |statement| statement.tuples);
        RunTuple { index: tuple.index + self.tuples, place, ..tuple }
    }

    /// The run's statement end a piece's `end` is: the first a piece entered
    /// inside a statement hands out ends that one, which the pieces before
    /// it met too.
    pub fn statement_end(&mut self, end: StatementEnd) -> StatementEnd {
        let end = StatementEnd { line: self.line(end.line), ..end };
        if !std::mem::take(&mut self.entering) {
            return end;
        }
        let met = self.statement.as_ref().map(|statement| statement.met).unwrap_or_default();
        StatementEnd {
            read: end.read && met.unread.is_none(),
            vertical_tab: end.vertical_tab || met.vertical_tab,
            ..end
        }
    }

    /// **Fold a piece's answers**, after its tuples and statement ends.
    pub fn piece(&mut self, end: &PieceEnd) {
        let base = self.tuples;
        let (mut before, mut entered_tuples, mut head) = (0, 0, None);
        if let Some(entered) = &end.entered {
            let statement = self.statement.as_mut().expect("a piece entered inside a statement");
            (before, entered_tuples) = (statement.tuples, entered.tuples);
            statement.head_end = statement.head_end.or(entered.head_end);
            head = Some((statement.statement, statement.head_end));
            statement.tuples += entered.tuples;
            statement.met = Met {
                unread: statement.met.unread.or(entered.met.unread),
                vertical_tab: statement.met.vertical_tab || entered.met.vertical_tab,
            };
            if entered.closed {
                let BegunStatement { start, met, .. } = self.statement.take().expect("entered");
                if let Some(construct) = met.unread {
                    self.unread.get_or_insert((start, construct));
                }
                if met.vertical_tab {
                    self.vertical_tab.get_or_insert(start);
                }
            }
        }
        if let Some((start, construct)) = end.unread {
            self.unread.get_or_insert((self.start(start), construct));
        }
        if let Some(vertical_tab) = end.vertical_tab {
            self.vertical_tab.get_or_insert(self.start(vertical_tab));
        }
        if let Some(begun) = end.begun {
            let (start, line) = (self.start(begun.start), self.line(begun.line));
            self.statement = Some(BegunStatement { start, line, ..begun });
        }
        let lines = self.lines;
        let rebased = |checkpoint: &Checkpoint| {
            let mut checkpoint = *checkpoint;
            checkpoint.line = checkpoint.line.after(lines);
            if checkpoint.row < entered_tuples {
                checkpoint.place += before;
                // Its statement's start and head may lie behind the piece: a
                // guessed one's always do, and an exact one's where the piece
                // before was itself guessed inside the statement, whose read it
                // goes on from.
                if let Some((statement, head_end)) = head {
                    checkpoint.statement = statement;
                    checkpoint.head = head_end.map_or(0, |head_end| head_end - statement);
                }
            }
            checkpoint.row += base;
            checkpoint
        };
        if let Some((first, window)) = &end.first
            && self.last_window.is_some_and(|last| last != *window)
        {
            self.checkpoints.push(rebased(first));
        }
        self.checkpoints.extend(end.checkpoints.iter().map(rebased));
        self.last_window = end.last_window.or(self.last_window);
        if let Some((offset, end_line, last)) = end.last_line {
            self.longest = ScannedLine::fold(self.longest, self.blank.take());
            self.last_line = Some((offset, self.line(end_line), self.line(last)));
        }
        self.longest = ScannedLine::fold(self.longest, end.longest_line);
        self.blank = ScannedLine::fold(self.blank, end.blank);
        self.excess = Excess::fold(self.excess, end.row_excess);
        self.tuples += end.tuples;
        self.entering = self.statement.is_some();
        self.next = end.exit.as_ref().map(|exit| self.line(exit.line()));
    }

    /// **The run's end**, `end` as the piece it ended in read it and
    /// `unclosed` its statement closed by it, as
    /// [`statement_end`](Self::statement_end) made it the run's — folded
    /// before that piece's answers.
    pub fn end(&self, end: &RunEnd, unclosed: Option<StatementEnd>) -> RunEnd {
        let (end_line, end_offset) = (self.line(end.end_line), end.end_offset);
        let (end_offset, end_line, last) =
            self.last_line.unwrap_or((end_offset, end_line, end_line));
        RunEnd {
            end_offset,
            end_line,
            row_count: self.tuples,
            columns: end.columns.clone(),
            unclosed: unclosed.map(|unclosed| StatementEnd { line: last, ..unclosed }),
            unread: self.unread,
            vertical_tab: self.vertical_tab,
            checkpoints: self.checkpoints.clone(),
            longest_line: self.longest,
            row_excess: self.excess,
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
