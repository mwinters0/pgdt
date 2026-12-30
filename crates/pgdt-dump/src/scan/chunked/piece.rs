//! **A run's piece read a chunk at a time from a source**: the chunked read
//! loop ([`ChunkedScanner`]) driving a scanner entered at a piece of an
//! `INSERT` run ([`RunPiece`](crate::scan::RunPiece)'s, out of one buffer),
//! answering what that read answers, and drawing on its run's ledger as the
//! run's serial read does — a unit it holds past its chunk and its row, its
//! line's rows, and a row's excess (`docs/design/decisions.md`, "D187",
//! "D189", "D191"). A guessed piece's cut line is found across reads
//! ([`ChunkedRunPiece::at_cut`]; "D196").
//!
//! **An exact entry holds bytes behind where it is entered** — the head of
//! the statement it stands in, or the tuple open there — which its first
//! buffer must begin with ([`RunEntry::held_from`]). They are its carry's
//! unit from the start, its scanner having read them already, drawn for
//! before they are read back, as a unit given up is
//! ([`ChunkCarry::give_up`]; "D198").

use std::ops::Range;

use bytes::Bytes;

use super::{
    Charge, ChunkCarry, ChunkEvents, ChunkedScanner, Drawing, FieldFold, Leftover, PassEnd,
    PastOwn, ReadOptions, Reading, ReadsChunks, absorbing_charge, admitted, line_rows,
};
use crate::scan::{Event, PieceEnd, RunEntry, RunRow, Scanner, Unwritten};
use pgdt_core::{Position, Result};
use pgdt_io::internal::ReaderThread;
use pgdt_io::{Admission, BlockingRead, Extent, Holder};
use pgdt_model::FileLine;

/// **A piece of an `INSERT` run read a chunk at a time from a source**: a
/// scanner entered at its [`RunEntry`], read from the first byte that entry
/// holds to the first cut line at or past its limit, or its run's end,
/// handing out its tuples and statement ends relative to its entry, as
/// [`RunPiece::cut`](crate::scan::RunPiece::cut) does out of one buffer.
///
/// **Its run reads under its entry's state**, the spacing its checkpoints
/// are placed at and the chunk its rows leave their buffer past, and never
/// its read loop's: a guess settles only where that state is the exit's
/// ([`RunExit::settles`](crate::scan::RunExit::settles)).
#[derive(Debug)]
pub struct ChunkedRunPiece {
    chunked: ChunkedScanner,
    /// Where it was entered.
    at: u64,
    /// The bytes its exact entry holds behind `at`, read back before its
    /// first chunk once drawn for, `None` once read or where it holds none.
    held: Option<Range<u64>>,
    done: bool,
}

impl ChunkedRunPiece {
    /// **The piece entered at `entry`, at `at`, a line's start it numbers
    /// `line`, to the first cut line at or past `limit`**, read in `read`'s
    /// chunks from a source whose extent is `extent`: its first read at the
    /// first byte `entry` holds, or at `at`.
    pub fn cut(
        entry: &RunEntry,
        (at, line): (Position, FileLine),
        limit: u64,
        extent: Extent,
        read: ReadOptions,
    ) -> Self {
        let scanner = Scanner::enter_run(entry, at.clone(), line, (limit, true));
        let at = at.offset();
        let held = scanner.held_from()..at;
        let mut chunked = ChunkedScanner {
            carry: ChunkCarry::new(read.chunk()).standing(&scanner),
            read_pos: at,
            scanner: scanner.held_to(read.line_bound()),
            chunk: Bytes::new(),
            kept: Bytes::new(),
            next: None,
            begun: None,
            end: extent.exact(),
            own_end: None,
            chunk_size: read.chunk(),
            line_bound: read.line_bound(),
            spacing: read.checkpoint_spacing(),
            pass: None,
            offset: 0,
            line_start: 0,
            #[cfg(test)]
            ahead: 0,
            #[cfg(feature = "introspect")]
            reader: pgdt_core::internal::Reader::Run,
            #[cfg(feature = "introspect")]
            scanning: None,
        };
        // Its scanner has read them, so they are a unit it holds and has
        // scanned past, as a carry pass leaves one (`Leftover::Unit`), and not
        // an empty carry.
        if !held.is_empty() {
            chunked.carry.left = Leftover::Unit { from: 0, scanned: (at - held.start) as usize };
        }
        Self { chunked, at, held: (!held.is_empty()).then_some(held), done: false }
    }

