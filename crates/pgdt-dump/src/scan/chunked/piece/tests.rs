//! A run's pieces read a chunk at a time from a source, each held to the
//! piece read out of one buffer — its tuples, rows, statement ends and
//! answers, and a guessed piece's cut line — and, folded, to the run's
//! serial read; what such a piece draws on its run's ledger; and the line
//! bound its exact entry is held to.

use std::future::Future;
use std::num::NonZeroU64;
use std::task::{Context, Poll, Waker};

use super::*;
use crate::scan::chunked::tests::InMemory;
use crate::scan::piece::tests::{
    Buffer, CUT_READS, Out, Pieces, RUN, Raw, Read, Serial, Settled, byte_cuts, cut_pieces,
    insert_dumps, row_text, serial_runs,
};
use crate::scan::{
    Excess, RUN_CHECKPOINT_SPACING, RUN_ROW_FACTOR, RunEnd, RunFold, RunPiece, held_charge,
    with_line_bound,
};
use pgdt_core::{Error, LineOf, Position};
use pgdt_fixtures::per_fixture_sync;
use pgdt_io::{Allowance, Arrangement, ArrangementRequest, Holder, Ledger, OwnedSource};
use std::sync::Arc;

/// `future`, which an in-memory source and a ledger with room answer at
/// once, run to its end.
fn ready<T>(future: impl Future<Output = T>) -> T {
    let mut cx = Context::from_waker(Waker::noop());
    match std::pin::pin!(future).poll(&mut cx) {
        Poll::Ready(answer) => answer,
        Poll::Pending => panic!("an in-memory read waits for nothing"),
    }
}

/// **`future` run to its end on the calling thread's runtime**, where a
/// piece's reader starts the thread it keeps
/// ([`ChunkedRunPiece::read_chunk_on`]): one a test thread, so a piece's
/// thread outlives the call that started it, and each piece its own.
fn on_runtime<T>(future: impl Future<Output = T>) -> T {
    thread_local! {
        static RUNTIME: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().build().expect("a test's runtime");
    }
    RUNTIME.with(|runtime| runtime.block_on(future))
}

/// `chunk` bytes a read.
fn options(chunk: usize) -> ReadOptions {
    ReadOptions::default().with_chunk_size(chunk)
}

/// **`piece` read a chunk at a time from `source` to its end**, on a thread
/// it keeps ([`ChunkedRunPiece::read_chunk_on`]), its draws on `holder`
/// where it is given one: what it handed out, its answers, and the excess
/// its scanner stood at before each chunk, where it drew one.
async fn read_chunked(
    source: &Arc<InMemory>,
    piece: ChunkedRunPiece,
    mut holder: Option<&mut Holder>,
) -> ((Vec<Raw>, PieceEnd), Vec<Excess>) {
    let source = OwnedSource::ownerless(Arc::clone(source));
    let thread = ReaderThread::new(&source, "a test's run piece");
    let (mut piece, mut raws, mut drawn) = (Box::new(piece), Vec::new(), Vec::new());
    while !piece.done() {
        assert!(!piece.chunked.at_end(), "a piece ends before its source does");
        drawn.extend(piece.chunked.scanner.run_drawn());
        let drawing = holder.as_deref_mut().map(Drawing::held);
        let (read, chunk) = piece.read_chunk_on(&thread, drawing).await.unwrap();
        piece = read;
        let mut events = piece.events(chunk);
        while let Some(event) = events.next_event().unwrap() {
            raws.push(match event {
                Event::RunTuple(tuple) => Raw::Tuple(tuple, row_text(events.run_row())),
                Event::RunStatementEnd(end) => Raw::End(end),
                other => panic!("a piece's {other:?}"),
            });
        }
    }
    ((raws, (*piece).end().expect("a piece read to its end")), drawn)
}

/// **A run's pieces read a chunk at a time**, each held to the same piece
/// read out of `text` whole: what it hands out and what it answers, and a
/// guessed piece's cut line, found across reads — drawing on `ledger` where
/// one is given, the excesses its pieces drew kept.
struct Chunked<'t> {
    text: &'t [u8],
    source: Arc<InMemory>,
    read: ReadOptions,
    ledger: Option<Ledger>,
    drawn: Vec<Excess>,
    /// Whether its file's end is not known, as a stream's still being indexed is
    /// not, each piece's own reads then ending where its range does.
    open: bool,
}

