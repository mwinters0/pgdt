//! **An `INSERT` run's interior split** (`docs/design/decisions.md`,
//! "D199"): a run the leader is offered at its start, read in pieces cut
//! where its source says it may be, a window of them at a time, each but a
//! window's first guessed from its cut line, settled in file order and folded into the run's record
//! and recorder until one reads the run's end.
//!
//! **A run is offered whole at its `RunStart`**, as a `COPY` block's rows are
//! at its `CopyStart` ([`scan_region`](super::scan_region)), the serial
//! scanner standing at its first line, and the leader reads it from there: a
//! piece at a time on its own loop, recorded as the serial read records it,
//! until a tuple has opened the run's recorder and a statement has kept its
//! layout, then a window of pieces at a time on workers. What one piece
//! answers, and how the pieces fold back into the run's, is `pgdt_dump`'s
//! (`ChunkedRunPiece`, `RunFold`; "D194", "D196", "D198"), and what records
//! them `crate::open`'s (`OpenRun`; "D197").

use std::sync::Arc;

use pgdt_core::{Position, Result};
use pgdt_dump::internal::{
    ChunkedRunPiece, Drawing, PieceEnd, RunChunk, RunEntry, RunExit, RunFold,
};
use pgdt_dump::{Event, RunEnd, RunStart};
use pgdt_io::internal::{ReaderThread, cut};
use pgdt_io::{BlockingRead, Holder};
use pgdt_model::{BlockRecord, FileLine};

use super::width::{Lap, Moment, Shape};
use super::{Arrangement, granting_wait};
use crate::context::ReadContext;
use crate::open::{OpenRun, OpenRunPiece, Opening};

/// One `INSERT` run, as the leader is offered it at its start: where it
/// begins, its read at its first line, what records its rows, how a
/// block is opened under its pass's policy, and the leader's own thread.
pub(crate) struct RunRegion<'a> {
    /// The run's start: its first byte and the line it is on.
    pub start: &'a RunStart,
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
}

/// What the leader made of a run it read.
pub(crate) enum RunScan {
    /// The run ended: its end as the serial scanner states it, and what its
    /// pass recorded of it, as its `RunEnd` arm would have finished it.
    Closed(Box<RunEnd>, Box<BlockRecord>),
    /// The pass's cancellation fired between two windows or pieces: nothing
    /// about the run is known.
    Cancelled,
}

/// **Read the run `region` opens in pieces**, under `arrangement`, and answer
/// its end and record as its serial read does.
///
/// **A refused field fails the pass in file order**, as its statement's
/// piece is folded, and a piece's failure is the run's only where the piece
/// is: one entered at a guess the piece before refutes, or past the piece
/// reading the run's end, read past it, and its read's failure is discarded
/// with it — a failure finding its cut line is the window's, raised before
/// its guess is tested unless a piece before it read the run's end — as a
/// `COPY` piece past the terminator's is (`docs/design/decisions.md`, "D52").
pub(crate) async fn scan_run(
    ctx: &ReadContext<'_>,
    arrangement: &Arrangement,
    region: RunRegion<'_>,
) -> Result<RunScan> {
    granting_wait(ctx, read_run(ctx, arrangement, region)).await
}