    /// **The piece guessed at the first cut line at or past `from` before
    /// `to`**, found by reading a chunk at a time from the byte before `from` on
    /// `thread`, the piece's reader's, which so writes its first chunk, and
    /// guessed from it over `base`'s run ([`RunEntry::at_cut`]), numbering
    /// its lines from the first, to the first cut line at or past `limit`:
    /// the guess, which the exit before it settles or refutes, and the piece,
    /// its first chunk the rest of the search's last read where the cut line
    /// began in it, read again from the line's start otherwise, or where the
    /// file's end ends that line. `None` where no cut line starts there, the
    /// piece empty.
    ///
    /// **It draws nothing while it searches** ("D198"): it holds a read, its
    /// reader's own term, and the first bytes of the line being looked at, no
    /// more than [`RunEntry::cut_head`] of them, on no bill.
    /// **No read of it begun before `to`'s last byte crosses it**, so
    /// a piece no line starts in is found empty out of its own bytes, and one a
    /// line starts in by no more than that line's first past them.
    pub async fn at_cut(
        base: &RunEntry,
        (from, to): (Position, u64),
        limit: u64,
        (thread, extent): (&ReaderThread<'_>, Extent),
        read: ReadOptions,
    ) -> Result<Option<(RunEntry, Self)>> {
        let found = find_cut_line(base, (from.offset(), to), thread, extent, read).await?;
        let Some((at, guess, kept)) = found else { return Ok(None) };
        let at = (from.at(at), FileLine::FIRST);
        let mut piece = Self::cut(&guess, at, limit, extent, read);
        piece.chunked.kept = kept;
        Ok(Some((guess, piece)))
    }

    /// **The same piece, a read of its own begun before `end` ending there**:
    /// where a reader reading past it would wait on another's
    /// ([`own_read`](Self::own_read)).
    pub fn own_reads_to(mut self, end: u64) -> Self {
        self.chunked.own_end = Some(end);
        self
    }

    /// **Whether its reads have come to the end of its own**
    /// ([`own_reads_to`](Self::own_reads_to)), only what finds its exit left
    /// to read: never of a piece no end was stated for.
    pub fn own_read(&self) -> bool {
        self.chunked.own_end.is_some_and(|end| self.chunked.read_pos >= end)
    }

    /// **What its next read is to be** in the job that scanned its last chunk,
    /// `holder` drawing for it: held while that read is made
    /// ([`read_here`](Self::read_here)), and where it is a decode to be drawn for,
    /// left to the next [`read_chunk_on`](Self::read_chunk_on).
    pub fn reading(&self, past: &PastOwn, holder: &Holder) -> Reading {
        self.chunked.reads_next().map_or(Reading::Billed, |next| past.reading(holder, next))
    }

    /// Where it was entered: a line's start, its cut line where it was
    /// guessed.
    pub fn at(&self) -> u64 {
        self.at
    }

    /// Whether it has reached its exit or its run's end: what
    /// [`end`](Self::end) then answers.
    pub fn done(&self) -> bool {
        self.done
    }

    /// **Read its next chunk on `thread`, the piece's own**, drawing what
    /// its carry holds past its chunk through `drawing`, where its loop
    /// draws — the bytes its exact entry holds read back first, drawn for
    /// before they are read: every read it makes, and what it then does with
    /// the chunk before it draws — the line held to the bound, and what the
    /// draw will charge — one job there, or none where the job scanning its
    /// last chunk read it ([`read_here`](Self::read_here)), and the draw
    /// awaited here, the one its job began taken up where it was left
    /// ([`draw_here`](Self::draw_here)), so a worker reads, measures and scans a chunk on
    /// one thread (`docs/design/decisions.md`, "D52", "D281"). The piece goes
    /// to the thread with the job and comes back with the chunk, its events
    /// handed out by [`events`](Self::events).
    ///
    /// **A read past its own rows its thread would decode for is drawn for first**
    /// ([`draw_past_own`](super::draw_past_own)).
    pub async fn read_chunk_on(
        mut self: Box<Self>,
        thread: &ReaderThread<'_>,
        mut drawing: Option<Drawing<'_>>,
    ) -> Result<(Box<Self>, RunChunk)> {
        self.read_held(thread, drawing.as_mut()).await?;
        let _reading = match &mut drawing {
            Some(drawing) => self.chunked.draw_past(drawing.before(), thread).await?,
            None => None,
        };
        let (mut piece, mut bytes, absorbing) =
            ChunkedScanner::read_on(self, thread, drawing.is_some()).await?;
        if let (Some(drawing), Some(absorbing)) = (drawing, absorbing) {
            piece.chunked.draw_on(drawing, thread, &mut bytes, absorbing).await?;
        }
        Ok((piece, RunChunk(bytes)))
    }

    /// **`piece`'s next chunk, read in the job its last chunk's events ran
    /// out in** where it is not yet done, through `read`, its source's read
    /// there, its loop drawing where `draws`
    /// ([`ChunkedScanner::read_here`]): the read the next
    /// [`read_chunk_on`](Self::read_chunk_on) then draws for, so a chunk
    /// whose events run out costs its reader one job
    /// (`docs/design/decisions.md`, "D281").
    pub fn read_here(piece: &mut Box<Self>, read: Option<&dyn BlockingRead>, draws: bool) {
        debug_assert!(piece.held.is_none(), "read here before its held bytes are read back");
        if !piece.done {
            ChunkedScanner::read_here(piece, read, draws);
        }
    }

    /// **The chunk [`read_here`](Self::read_here) read, drawn for through
    /// `drawing` in the same job, where its draw waits on nothing**
    /// ([`ChunkedScanner::draw_here`]): the chunk the job scans on with, or
    /// `None` where the job ends, the next
    /// [`read_chunk_on`](Self::read_chunk_on) taking the chunk and the draw
    /// up on the runtime (`docs/design/decisions.md`, "D281").
    pub fn draw_here(&mut self, drawing: Drawing<'_>) -> Option<RunChunk> {
        debug_assert!(self.held.is_none(), "drawn here before its held bytes are read back");
        self.chunked.draw_here(drawing).map(RunChunk)
    }

    /// **Read back the bytes its exact entry holds**, drawn for through
    /// `drawing` first, reading on `thread` — only before its first chunk,
    /// so it holds no read yet; `ChunkedScanner::read_on` lets each later
    /// one's read before go (`docs/design/decisions.md`, "D5").
    async fn read_held(
        &mut self,
        thread: &ReaderThread<'_>,
        drawing: Option<&mut Drawing<'_>>,
    ) -> Result<()> {
        debug_assert!(!self.done, "a chunk read past a piece's end");
        let Some(held) = self.held.take() else { return Ok(()) };
        let (carry, scanner) = (&mut self.chunked.carry, &self.chunked.scanner);
        read_back(carry, drawing, thread, (scanner, held))
            .await
            .map_err(|e| e.in_run_of(|| scanner.run_table()))
    }

    /// The events of `chunk`, its [`read_chunk_on`](Self::read_chunk_on)'s.
    pub fn events(&mut self, chunk: RunChunk) -> RunPieceEvents<'_> {
        let events = self.chunked.feed(chunk.0, None);
        RunPieceEvents { events, done: &mut self.done }
    }