impl<'t> Chunked<'t> {
    fn new(text: &'t [u8], chunk: usize, ledger: Option<Ledger>) -> Self {
        let source = Arc::new(InMemory::of(text));
        Self { text, source, read: options(chunk), ledger, drawn: Vec::new(), open: false }
    }

    fn extent(&self) -> Extent {
        match self.open {
            true => Extent::Open { at_least: 0 },
            false => Extent::Exact(self.text.len() as u64),
        }
    }

    /// `piece`, whose range ends before `limit`, its last byte the line's that
    /// ends it.
    fn owning(&self, piece: ChunkedRunPiece, limit: u64) -> ChunkedRunPiece {
        if self.open { piece.own_reads_to(limit - 1) } else { piece }
    }

    /// `piece` read to its end and held to `buffered`, the same piece's
    /// read out of one buffer.
    fn held(
        &mut self,
        piece: ChunkedRunPiece,
        buffered: (Vec<Raw>, PieceEnd),
    ) -> (Vec<Raw>, PieceEnd) {
        let at = piece.at();
        let mut holder = self.ledger.as_ref().map(Ledger::holder);
        let (read, drawn) = on_runtime(read_chunked(&self.source, piece, holder.as_mut()));
        self.drawn.extend(drawn);
        let chunk = self.read.chunk();
        assert_eq!(read.0, buffered.0, "chunk {chunk}: the piece at {at}");
        let draws = self.ledger.is_some();
        let (chunked, whole) = (answers(&read.1, draws), answers(&buffered.1, draws));
        assert_eq!(chunked, whole, "chunk {chunk}: the piece at {at}");
        read
    }
}

/// **What a piece answers, as text**: all of it, or, for a piece that drew
/// and so stopped at a tuple and read it again, all but its exact exit's
/// reader, whose scratch that re-read leaves otherwise.
fn answers(end: &PieceEnd, draws: bool) -> String {
    if !draws {
        return format!("{end:?}");
    }
    let exit = end.exit.as_ref().map(|exit| {
        let place = exit.place().map(|place| format!("{place:?}"));
        (exit.at(), exit.line(), place, exit.exact().held_from())
    });
    let end = PieceEnd { exit: None, ..end.clone() };
    format!("{end:?} {exit:?}")
}

/// A line's start in the file, as a piece is told where it is entered.
fn in_file((at, line): (u64, FileLine)) -> (Position, FileLine) {
    (Position::in_file(at), line)
}

impl Pieces for Chunked<'_> {
    fn read(&mut self, entry: &RunEntry, at: (u64, FileLine), limit: u64) -> (Vec<Raw>, PieceEnd) {
        let piece = ChunkedRunPiece::cut(entry, in_file(at), limit, self.extent(), self.read);
        let buffered = Buffer(self.text).read(entry, at, limit);
        self.held(self.owning(piece, limit), buffered)
    }

    fn guessed(
        &mut self,
        base: &RunEntry,
        (from, to): (u64, u64),
        limit: u64,
    ) -> Option<(u64, RunEntry, (Vec<Raw>, PieceEnd))> {
        let source = OwnedSource::ownerless(Arc::clone(&self.source));
        let thread = ReaderThread::new(&source, "a test's run piece");
        let found = (&thread, self.extent());
        let read = || self.source.read.load(std::sync::atomic::Ordering::SeqCst) as u64;
        let before = read();
        let found = ready(ChunkedRunPiece::at_cut(
            base,
            (Position::in_file(from), to),
            limit,
            found,
            self.read,
        ))
        .unwrap();
        // From the byte before, which ends the line before it, to the last
        // before `to`, unless a line begins too near `to` to be told without more.
        let near = (to - base.cut_head() as u64).max(from) as usize - 1..to as usize - 1;
        let within =
            found.is_some() || self.text[near].contains(&b'\n') || read() - before <= to - from;
        assert!(within, "an empty piece from {from} to {to} read past its own bytes");
        let buffered = Buffer(self.text).guessed(base, (from, to), limit);
        let chunk = self.read.chunk();
        match (found, buffered) {
            (None, None) => None,
            (Some((guess, piece)), Some((cut, _, buffered))) => {
                assert_eq!(piece.at(), cut, "chunk {chunk}: the cut line from {from}");
                Some((cut, guess, self.held(self.owning(piece, limit), buffered)))
            }
            (found, buffered) => panic!(
                "chunk {chunk}: from {from} to {to}, {:?} read a chunk at a time, {:?} whole",
                found.map(|(_, piece)| piece.at()),
                buffered.map(|(cut, ..)| cut)
            ),
        }
    }
}

