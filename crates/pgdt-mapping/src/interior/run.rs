//! **An `INSERT` run's interior split** (`docs/design/decisions.md`,
//! "D199"): a run the leader is offered at its start, read by the fold a
//! `COPY` block is read by ([`run_region`]), each piece but one read with none
//! out before it guessed from its cut line, settled in file order and folded
//! into the run's record and recorder until one reads the run's end.
//!
//! **A run is offered whole at its `RunStart`**, as a `COPY` block's rows are
//! at its `CopyStart` ([`scan_region`](super::scan_region)), the serial
//! scanner standing at its first line, but one ending in the chunk that
//! scanner holds, which it reads on ("D341"). It is read from there a piece at a
//! time until a tuple has opened the run's recorder and a statement has kept its
//! layout, those before that tuple on the leader's thread, recorded as the serial
//! read records them, then as many on workers as the fold is wide. What one piece
//! answers, and how the pieces fold back into the run's, is `pgdt_dump`'s
//! (`ChunkedRunPiece`, `RunFold`; "D194", "D196", "D198"), and what records
//! them `crate::open`'s (`OpenRun`; "D197").
//!
//! **A piece is the lines from the first cut line past its range's first byte
//! to the first past its last**, a cut line being one its bytes alone make one
//! ([`RunEntry::at_cut`]). So the pieces tile the run wherever they are cut, a
//! piece no cut line starts in is empty, and none reads the byte before its
//! range, its neighbour's.

use std::ops::Range;
use std::sync::Arc;

use pgdt_core::{Error, Position, Result};
use pgdt_dump::internal::{
    ChunkedRunPiece, Drawing, PastOwn, PieceEnd, Reading, RunChunk, RunEntry, RunExit, RunFold,
};
use pgdt_dump::{Event, RunEnd, RunStart};
use pgdt_io::internal::ReaderThread;
use pgdt_io::{BlockingRead, Decoded, Holder, OwnedSource, PartitionRead, Scanning};
use pgdt_model::{BlockRecord, FileLine};

use super::width::Shape;
use super::{Arrangement, On, OwnRead, Pieces, granting_wait, run_region};
use crate::context::ReadContext;
use crate::open::{OpenRun, OpenRunPiece, Opening};

/// One `INSERT` run, as the leader is offered it at its start: where it
/// begins, its read at its first line, what records its rows, how a
/// block is opened under its pass's policy, and the leader's own thread.
pub(crate) struct RunRegion<'a> {
    /// The run's start: its first byte and the line it is on.
    pub start: &'a RunStart,
    /// Where the run ends, where that is stated before it is read: the end of
    /// an archive's entry, which holds it and the blank lines after it
    /// ([`Region::end`](super::Region::end)).
    pub end: Option<u64>,
    /// The run's read exactly at its first line, once its reader has been
    /// told what its table declares and the size it is gathered at.
    pub entry: RunEntry,
    /// What records the run's rows, recording nothing yet.
    pub run: OpenRun,
    /// Opens a block under the pass's policy, given its header and where its
    /// data begins, as [`OpenRun::tuple`] and [`OpenRun::finish`] take it.
    pub opening: Opening,
    /// The leader's thread, the serial loop's, which reads and scans each
    /// piece it reads alone (`docs/design/decisions.md`, "D281").
    pub thread: &'a ReaderThread<'a>,
    /// The leader's own scan of the rows, where they are gathered or checked
    /// ([`Region::scanning`](super::Region::scanning)).
    pub scanning: Option<Scanning>,
}

/// What the leader made of a run it read.
pub(crate) enum RunScan {
    /// The run ended: its end as the serial scanner states it, and what its
    /// pass recorded of it, as its `RunEnd` arm would have finished it.
    Closed(Box<RunEnd>, Box<BlockRecord>),
    /// The pass's cancellation fired and no piece out held the run's end:
    /// nothing about the run is known.
    Cancelled,
}