    /// **What it answers**, once [`done`](Self::done): `None` before.
    pub fn end(mut self) -> Option<PieceEnd> {
        self.done.then(|| self.chunked.scanner.take_piece_end()).flatten()
    }
}

impl ReadsChunks for Box<ChunkedRunPiece> {
    /// A run's line is never streamed, so nothing folds one.
    fn chunked(&mut self) -> (&mut ChunkedScanner, Option<&mut dyn FieldFold>) {
        (&mut self.chunked, None)
    }
}

/// One chunk of a [`ChunkedRunPiece`], read and drawn for, its events not
/// yet handed out ([`ChunkedRunPiece::events`]).
#[derive(Debug)]
pub struct RunChunk(Bytes);

/// One chunk's events of a [`ChunkedRunPiece`], in file order.
#[derive(Debug)]
pub struct RunPieceEvents<'a> {
    events: ChunkEvents<'a>,
    done: &'a mut bool,
}

impl<'a> RunPieceEvents<'a> {
    /// **Its next tuple or statement end** — `None` once the chunk has none
    /// left, or once the piece has reached its exit or its run's end, which
    /// [`ChunkedRunPiece::done`] then says.
    pub fn next_event(&mut self) -> Result<Option<Event<'a>>> {
        if *self.done {
            return Ok(None);
        }
        let events = &mut self.events;
        loop {
            match events.scanner.next_event(events.span, events.span_eof)? {
                // The run's end is the piece's answer (`PieceEnd::end`).
                Some(Event::RunEnd(_)) => return Ok(self.finish()),
                Some(event) => return Ok(Some(event)),
                // At its exit, the rest of the chunk the next piece's.
                None if events.scanner.piece_ended() => return Ok(self.finish()),
                None => match events.end_pass()? {
                    PassEnd::Next => {}
                    PassEnd::Done => return Ok(None),
                    PassEnd::Streamed(_) => unreachable!("a run's line is never streamed"),
                },
            }
        }
    }

    /// The piece is done: the chunk is left with no pass to scan.
    fn finish(&mut self) -> Option<Event<'a>> {
        *self.done = true;
        self.events.run_out();
        None
    }

    /// The row written for the tuple it last handed out, as
    /// [`ChunkEvents::run_row`] has it.
    pub fn run_row(&self) -> Option<std::result::Result<RunRow<'_>, Unwritten>> {
        self.events.run_row()
    }

    /// The columns its run lists, as [`ChunkEvents::run_columns`] has them.
    pub fn run_columns(&self) -> Option<Vec<String>> {
        self.events.run_columns()
    }

    /// Whether it writes its tuples' rows from its next line, or only checks
    /// each ([`ChunkEvents::write_run_rows`]).
    pub fn write_run_rows(&mut self, writes: bool) {
        self.events.write_run_rows(writes);
    }
}