/// **Each run of `text` cut anywhere reads a chunk at a time as out of one
/// buffer**, under each of [`CUT_READS`], at each of `chunks` bytes a read,
/// its pieces' strides among `strides` where given, its file's end not known
/// where `open`: the cuts it held.
fn hold_chunked_runs(
    shown: &str,
    text: &[u8],
    (chunks, open): (&[usize], bool),
    strides: Option<&[u64]>,
    met: &mut Settled,
) -> usize {
    let mut held = 0;
    for (read, read_strides, windows) in CUT_READS {
        for serial in serial_runs(text, read) {
            for &stride in strides.unwrap_or(read_strides) {
                let cuts = byte_cuts(&serial, stride);
                for (&chunk, &window) in chunks.iter().zip(windows.iter().cycle()) {
                    let mut chunked = Chunked { open, ..Chunked::new(text, chunk, None) };
                    let (outs, end) = cut_pieces(&mut chunked, &serial, &cuts, window, met);
                    let at = format!(
                        "{shown}: {} every {stride} bytes, {chunk} a read, open: {open}, {read:?}",
                        serial.start.offset
                    );
                    assert_eq!(outs, serial.outs, "{at}");
                    assert_eq!(end, serial.end, "{at}");
                    held += cuts.len();
                }
            }
        }
    }
    held
}

/// **A hand-written run cut anywhere reads a chunk at a time as out of one
/// buffer**, under either setting, a read as short as a byte: a cut line's
/// head and a literal's lines across reads, guesses settled and refuted,
/// and pieces that are empty; where the file ends known, and not.
#[test]
fn a_hand_written_run_cut_anywhere_reads_a_chunk_at_a_time_as_whole() {
    for setting in ["", "SET standard_conforming_strings = off;\n"] {
        let text = format!("{setting}{RUN}-- end\n");
        for open in [false, true] {
            let (mut met, chunks) = (Settled::default(), [1, 3, 16, 4096]);
            let held = hold_chunked_runs("RUN", text.as_bytes(), (&chunks, open), None, &mut met);
            assert!(held > 0);
            assert!(met.settled > 0 && met.refuted > 0 && met.empty > 0, "{setting}: {met:?}");
        }
    }
}

/// **Every fixture run cut anywhere reads a chunk at a time as out of one
/// buffer**, cut every 251 and 4099 bytes, at reads of 64 bytes, which hold
/// a fixture's long values and statements past their chunk, and of 4 KiB.
#[test]
fn every_fixture_run_cut_anywhere_reads_a_chunk_at_a_time_as_whole() {
    let checked = per_fixture_sync(insert_dumps(), |dump| {
        let (text, mut met) = (std::fs::read(&dump).unwrap(), Settled::default());
        let shown = dump.display().to_string();
        let held =
            hold_chunked_runs(&shown, &text, (&[64, 4096], false), Some(&[251, 4099]), &mut met);
        (held, met)
    });
    let (held, met) = Settled::summed(checked);
    assert!(held > 1_000, "{held} cuts");
    assert!(met.settled > met.refuted, "{met:?}");
}

/// A run whose second tuple holds a literal over three lines, the first two
/// 100 bytes long, a statement after it.
fn held_run() -> String {
    let (a, b) = ("a".repeat(100), "b".repeat(100));
    format!(
        "SET x = 1;\nINSERT INTO public.t VALUES (1, 'x'), (2, '{a}\n{b}\nc');\n\
         INSERT INTO public.t VALUES (3, 'd');\n-- end\n"
    )
}