/// **Read the run `region` opens in pieces**, under `arrangement`, and answer
/// its end and record as its serial read does.
///
/// **A refused field fails the pass in file order**, as its statement's
/// piece is folded, and a piece's failure is the run's only where the piece
/// is: one entered at a guess the piece before refutes, or past the piece
/// reading the run's end, read past it, and its read's failure is discarded
/// with it — a failure finding its cut line is the run's, raised before
/// its guess is tested unless a piece before it read the run's end — as a
/// `COPY` piece past the terminator's is (`docs/design/decisions.md`, "D52").
pub(crate) async fn scan_run<'a>(
    ctx: &ReadContext<'a>,
    arrangement: &Arrangement,
    mut region: RunRegion<'a>,
) -> Result<RunScan> {
    let scanning = region.scanning.take();
    let threads = scanning.as_ref().map(|scanning| scanning.leads(arrangement.workers));
    // What the source knows of its end, asked as the run was arranged.
    let ctx = ctx.ending_at(arrangement.extent);
    let range = (region.start.offset, region.end);
    let opening = Arc::clone(&region.opening);
    let pieces = Statements::of(region, arrangement);
    let read = granting_wait(&ctx, run_region(ctx, arrangement, range, threads, pieces)).await?;
    let Some(Statements { run: Some((run, _)), ended: Some(end), .. }) = read else {
        debug_assert!(ctx.cancel.is_cancelled(), "a run whose end no piece read");
        return Ok(RunScan::Cancelled);
    };
    let record = run.finish(&end, &*opening)?;
    Ok(RunScan::Closed(end, Box::new(record)))
}

/// **An `INSERT` run's statements, as the fold reads them**: where the pieces
/// folded leave the run, what a later piece is guessed over, and what records
/// and folds them.
struct Statements<'a> {
    /// The leader's thread, for a piece read alone, and what opens the run's
    /// block at its first tuple.
    thread: &'a ReaderThread<'a>,
    opening: Opening,
    /// What records the run and folds its pieces' answers: away with a piece
    /// read alone while that one is out.
    run: Option<(OpenRun, RunFold)>,
    /// Where the run's first byte is, which every position in it is made from.
    data: Position,
    /// The run's read exactly where the pieces folded leave it: at which line
    /// start, and on which line.
    exact: RunEntry,
    at: (u64, FileLine),
    /// The last piece's exit, which settles or refutes the next one's guess.
    exit: Option<Box<RunExit>>,
    /// **What the next piece is guessed over**, the last exit a statement had
    /// kept a layout at: `None` until one has and a tuple has opened the run's
    /// recorder, the pieces until then read one at a time, and recorded as the
    /// run's serial read records them until it is opened ("D197").
    base: Option<RunEntry>,
    /// Whether a piece's own reads end where its range does, a later one
    /// waiting on its neighbour's decode ("D340").
    whole: bool,
    /// Which of the source's parcels are in memory, where it says.
    decoded: Option<Decoded>,
    /// The run's end, once a piece read it.
    ended: Option<Box<RunEnd>>,
}

/// A piece cut, as a worker is asked to read it.
struct Ask<'a> {
    range: Range<u64>,
    whole: bool,
    /// What a read past its own is drawn for by: of none read alone, which its
    /// one reader's charge holds.
    past: Option<PastOwn>,
    entered: Entered<'a>,
}

/// How a piece is entered.
enum Entered<'a> {
    /// Exactly at `entry`, at `at`'s line start on its line, recorded by
    /// `recorder`.
    Exactly { entry: RunEntry, at: (Position, FileLine), recorder: OpenRunPiece },
    /// So, on the leader's `thread`, what records the run with it. It holds no
    /// parcel between two reads: no other reads beside it, and the parcel used
    /// last is not the one dropped.
    Alone {
        entry: RunEntry,
        at: (Position, FileLine),
        read: Box<Alone>,
        thread: &'a ReaderThread<'a>,
    },
    /// Guessed over `base`'s run at the first cut line past `from`.
    Guessed { base: RunEntry, from: Position, recorder: OpenRunPiece },
}