/// **Read back `held`, the bytes `scanner`'s exact entry holds**, into `carry`, whose
/// unit they are, once `drawing`, where its loop draws, has drawn for them
/// alone by the first absorb's formula — the unit past its chunk with its
/// row, beside its line's rows ([`absorbing_charge`]) — a chunk at a time, as a unit given up
/// is read back ([`ChunkCarry::restore`]). **They are within the bound**: the
/// piece before held them as its carry's unit, or in one chunk
/// (`docs/design/decisions.md`, "D164").
async fn read_back(
    carry: &mut ChunkCarry,
    drawing: Option<&mut Drawing<'_>>,
    thread: &ReaderThread<'_>,
    (scanner, held): (&Scanner, Range<u64>),
) -> Result<()> {
    let outgrows = carry.line.outgrows();
    if let Some(Drawing { holder, charge, .. }) = drawing {
        let bytes = held.end - held.start;
        let past = if bytes > outgrows as u64 { bytes } else { 0 };
        let rows = carry.writes_rows().then(|| line_rows(outgrows));
        if let Some(drawn) = absorbing_charge(past, rows, None, *charge) {
            // Holding nothing, it has nothing to give up.
            let charge = Charge::of(Some(drawn), scanner.at(held.start), carry);
            let mut no = Bytes::new();
            while admitted(holder, &charge, (thread, &mut no), None).await? == Admission::GiveUp {}
        }
    }
    let mut at = held.start;
    while at < held.end {
        let want = (outgrows.max(1) as u64).min(held.end - at);
        carry.restore(&thread.read_range(at, want as usize).await?);
        at += want;
    }
    Ok(())
}