/// **A piece entered exactly inside a tuple held past its chunk draws for
/// what its entry holds before it reads it back**, as its run's serial read
/// draws for that unit — beside it its row and its line's rows — waiting,
/// having read nothing, while an earlier line holds the room; then reads it
/// back a chunk at a time, and hands out what the same piece out of one
/// buffer does (`docs/design/decisions.md`, "D198").
#[tokio::test]
async fn an_exact_entry_s_held_bytes_are_drawn_for_before_they_are_read_back() {
    let text = held_run();
    let read = Read { spacing: RUN_CHECKPOINT_SPACING, writes: true };
    let serial: Serial = serial_runs(text.as_bytes(), read).pop().unwrap();
    let chunk = 32;
    // The piece before is cut inside the literal, so its exit holds the
    // tuple from its `(`, 106 bytes behind where the next is entered.
    let limit = text.find(&"b".repeat(100)).unwrap() as u64;
    let before = RunPiece::new(&serial.entry, serial.start.offset, serial.start.line, limit);
    let (_, end) = crate::scan::piece::tests::read_piece(text.as_bytes(), before);
    let exit = end.exit.unwrap();
    let (entry, at) = (exit.exact().clone(), (exit.at(), exit.line()));
    let held = exit.exact().held_from().unwrap();
    assert_eq!(held, text.find("(2").unwrap() as u64);
    let behind = at.0 - held;
    assert!(behind > chunk as u64, "{behind} bytes held past a {chunk}-byte chunk");

    // A ledger whose room an earlier line holds all of.
    let request = ArrangementRequest::recommended(1, None);
    let ledger =
        Arrangement::resolve(&Allowance::Stated(1 << 30), request).unwrap().ledger().clone();
    let (mut earlier, mut reader) = (ledger.holder(), ledger.holder());
    let room = ledger.capacity().unwrap();
    assert_eq!(
        ready(earlier.draw(Position::in_file(0), NonZeroU64::new(room).expect("a nonzero charge"))),
        pgdt_io::Admission::Held
    );

    let source = Arc::new(InMemory::of(text.as_bytes()));
    let extent = Extent::Exact(text.len() as u64);
    let piece =
        Box::new(ChunkedRunPiece::cut(&entry, in_file(at), u64::MAX, extent, options(chunk)));
    let owned = OwnedSource::ownerless(Arc::clone(&source));
    let thread = ReaderThread::new(&owned, "a test's run piece");
    let mut cx = Context::from_waker(Waker::noop());
    let reads = || source.read.load(std::sync::atomic::Ordering::SeqCst);
    {
        let drawing = Some(Drawing::held(&mut reader));
        let mut next = std::pin::pin!(piece.read_chunk_on(&thread, drawing));
        assert!(next.as_mut().poll(&mut cx).is_pending(), "it waits behind the earlier line");
        assert_eq!(reads(), 0, "nothing read back before its draw is admitted");
        earlier.release();
        // Admitted, it reads its chunk on its thread.
        let read = next.as_mut().await;
        assert!(read.is_ok(), "{read:?}");
    }
    // Read back a chunk at a time, then its first chunk from where it was
    // entered; drawn as the unit joined by that chunk, which holds no LF,
    // with its row, past its line's rows.
    assert_eq!(reads(), behind as usize + chunk);
    let unit = behind + chunk as u64;
    assert_eq!(ledger.drawn(), held_charge(unit, true, |bytes| bytes));
    assert_eq!(held_charge(unit, true, |bytes| bytes), (1 + RUN_ROW_FACTOR) * unit);
    drop(reader);

    // What it hands out, drawing, is what the piece out of one buffer does.
    let source = Arc::new(InMemory::of(text.as_bytes()));
    let ledger = Ledger::unlimited();
    let mut holder = ledger.holder();
    let piece = ChunkedRunPiece::cut(&entry, in_file(at), u64::MAX, extent, options(chunk));
    let ((raws, end), _) = read_chunked(&source, piece, Some(&mut holder)).await;
    let (whole, whole_end) = crate::scan::piece::tests::read_piece(
        text.as_bytes(),
        RunPiece::cut(&entry, at.0, at.1, u64::MAX),
    );
    assert_eq!(raws, whole);
    assert_eq!(format!("{end:?}"), format!("{whole_end:?}"));
}