/// What a worker read of a piece, whose range ends at `limit`.
struct Read {
    limit: u64,
    pieces: Folds,
}

/// What a piece read is to its run: what it recorded, `None` where its thread
/// panicked and took it, and what it answered or its failure.
enum Folds {
    /// Entered exactly, recorded apart.
    Exact(Option<OpenRunPiece>, Result<PieceEnd>),
    /// Read by the leader alone, recorded into the run's own.
    Alone(Option<Box<Alone>>, Result<PieceEnd>),
    /// Guessed, from the cut line at the offset.
    Guessed(u64, Box<RunEntry>, Option<OpenRunPiece>, Result<PieceEnd>),
    /// Empty, no cut line starting in its range: the piece before reads on to
    /// the next cut line.
    Empty,
    /// Its cut line not found, the read failing.
    Unfound(Error),
}

impl<'a> Statements<'a> {
    fn of(region: RunRegion<'a>, arrangement: &Arrangement) -> Self {
        let RunRegion { start, entry, run, opening, thread, .. } = region;
        Self {
            thread,
            opening,
            data: run.data().clone(),
            run: Some((run, RunFold::default())),
            exact: entry,
            at: (start.offset, start.line),
            exit: None,
            base: None,
            whole: matches!(arrangement.advice.partition_read(), PartitionRead::Whole { .. }),
            decoded: arrangement.advice.decoded().cloned(),
            ended: None,
        }
    }

    /// What a read past the piece of `range`'s own is drawn for by.
    fn past(&self, range: &Range<u64>) -> Option<PastOwn> {
        self.decoded.clone().map(|decoded| PastOwn { decoded, from: range.end })
    }

    /// The piece of `range` entered exactly where the pieces folded leave the
    /// run, recorded apart where a tuple has opened the run's recorder.
    fn exactly(&mut self, range: Range<u64>) -> Ask<'a> {
        let (entry, (at, line)) = (self.exact.clone(), self.at);
        let at = (self.data.at(at), line);
        let (run, _) = self.run.as_ref().expect("the run's, no piece read alone being out");
        let (past, entered) = match run.piece(line) {
            Some(recorder) => (self.past(&range), Entered::Exactly { entry, at, recorder }),
            None => {
                let (run, mut fold) = self.run.take().expect("held just now");
                fold.enter(line);
                let read = Box::new(Alone { run, fold, opening: Arc::clone(&self.opening) });
                (None, Entered::Alone { entry, at, read, thread: self.thread })
            }
        };
        Ask { range, whole: self.whole, past, entered }
    }

    /// **Fold `end`, the next piece's answers in file order**, its fold entered
    /// on its line and `recorder` what recorded it apart: that absorbed into the
    /// run's first, so a refusal a statement of the piece raised fails the pass
    /// ahead of the piece's own failure, which lies past every statement it
    /// ended; then the statement its run's end closes, then its answers.
    fn folded(
        &mut self,
        limit: u64,
        recorder: Option<OpenRunPiece>,
        end: Result<PieceEnd>,
    ) -> Result<On<Ask<'a>>> {
        let (run, fold) = self.run.as_mut().expect("the run's, its piece folded");
        if let Some(recorder) = recorder {
            run.absorb(recorder, fold)?;
        }
        let end = end?;
        if let Some(ended) = &end.end {
            let unclosed = ended.unclosed.map(|unclosed| fold.statement_end(unclosed));
            fold.piece(&end);
            let ended = fold.end(ended, unclosed);
            let at = ended.end_offset;
            self.ended = Some(Box::new(ended));
            return Ok(On::Ended(at));
        }
        fold.piece(&end);
        let exit = end.exit.expect("an exit where the run goes on");
        (self.exact, self.at) = (exit.exact().clone(), (exit.at(), exit.line()));
        if run.records_pieces() && self.exact.guesses() {
            self.base = Some(self.exact.clone());
        }
        self.exit = Some(Box::new(exit));
        Ok(On::To(limit))
    }
}