/// The window loop of [`scan_run`]: the run read from its first line, a
/// piece at a time until its pieces can be guessed, then a window of pieces
/// at a time, until one reads its end.
///
/// **A window is at most `workers` partitions wide and every piece of it is read
/// before any is settled**, so each is polled while any waits on the ledger
/// (`docs/design/decisions.md`, "D157"); a refuted piece is read again by
/// itself, on a thread of its own, once the window has drained, holding no
/// sibling's draw. **Each window is
/// timed and handed to the run's probe as a lap**, which answers the next
/// one's width (`super::width`); a piece read alone is no window.
async fn read_run(
    ctx: &ReadContext<'_>,
    arrangement: &Arrangement,
    region: RunRegion<'_>,
) -> Result<RunScan> {
    let RunRegion { start, entry, mut run, opening, thread } = region;
    let Arrangement { advice, workers, size } = arrangement;
    let mut fold = RunFold::default();
    let data = run.data().clone();
    let (mut exact, mut at, mut line) = (entry, start.offset, start.line);
    let mut probe = ctx.width.probe(ctx.source, *workers, Shape::Run);
    loop {
        // Once per window or piece read alone, as a `COPY` region checks
        // once per piece (`docs/design/decisions.md`, "D26").
        if ctx.cancel.is_cancelled() {
            return Ok(RunScan::Cancelled);
        }
        debug_assert!(at < *size, "a run going on past the file's end");
        let started = Moment::at(at);
        let width = probe.width();
        let ranges = cut(at..advice.window_end(at, width, *size), advice, width);
        let limit = ranges[0].end;
        // A piece is guessed only once a statement has kept its layout, and
        // recorded apart only once a tuple has opened the run's recorder:
        // until then the run is read a piece at a time and recorded as its
        // serial read (D197).
        let opened = exact.guesses().then(|| run.piece(line)).flatten();
        let Some(first) = opened else {
            fold.enter(line);
            let read = Alone { run, fold, opening: Arc::clone(&opening) };
            let (end, read) =
                read_alone(ctx, thread, read, (&exact, (data.at(at), line)), limit).await?;
            (run, fold) = (read.run, read.fold);
            match folded(&mut run, &mut fold, end, None)? {
                Folded::End(end) => return closed(run, *end, &opening),
                Folded::Exit(exit) => {
                    (exact, at, line) = (exit.exact().clone(), exit.at(), exit.line())
                }
            }
            continue;
        };
        // What the window carried the run forward by, measured as it closes
        // or exits ([`Probe`]): a window read alone above is no window.
        let window_at = at;
        let pieces = ranges.len();
        let mut measure = |through: u64, closes: bool| {
            let bytes = through.saturating_sub(window_at);
            let elapsed = started.elapsed(through);
            probe.lap(Lap { pieces, bytes, elapsed, closes }, 0);
        };
        let mut asks =
            vec![(Ask::Exact { entry: exact.clone(), at: (data.at(at), line), limit }, first)];
        for range in ranges.into_iter().skip(1) {
            let recorder = run.piece(FileLine::FIRST).expect("an opened run");
            let bounds = (data.at(range.start), range.end);
            asks.push((Ask::Guessed { base: exact.clone(), bounds }, recorder));
        }
        // One future per piece, each a read followed by the parse of what it
        // read, on a blocking thread the piece keeps: the fused worker (D52,
        // D281), in file order.
        let dispatched: futures::stream::FuturesOrdered<_> =
            asks.into_iter().map(|(ask, recorder)| read_asked(ctx, ask, recorder)).collect();
        let mut reads = futures::StreamExt::collect::<Vec<_>>(dispatched).await.into_iter();

        // Settled in file order: the window's first was entered exactly.
        let first = reads.next().expect("a window's first piece")?;
        let Read { read, .. } = first.expect("an exactly entered piece reads");
        let (end, recorder) = read?;
        fold.enter(line);
        let mut before = match folded(&mut run, &mut fold, end, Some(recorder))? {
            Folded::End(end) => {
                measure(end.end_offset, true);
                return closed(run, *end, &opening);
            }
            Folded::Exit(exit) => *exit,
        };
        for read in reads {
            // A piece no cut line starts in is empty, the piece before
            // reading on to the next cut line.
            let Some(Read { guess, limit, read }) = read? else { continue };
            let (cut, guess) = guess.expect("a window's later piece is guessed");
            // The piece before stops at the first cut line at or past its
            // limit, which is where this one's search lands (D196).
            if before.at() != cut {
                debug_assert!(
                    false,
                    "a piece exits at {} short of the next one's cut line {cut}",
                    before.at()
                );
                break;
            }
            let (end, recorder, entered) = if before.settles(&guess) {
                let (end, recorder) = read?;
                (end, recorder, FileLine::FIRST)
            } else {
                // Refuted: what it read and met is not the run's.
                drop(read);
                let recorder = run.piece(before.line()).expect("an opened run");
                let (entry, entered) = (before.exact(), (data.at(cut), before.line()));
                let piece = ChunkedRunPiece::cut(entry, entered, limit, ctx.extent, ctx.options);
                let thread = ReaderThread::new(ctx.source, PIECE_READER);
                let (end, recorder) = record_piece(ctx, &thread, piece, recorder).await?;
                (end, recorder, before.line())
            };
            fold.enter(entered);
            before = match folded(&mut run, &mut fold, end, Some(recorder))? {
                Folded::End(end) => {
                    measure(end.end_offset, true);
                    return closed(run, *end, &opening);
                }
                Folded::Exit(exit) => *exit,
            };
        }
        measure(before.at(), false);
        (exact, at, line) = (before.exact().clone(), before.at(), before.line());
    }
}

/// The run closed at `end`, its recorder finished into its record as its
/// `RunEnd` arm finishes it.
fn closed(run: OpenRun, end: RunEnd, opening: &Opening) -> Result<RunScan> {
    let record = run.finish(&end, &**opening)?;
    Ok(RunScan::Closed(Box::new(end), Box::new(record)))
}