/// A run of tuples whose rows pass twice them — `X''` strings, a bare number
/// with an exponent — among others, over lines and several a line.
fn excess_run() -> String {
    let hex = "F".repeat(40);
    format!(
        "SET x = 1;\n\
         INSERT INTO public.a VALUES (1, 'x'), (2, X'{hex}'), (3, 'y');\n\
         INSERT INTO public.a VALUES (4, 1e40);\n\
         INSERT INTO public.a VALUES (5,\n X'{hex}'), (6, X'F');\n\
         INSERT INTO public.a VALUES\n\t(7, 'z'),\n\t(8, X'{hex}'),\n\t(9, 1e3),\n\t(10, X'{hex}');\n\
         INSERT INTO public.a VALUES (X'{hex}', 'q\nINSERT INTO public.a VALUES (11, ''r'');\ns');\n\
         INSERT INTO public.a VALUES (12, 't');\n\
         -- end\n"
    )
}

/// **A run cut anywhere whose pieces draw on a ledger reads as one drawing
/// none**, at every chunk size: each piece stops at a tuple whose row's
/// excess it draws before it writes the row, as the run's serial read does,
/// and every such tuple is drawn for by the piece that owns it
/// (`docs/design/decisions.md`, "D189").
#[test]
fn a_run_s_pieces_drawing_on_a_ledger_read_as_ones_drawing_none() {
    let text = excess_run();
    let read = Read { spacing: RUN_CHECKPOINT_SPACING, writes: true };
    let serial = serial_runs(text.as_bytes(), read).pop().unwrap();
    // The tuples whose excess a read draws: those `X''` strings of forty
    // digits and `1e40`.
    let hex = format!("X'{}'", "F".repeat(40));
    let mut owed: Vec<u64> = text
        .match_indices(&hex)
        .map(|(at, _)| text[..at].rfind('(').unwrap() as u64)
        .chain([text.find("(4, 1e40)").unwrap() as u64])
        .collect();
    owed.sort_unstable();
    for chunk in [1usize, 7, 16, 64, 4096] {
        for stride in [13u64, 40, 97] {
            let cuts = byte_cuts(&serial, stride);
            let mut chunked = Chunked::new(text.as_bytes(), chunk, Some(Ledger::unlimited()));
            let mut met = Settled::default();
            let (outs, end) = cut_pieces(&mut chunked, &serial, &cuts, 3, &mut met);
            assert_eq!(outs, serial.outs, "chunk {chunk} every {stride}");
            assert_eq!(end, serial.end, "chunk {chunk} every {stride}");
            // A refuted piece read again draws again, so each tuple once a
            // read of the piece owning it.
            let mut drawn: Vec<u64> = chunked.drawn.iter().map(|excess| excess.offset).collect();
            drawn.dedup();
            let mut owned = drawn.clone();
            owned.sort_unstable();
            owned.dedup();
            assert_eq!(owned, owed, "chunk {chunk} every {stride}");
        }
    }
}

/// The line bound a run's pieces are held to below, and the bytes each of
/// their reads asks for.
const BOUND: usize = 64;

/// [`BOUND`]-byte reads, their lines held to [`BOUND`].
fn bounded() -> ReadOptions {
    with_line_bound(options(BOUND), BOUND)
}

/// **`text` read serially a chunk at a time under `read`**: `Ok`, or the
/// refusal that fails it.
fn serial_read(text: &[u8], read: ReadOptions) -> Result<()> {
    let mut chunked = ChunkedScanner::new(Scanner::new(), text.len() as u64, read);
    loop {
        let mut chunk = chunked.next_chunk_of(text)?;
        while chunk.next_event()?.is_some() {}
        if chunked.at_end() {
            return Ok(());
        }
    }
}