/// What a worker's thread is named in a panicking job's error.
const PIECE_READER: &str = "an `INSERT` run piece's reader";

impl<'a> Pieces<'a> for Statements<'a> {
    const SHAPE: Shape = Shape::Run;
    type Ask = Ask<'a>;
    type Read = Read;

    /// Where its pieces' reads hold the parcel they are in, which a source
    /// declining the read on their threads has nothing held for ("D343").
    ///
    /// Deficiency register: `deficiency: KD270` — over such a source, a fetched
    /// compressed dump's, a parcel is dropped by use alone, so one a piece is in
    /// the middle of goes wherever the other readers decode enough between two of
    /// its chunks. Its next chunk decodes it again out of a window fetched again
    /// (`FetchedCompressedSource::parcel`), and in a pallet of several parcels from
    /// the pallet's start, or a decoder standing behind it, each window on the way
    /// fetched too. **(b) owned by P51**, slice 51.11.
    fn tells(source: &OwnedSource) -> bool {
        source.blocking_read().is_some()
    }

    fn next_at(&self, at: u64, out: usize) -> Option<u64> {
        match out {
            // The last piece may have read past what was cut after it.
            0 => Some(at.max(self.at.0)),
            _ => self.base.as_ref().map(|_| at),
        }
    }

    fn cut(&mut self, range: Range<u64>, out: usize) -> Ask<'a> {
        if out == 0 {
            return self.exactly(range);
        }
        let base = self.base.clone().expect("cut beside another once it can be guessed");
        let (run, _) = self.run.as_ref().expect("the run's, no piece read alone being out");
        let recorder = run.piece(FileLine::FIRST).expect("an opened run");
        let from = self.data.at(range.start);
        let (past, entered) = (self.past(&range), Entered::Guessed { base, from, recorder });
        Ask { range, whole: self.whole, past, entered }
    }

    async fn read(ctx: ReadContext<'a>, ask: Ask<'a>, own: OwnRead) -> Read {
        let Ask { range, whole, past, entered } = ask;
        let limit = range.end;
        // Standing before its first read, so one asked to park has decoded nothing.
        let mut holder = ctx.ledger.holder();
        let at = match &entered {
            Entered::Exactly { at: (at, _), .. } | Entered::Alone { at: (at, _), .. } => at,
            Entered::Guessed { from, .. } => from,
        };
        if holder.stand(at.clone()) {
            holder.park(ctx.source, 0).await;
        }
        let drawn = (holder, past);
        // The first cut line past its range's last byte ends it, and is what
        // the piece after it is entered at.
        let to = limit + 1;
        let own_reads = |piece: ChunkedRunPiece| match whole {
            true => piece.own_reads_to(limit),
            false => piece,
        };
        let thread = || ReaderThread::holding(ctx.source, PIECE_READER);
        let pieces = match entered {
            Entered::Exactly { entry, at, recorder } => {
                let piece = ChunkedRunPiece::cut(&entry, at, to, ctx.extent, ctx.options);
                let (recorder, end) =
                    read_piece(&thread(), own_reads(piece), recorder, drawn, own).await;
                Folds::Exact(recorder, end)
            }
            Entered::Alone { entry, at, read, thread } => {
                let piece = ChunkedRunPiece::cut(&entry, at, to, ctx.extent, ctx.options);
                let (read, end) = read_piece(thread, own_reads(piece), read, drawn, own).await;
                Folds::Alone(read, end)
            }
            Entered::Guessed { base, from, recorder } => {
                let (from, thread) = (from.at(from.offset() + 1), thread());
                let reader = (&thread, ctx.extent);
                match ChunkedRunPiece::at_cut(&base, (from, to), to, reader, ctx.options).await {
                    Err(failure) => Folds::Unfound(failure),
                    Ok(None) => Folds::Empty,
                    Ok(Some((guess, piece))) => {
                        let cut = piece.at();
                        let (recorder, end) =
                            read_piece(&thread, own_reads(piece), recorder, drawn, own).await;
                        Folds::Guessed(cut, Box::new(guess), recorder, end)
                    }
                }
            }
        };
        Read { limit, pieces }
    }

    fn fold(&mut self, Read { limit, pieces }: Read) -> Result<On<Ask<'a>>> {
        let (entered, recorder, end) = match pieces {
            Folds::Empty => return Ok(On::To(limit)),
            Folds::Unfound(failure) => return Err(failure),
            Folds::Alone(read, end) => {
                if let Some(read) = read {
                    self.run = Some((read.run, read.fold));
                }
                // It recorded into the run's own, in file order.
                return self.folded(limit, None, Ok(end?));
            }
            Folds::Exact(recorder, end) => (self.at.1, recorder, end),
            Folds::Guessed(cut, guess, recorder, end) => {
                // The piece before stops at the first cut line past its range,
                // which is where this one's search lands ("D196").
                debug_assert_eq!(self.at.0, cut, "a piece exits at the next one's cut line");
                let settled = self.exit.as_ref().is_some_and(|exit| exit.settles(&guess));
                if self.at.0 != cut || !settled {
                    // Refuted: what it read and met is not the run's.
                    //
                    // Deficiency register: `deficiency: KD269` — read again, it takes
                    // the reader the latest piece out freed, and that piece's decode
                    // ("D348"), alone past the room with no reader later in the file,
                    // is admitted beside every reader's ("D163"). **(c) unowned**.
                    let from = self.at.0.min(limit);
                    return Ok(On::Again(self.exactly(from..limit)));
                }
                (FileLine::FIRST, recorder, end)
            }
        };
        let (_, fold) = self.run.as_mut().expect("the run's, its piece folded");
        fold.enter(entered);
        self.folded(limit, recorder, end)
    }
}