/// A piece of a window, as a worker is asked to read it.
enum Ask {
    /// Entered exactly at `entry`, at `at`'s line start on its line, to the
    /// first cut line at or past `limit`.
    Exact { entry: RunEntry, at: (Position, FileLine), limit: u64 },
    /// Guessed over `base`'s run at the first cut line within `bounds`, to
    /// the first at or past their end.
    Guessed { base: RunEntry, bounds: (Position, u64) },
}

/// What a worker read of a piece: the cut line and guess it was entered at,
/// where it was guessed, the limit it read to, and what it answered and
/// recorded, or its failure.
struct Read {
    guess: Option<(u64, RunEntry)>,
    limit: u64,
    read: Result<(PieceEnd, OpenRunPiece)>,
}

/// What a worker's thread is named in a panicking job's error.
const PIECE_READER: &str = "an `INSERT` run piece's reader";

/// One worker: the piece `ask` names, read into `recorder` on a thread of its
/// own, its cut line searched for there too — `None` where it is guessed and
/// no cut line starts in its range, and a failure finding its cut line the
/// window's.
async fn read_asked(
    ctx: &ReadContext<'_>,
    ask: Ask,
    recorder: OpenRunPiece,
) -> Result<Option<Read>> {
    let (extent, read) = (ctx.extent, ctx.options);
    let thread = ReaderThread::new(ctx.source, PIECE_READER);
    match ask {
        Ask::Exact { entry, at, limit } => {
            let piece = ChunkedRunPiece::cut(&entry, at, limit, extent, read);
            let read = record_piece(ctx, &thread, piece, recorder).await;
            Ok(Some(Read { guess: None, limit, read }))
        }
        Ask::Guessed { base, bounds } => {
            let limit = bounds.1;
            let found = ChunkedRunPiece::at_cut(&base, bounds, limit, (&thread, extent), read);
            let Some((guess, piece)) = found.await? else { return Ok(None) };
            let guess = Some((piece.at(), guess));
            let read = record_piece(ctx, &thread, piece, recorder).await;
            Ok(Some(Read { guess, limit, read }))
        }
    }
}

/// **Read `piece` to its end into `recorder`**, a chunk at a time, each read
/// and scanned and recorded on `thread`, the piece's own, its scan reading
/// and drawing for the next and scanning on where that draw waits on nothing
/// ([`scan_on`]), a draw on the run's ledger that waits awaited here
/// (`docs/design/decisions.md`, "D52", "D281"): what it answers and what it
/// recorded.
pub(super) async fn record_piece(
    ctx: &ReadContext<'_>,
    thread: &ReaderThread<'_>,
    piece: ChunkedRunPiece,
    recorder: OpenRunPiece,
) -> Result<(PieceEnd, OpenRunPiece)> {
    let (mut piece, mut recorder) = (Box::new(piece), recorder);
    let mut holder = ctx.ledger.holder();
    while !piece.done() {
        let drawing = Drawing::held(&mut holder).parking();
        let (mut read, chunk) = piece.read_chunk_on(thread, Some(drawing)).await?;
        // The piece, its recorder and its draws go to its thread with the
        // chunk and come back with its scan.
        let (returned, kept, drawn, scanned) = thread
            .run_reading(move |next| {
                let scanned = scan_on(&mut read, chunk, &mut holder, next, |piece, chunk| {
                    record_chunk(piece, chunk, &mut recorder)
                });
                (read, recorder, holder, scanned)
            })
            .await?;
        (piece, recorder, holder) = (returned, kept, drawn);
        // deficiency: KD265 — a line past the bound, a failed read or a scan
        // error drops the recorder here, and with it the refusal an earlier
        // statement of the piece raised, which the serial read raises first.
        // The fix is the piece answering its recorder beside its failure, and
        // `folded` absorbing it before raising that. **(b) owned by P51**.
        scanned?;
    }
    let end = piece.end().expect("a piece read to its exit or its run's end");
    Ok((end, recorder))
}

/// **`chunk` scanned by `scan` on the piece's thread, and on into each next
/// chunk whose draw through `holder` waits on nothing**: each read through
/// `read`, its source's read on this thread, where the piece goes on
/// ([`ChunkedRunPiece::read_here`]), and drawn for here
/// ([`ChunkedRunPiece::draw_here`]) — one job until the piece is done, its
/// source declines the read, or a draw would wait, park or give up
/// (`docs/design/decisions.md`, "D281"). What a job ending on a read or a
/// draw leaves, the next [`ChunkedRunPiece::read_chunk_on`] takes up.
fn scan_on(
    piece: &mut Box<ChunkedRunPiece>,
    mut chunk: RunChunk,
    holder: &mut Holder,
    read: Option<&dyn BlockingRead>,
    mut scan: impl FnMut(&mut ChunkedRunPiece, RunChunk) -> Result<()>,
) -> Result<()> {
    loop {
        scan(piece, chunk)?;
        ChunkedRunPiece::read_here(piece, read, true);
        match piece.draw_here(Drawing::held(holder).parking()) {
            Some(drawn) => chunk = drawn,
            None => return Ok(()),
        }
    }
}