/// What a chain of exact pieces read of a run.
struct Chain {
    /// What they handed out and the run's end, or the first refusal.
    read: Result<(Vec<Out>, RunEnd)>,
    /// The most one line held on the ledger, after any chunk.
    drawn: u64,
    /// Each exit: where it was, and the first byte its exact entry holds.
    exits: Vec<(u64, Option<u64>)>,
}

/// **`serial`'s run in `text` read in pieces a chunk at a time under
/// `read`**, each entered exactly where the one before left it and read to
/// the first cut line at or past the next of `cuts` its entry has not
/// passed, drawing on an unlimited ledger, so every piece's failure is the
/// run's.
fn exact_chain(text: &[u8], serial: &Serial, cuts: &[u64], read: ReadOptions) -> Chain {
    let source = Arc::new(InMemory::of(text));
    let extent = Extent::Exact(text.len() as u64);
    let ledger = Ledger::unlimited();
    let mut holder = ledger.holder();
    let (mut fold, mut outs) = (RunFold::default(), Vec::new());
    let (mut drawn, mut exits) = (0, Vec::new());
    let (mut entry, mut at, mut line) =
        (serial.entry.clone(), serial.start.offset, serial.start.line);
    let mut limits = cuts.iter().copied().chain([u64::MAX]);
    loop {
        let limit = limits.find(|&limit| limit > at).expect("the last limit is past every exit");
        fold.enter(line);
        let mut piece =
            Box::new(ChunkedRunPiece::cut(&entry, in_file((at, line)), limit, extent, read));
        let owned = OwnedSource::ownerless(Arc::clone(&source));
        let thread = ReaderThread::new(&owned, "a test's run piece");
        while !piece.done() {
            let got = on_runtime(piece.read_chunk_on(&thread, Some(Drawing::held(&mut holder))));
            drawn = drawn.max(holder.held());
            let chunk = match got {
                Ok((back, chunk)) => {
                    piece = back;
                    chunk
                }
                Err(error) => return Chain { read: Err(error), drawn, exits },
            };
            let mut events = piece.events(chunk);
            loop {
                let out = match events.next_event() {
                    Ok(Some(Event::RunTuple(tuple))) => {
                        Out::Tuple(fold.tuple(tuple), row_text(events.run_row()))
                    }
                    Ok(Some(Event::RunStatementEnd(end))) => Out::End(fold.statement_end(end)),
                    Ok(Some(other)) => panic!("a piece's {other:?}"),
                    Ok(None) => break,
                    Err(error) => return Chain { read: Err(error), drawn, exits },
                };
                outs.push(out);
            }
        }
        let end = piece.end().expect("a piece read to its end");
        if let Some(run_end) = &end.end {
            let unclosed = run_end.unclosed.map(|unclosed| fold.statement_end(unclosed));
            fold.piece(&end);
            return Chain { read: Ok((outs, fold.end(run_end, unclosed))), drawn, exits };
        }
        fold.piece(&end);
        let exit = end.exit.expect("an exit where the run goes on");
        exits.push((exit.at(), exit.exact().held_from()));
        (entry, at, line) = (exit.exact().clone(), exit.at(), exit.line());
    }
}

/// **`text`'s last run read in exact pieces cut every byte and at wider
/// strides answers what its serial read does under [`bounded`]**: its
/// tuples and end where that read takes it, and that read's refusal where
/// it refuses, no line drawn for past the bound — the exits each chain
/// took.
fn hold_bounded(text: &str) -> Vec<(u64, Option<u64>)> {
    let read = Read { spacing: RUN_CHECKPOINT_SPACING, writes: true };
    let serial = serial_runs(text.as_bytes(), read).pop().expect("a run");
    let expected = serial_read(text.as_bytes(), bounded()).map(|()| (&serial.outs, &serial.end));
    let most = held_charge(BOUND as u64, true, |bytes| bytes);
    let mut exits = Vec::new();
    for stride in [1, 3, 7, 16, 40] {
        let chain = exact_chain(text.as_bytes(), &serial, &byte_cuts(&serial, stride), bounded());
        let read = chain.read.as_ref().map(|(outs, end)| (outs, end));
        let at = format!("every {stride} bytes: {text:?}");
        assert_eq!(format!("{read:?}"), format!("{expected:?}"), "{at}");
        assert!((1..=most).contains(&chain.drawn), "{at}: drawn {} of {most}", chain.drawn);
        exits.extend(chain.exits);
    }
    exits
}