/// **What records a run's piece**, carried to its thread and back with each
/// chunk.
pub(super) trait Records: Send + 'static {
    /// The tuples and statement ends of `chunk`, handed on as `piece` answers
    /// them.
    fn chunk(&mut self, piece: &mut ChunkedRunPiece, chunk: RunChunk) -> Result<()>;
}

impl Records for OpenRunPiece {
    fn chunk(&mut self, piece: &mut ChunkedRunPiece, chunk: RunChunk) -> Result<()> {
        let mut events = piece.events(chunk);
        while let Some(event) = events.next_event()? {
            match event {
                Event::RunTuple(tuple) => {
                    if let Some(row) = events.run_row() {
                        self.tuple(&tuple, row);
                    }
                }
                Event::RunStatementEnd(end) => self.statement_end(&end),
                other => unreachable!("a run's piece hands out {other:?}"),
            }
        }
        Ok(())
    }
}

/// **What a piece the leader reads alone records into**: the run's recorder,
/// the fold of its pieces' answers, entered on the piece's line, and what opens
/// its block — its tuples and statement ends folded and recorded as the run's
/// serial read records them, its recorder opened at its first tuple written,
/// which says whether its rows are written from there ("D193").
pub(super) struct Alone {
    pub(super) run: OpenRun,
    pub(super) fold: RunFold,
    pub(super) opening: Opening,
}

impl Records for Box<Alone> {
    fn chunk(&mut self, piece: &mut ChunkedRunPiece, chunk: RunChunk) -> Result<()> {
        let Alone { run, fold, opening } = &mut **self;
        let mut events = piece.events(chunk);
        while let Some(event) = events.next_event()? {
            match event {
                Event::RunTuple(tuple) => {
                    let tuple = fold.tuple(tuple);
                    let Some(row) = events.run_row() else { continue };
                    let reads = run.tuple(&tuple, row, || events.run_columns(), &**opening);
                    if let Some(reads) = reads {
                        events.write_run_rows(reads);
                    }
                }
                Event::RunStatementEnd(end) => run.statement_end(&fold.statement_end(end))?,
                other => unreachable!("a run's piece hands out {other:?}"),
            }
        }
        Ok(())
    }
}