/// `chunk`'s tuples and statement ends, handed to `recorder` as the piece
/// answers them.
fn record_chunk(
    piece: &mut ChunkedRunPiece,
    chunk: RunChunk,
    recorder: &mut OpenRunPiece,
) -> Result<()> {
    let mut events = piece.events(chunk);
    while let Some(event) = events.next_event()? {
        match event {
            Event::RunTuple(tuple) => {
                if let Some(row) = events.run_row() {
                    recorder.tuple(&tuple, row);
                }
            }
            Event::RunStatementEnd(end) => recorder.statement_end(&end),
            other => unreachable!("a run's piece hands out {other:?}"),
        }
    }
    Ok(())
}

/// **The piece entered exactly at `entry`, at `at`, read by the leader
/// alone to the first cut line at or past `limit`**, each chunk read and
/// scanned on `thread`, the serial loop's, as [`record_piece`] reads its
/// piece (`docs/design/decisions.md`, "D281"), its tuples and statement ends
/// folded and recorded as the run's serial read records them — its recorder
/// opened at its first tuple written, which says whether its rows are
/// written from there ("D193") — `read`'s fold entered on its line: what it
/// answers, and `read` back.
pub(super) async fn read_alone(
    ctx: &ReadContext<'_>,
    thread: &ReaderThread<'_>,
    read: Alone,
    (entry, at): (&RunEntry, (Position, FileLine)),
    limit: u64,
) -> Result<(PieceEnd, Alone)> {
    let mut piece = Box::new(ChunkedRunPiece::cut(entry, at, limit, ctx.extent, ctx.options));
    let mut read = Box::new(read);
    let mut holder = ctx.ledger.holder();
    while !piece.done() {
        let drawing = Drawing::held(&mut holder).parking();
        let (mut chunked, chunk) = piece.read_chunk_on(thread, Some(drawing)).await?;
        // The piece, what records it and its draws go to the thread with the
        // chunk and come back with its scan.
        let (returned, kept, drawn, scanned) = thread
            .run_reading(move |next| {
                let scanned = scan_on(&mut chunked, chunk, &mut holder, next, |piece, chunk| {
                    read.chunk(piece, chunk)
                });
                (chunked, read, holder, scanned)
            })
            .await?;
        (piece, read, holder) = (returned, kept, drawn);
        scanned?;
    }
    Ok((piece.end().expect("a piece read to its exit or its run's end"), *read))
}

/// **What the leader's piece read alone records into**, carried to its
/// thread and back with each chunk: the run's recorder, the fold of its
/// pieces' answers, and what opens its block.
pub(super) struct Alone {
    pub(super) run: OpenRun,
    pub(super) fold: RunFold,
    pub(super) opening: Opening,
}

impl Alone {
    /// `chunk`'s tuples and statement ends, folded and recorded.
    fn chunk(&mut self, piece: &mut ChunkedRunPiece, chunk: RunChunk) -> Result<()> {
        let Self { run, fold, opening } = self;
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

/// Where a piece folded left its run.
enum Folded {
    /// It exited where the next piece is entered.
    Exit(Box<RunExit>),
    /// The run ended in it, as its serial read states its end.
    End(Box<RunEnd>),
}

/// **Fold `end`, the next piece's answers in file order**, `fold` entered on
/// its line: its recorder absorbed into the run's first, where it recorded
/// apart — a refusal a statement of it raised failing the pass here — then
/// the statement its run's end closes, then its answers.
fn folded(
    run: &mut OpenRun,
    fold: &mut RunFold,
    end: PieceEnd,
    recorder: Option<OpenRunPiece>,
) -> Result<Folded> {
    if let Some(recorder) = recorder {
        run.absorb(recorder, fold)?;
    }
    if let Some(ended) = &end.end {
        let unclosed = ended.unclosed.map(|unclosed| fold.statement_end(unclosed));
        fold.piece(&end);
        return Ok(Folded::End(Box::new(fold.end(ended, unclosed))));
    }
    fold.piece(&end);
    Ok(Folded::Exit(Box::new(end.exit.expect("an exit where the run goes on"))))
}