/// **A statement's head is held to the bound at a run piece's exact entry
/// as by the run's serial read** (`docs/design/decisions.md`, "D164"):
/// after a statement that kept its layout, as the interior split reads a
/// run in pieces only once one has, a head of blank lines whose statement
/// is the bound long reads, and one a byte longer is refused at its start,
/// wherever the run is cut, no line drawn for past the bound.
#[test]
fn a_statement_s_head_past_the_bound_is_refused_at_a_piece_s_entry() {
    let text = |blank: usize| {
        let head = "INSERT INTO public.t".to_owned() + &"\n".repeat(blank);
        format!(
            "SET x = 1;\nINSERT INTO public.t VALUES (1, 'a');\n{head}VALUES (2, 'b');\n\
             INSERT INTO public.t VALUES (3, 'c');\n-- end\n"
        )
    };
    // The statement from its `INSERT` to the LF ending its `;`.
    let long = |blank: usize| "INSERT INTO public.t".len() + blank + "VALUES (2, 'b');\n".len();
    let fits = BOUND - long(0);
    let start = text(fits).find("INSERT INTO public.t\n").unwrap() as u64;
    for (blank, refused) in [(fits, false), (fits + 1, true)] {
        assert_eq!(long(blank) > BOUND, refused);
        let text = text(blank);
        match serial_read(text.as_bytes(), bounded()) {
            Ok(()) if !refused => {}
            Err(Error::LineTooLong { offset, table: Some(LineOf::Insert(table)), bound })
                if refused
                    && (offset.offset(), table.as_str(), bound) == (start, "public.t", BOUND) => {}
            other => panic!("{blank} blank lines: {other:?}"),
        }
        hold_bounded(&text);
    }
}

/// **A run piece exiting inside a statement's head holds it to the bound
/// as the run's serial read does** (`docs/design/decisions.md`, "D164"):
/// a quoted column name holding a newline before `\t(` makes a cut line
/// inside the head, where a piece cut just inside the statement exits
/// holding the head from its `INSERT`. A head the bound long reads, and one
/// a byte longer is refused at that `INSERT` — by the piece exiting where
/// that line ends the head, which it reads to its LF before it exits, and
/// by the piece entering where the head goes on past it — no line drawn
/// for past the bound.
#[test]
fn a_piece_exiting_inside_a_statement_s_head_holds_it_to_the_bound() {
    for rest in ["", "\nz"] {
        let text = |name: usize| {
            let name = "y".repeat(name);
            format!(
                "SET x = 1;\nINSERT INTO public.t VALUES\n\t(1, 'a');\n\
                 INSERT INTO public.t (\"x\n\t({name}{rest}\") VALUES\n\t(2);\n-- end\n"
            )
        };
        // The head from its `INSERT` to the LF ending its `VALUES`, the line
        // its tuple's `(` opens being a unit of its own.
        let long = |name: usize| {
            "INSERT INTO public.t (\"x\n\t(".len() + name + rest.len() + "\") VALUES\n".len()
        };
        let fits = BOUND - long(0);
        for (name, refused) in [(fits, false), (fits + 1, true)] {
            assert_eq!(long(name) > BOUND, refused);
            let text = text(name);
            let start = text.find("INSERT INTO public.t (").unwrap() as u64;
            let inside = text.find("\t(y").unwrap() as u64;
            let at = format!("a name of {name} then {rest:?}");
            match serial_read(text.as_bytes(), bounded()) {
                Ok(()) if !refused => {}
                Err(Error::LineTooLong { offset, table: Some(LineOf::Insert(table)), bound })
                    if refused
                        && (offset.offset(), table.as_str(), bound)
                            == (start, "public.t", BOUND) => {}
                other => panic!("{at}: {other:?}"),
            }
            let exits = hold_bounded(&text);
            let exited = exits.contains(&(inside, Some(start)));
            assert_eq!(exited, !refused || !rest.is_empty(), "{at}: {exits:?}");
        }
    }
}