/// **Read `piece` to its end into `records`**, a chunk at a time, each read
/// and scanned and recorded on `thread`, the piece's own or the leader's, its
/// scan reading and drawing for the next and scanning on where that draw waits
/// on nothing ([`scan_on`]), a draw on the run's ledger that waits awaited here
/// (`docs/design/decisions.md`, "D52", "D281"): what recorded it, and what it
/// answers or its failure.
///
/// **What recorded it is handed back beside its failure**, a refusal an earlier
/// statement of it met being what the serial read raises.
///
/// `own` is told once its reads come to the end of its own, its thread letting
/// go of the parcel it holds before the read that waits on its neighbour's. Past
/// there a read that would decode a parcel is drawn for by `past` first, as a
/// `COPY` piece's is ("D348"), `holder` drawing for its reader.
pub(super) async fn read_piece<R: Records>(
    thread: &ReaderThread<'_>,
    piece: ChunkedRunPiece,
    mut records: R,
    (mut holder, past): (Holder, Option<PastOwn>),
    mut own: OwnRead,
) -> (Option<R>, Result<PieceEnd>) {
    let mut piece = Box::new(piece);
    while !piece.done() {
        if own.untold() && piece.own_read() {
            thread.let_go_of_parcel();
            own.read();
        }
        let drawing = Drawing::held(&mut holder).parking().past_own(past.as_ref());
        let (mut read, chunk) = match piece.read_chunk_on(thread, Some(drawing)).await {
            Ok(read) => read,
            Err(failure) => return (Some(records), Err(failure)),
        };
        let (telling, past) = (own.untold(), past.clone());
        // The piece, what records it and its draws go to its thread with the
        // chunk and come back with its scan.
        let scanned = thread
            .run_reading(move |next| {
                let drawn = (&mut holder, past.as_ref());
                let scanned = scan_on(&mut read, chunk, drawn, next, telling, &mut records);
                (read, records, holder, scanned)
            })
            .await;
        let scanned = match scanned {
            Ok((returned, kept, drawn, scanned)) => {
                (piece, records, holder) = (returned, kept, drawn);
                scanned
            }
            Err(panicked) => return (None, Err(panicked)),
        };
        if let Err(failure) = scanned {
            return (Some(records), Err(failure));
        }
    }
    let end = piece.end().expect("a piece read to its exit or its run's end");
    (Some(records), Ok(end))
}

/// **`chunk` scanned into `records` on the piece's thread, and on into each next
/// chunk whose draw through `holder` waits on nothing**: each read through
/// `read`, its source's read on this thread, where the piece goes on
/// ([`ChunkedRunPiece::read_here`]), and drawn for here
/// ([`ChunkedRunPiece::draw_here`]) — one job until the piece is done, its
/// source declines the read, a draw would wait, park or give up
/// (`docs/design/decisions.md`, "D281"), its own reads end where the leader
/// is `telling` ([`OwnRead`]), or the next, `past` them, is a decode to draw for.
/// What a job ending on a read or a
/// draw leaves, the next [`ChunkedRunPiece::read_chunk_on`] takes up.
fn scan_on(
    piece: &mut Box<ChunkedRunPiece>,
    mut chunk: RunChunk,
    (holder, past): (&mut Holder, Option<&PastOwn>),
    read: Option<&dyn BlockingRead>,
    telling: bool,
    records: &mut impl Records,
) -> Result<()> {
    loop {
        records.chunk(piece, chunk)?;
        if telling && piece.own_read() {
            return Ok(());
        }
        let reading = past.map(|past| piece.reading(past, holder));
        if matches!(reading, Some(Reading::Decodes)) {
            return Ok(());
        }
        ChunkedRunPiece::read_here(piece, read, true);
        match piece.draw_here(Drawing::held(holder).parking()) {
            Some(drawn) => chunk = drawn,
            None => return Ok(()),
        }
    }
}