/// **The first cut line at or past `from` before `to`**, read on `thread`
/// a chunk at a time: where it starts, the guess it names over `base`'s run,
/// and the rest of the last read from it on — empty where the line's head
/// began in an earlier read, or the file's end ends the line. A line's start is looked at no further than
/// [`RunEntry::cut_head`] bytes, across reads.
async fn find_cut_line(
    base: &RunEntry,
    (from, to): (u64, u64),
    thread: &ReaderThread<'_>,
    extent: Extent,
    read: ReadOptions,
) -> Result<Option<(u64, RunEntry, Bytes)>> {
    let need = base.cut_head();
    // The byte before `from` says whether `from` starts a line.
    let mut pos = from.saturating_sub(1);
    let mut line = Head { start: (from == 0).then_some(0), bytes: Vec::with_capacity(need) };
    loop {
        // A line starts past the LF before it, none before `pos` ending one.
        if line.start.unwrap_or(pos + 1) >= to {
            return Ok(None);
        }
        let own = to - 1;
        let until = if pos < own { own } else { u64::MAX };
        let want = read.chunk().min(until.saturating_sub(pos) as usize);
        let (bytes, eof) = match extent.exact() {
            Some(end) => {
                let want = want.min(end.saturating_sub(pos) as usize);
                let bytes = match want {
                    0 => Bytes::new(),
                    want => thread.read_range(pos, want).await?,
                };
                (bytes, pos + want as u64 >= end)
            }
            None => {
                let bytes = thread.read_at_most(pos, want).await?;
                let eof = bytes.len() < want;
                (bytes, eof)
            }
        };
        let mut i = 0;
        while i < bytes.len() {
            let Some(start) = line.start else {
                match memchr::memchr(b'\n', &bytes[i..]) {
                    Some(nl) => {
                        let start = pos + (i + nl + 1) as u64;
                        if start >= to {
                            return Ok(None);
                        }
                        line.start = Some(start);
                        i += nl + 1;
                    }
                    None => i = bytes.len(),
                }
                continue;
            };
            let window = &bytes[i..(i + need - line.bytes.len()).min(bytes.len())];
            let ended = memchr::memchr(b'\n', window);
            let taken = ended.unwrap_or(window.len());
            line.bytes.extend_from_slice(&window[..taken]);
            i += taken;
            if ended.is_some() || line.bytes.len() == need {
                if let Some(guess) = base.at_cut(&line.bytes) {
                    let kept = start
                        .checked_sub(pos)
                        .map_or_else(Bytes::new, |from| bytes.slice(from as usize..));
                    return Ok(Some((start, guess, kept)));
                }
                line.start = None;
                line.bytes.clear();
            }
        }
        pos += bytes.len() as u64;
        if eof {
            // A line the file's end ends.
            let found = line.start.zip(base.at_cut(&line.bytes));
            return Ok(found.map(|(start, guess)| (start, guess, Bytes::new())));
        }
    }
}

/// The start of the line a cut-line search is looking at, and its first
/// bytes so far.
struct Head {
    start: Option<u64>,
    bytes: Vec<u8>,
}

#[cfg(test)]
mod tests;
