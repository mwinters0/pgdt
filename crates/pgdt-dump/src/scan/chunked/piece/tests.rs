//! A run's pieces read a chunk at a time from a source, each held to the
//! piece read out of one buffer — its tuples, rows, statement ends and
//! answers, and a guessed piece's cut line — and, folded, to the run's
//! serial read; and what such a piece draws on its run's ledger.

use std::future::Future;
use std::task::{Context, Poll, Waker};

use super::*;
use crate::scan::chunked::tests::InMemory;
use crate::scan::piece::tests::{
    Buffer, CUT_READS, Pieces, RUN, Raw, Read, Serial, Settled, byte_cuts, cut_pieces,
    insert_dumps, row_text, serial_runs,
};
use crate::scan::{Excess, RUN_CHECKPOINT_SPACING, RUN_ROW_FACTOR, RunPiece, held_charge};
use pgdt_io::{Allowance, Arrangement, ArrangementRequest, Holder, Ledger};

/// `future`, which an in-memory source and a ledger with room answer at
/// once, run to its end.
fn ready<T>(future: impl Future<Output = T>) -> T {
    let mut cx = Context::from_waker(Waker::noop());
    match std::pin::pin!(future).poll(&mut cx) {
        Poll::Ready(answer) => answer,
        Poll::Pending => panic!("an in-memory read waits for nothing"),
    }
}

/// `chunk` bytes a read.
fn options(chunk: usize) -> ReadOptions {
    ReadOptions::default().with_chunk_size(chunk)
}

/// **`piece` read a chunk at a time from `source` to its end**, its draws on
/// `holder` where it is given one: what it handed out, its answers, and the
/// excess its scanner stood at before each chunk, where it drew one.
async fn read_chunked(
    source: &InMemory,
    mut piece: ChunkedRunPiece,
    mut holder: Option<&mut Holder>,
) -> ((Vec<Raw>, PieceEnd), Vec<Excess>) {
    let (mut raws, mut drawn) = (Vec::new(), Vec::new());
    while !piece.done() {
        assert!(!piece.chunked.at_end(), "a piece ends before its source does");
        drawn.extend(piece.chunked.scanner.run_drawn());
        let drawing = holder.as_deref_mut().map(Drawing::held);
        let mut events = piece.next_chunk(source, drawing).await.unwrap();
        while let Some(event) = events.next_event().unwrap() {
            raws.push(match event {
                Event::RunTuple(tuple) => Raw::Tuple(tuple, row_text(events.run_row())),
                Event::RunStatementEnd(end) => Raw::End(end),
                other => panic!("a piece's {other:?}"),
            });
        }
    }
    ((raws, piece.end().expect("a piece read to its end")), drawn)
}

/// **A run's pieces read a chunk at a time**, each held to the same piece
/// read out of `text` whole: what it hands out and what it answers, and a
/// guessed piece's cut line, found across reads — drawing on `ledger` where
/// one is given, the excesses its pieces drew kept.
struct Chunked<'t> {
    text: &'t [u8],
    source: InMemory,
    read: ReadOptions,
    ledger: Option<Ledger>,
    drawn: Vec<Excess>,
}

impl<'t> Chunked<'t> {
    fn new(text: &'t [u8], chunk: usize, ledger: Option<Ledger>) -> Self {
        let source = InMemory::of(text);
        Self { text, source, read: options(chunk), ledger, drawn: Vec::new() }
    }

    fn extent(&self) -> Extent {
        Extent::Exact(self.text.len() as u64)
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
        let (read, drawn) = ready(read_chunked(&self.source, piece, holder.as_mut()));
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

impl Pieces for Chunked<'_> {
    fn read(&mut self, entry: &RunEntry, at: (u64, FileLine), limit: u64) -> (Vec<Raw>, PieceEnd) {
        let piece = ChunkedRunPiece::cut(entry, at, limit, self.extent(), self.read);
        let buffered = Buffer(self.text).read(entry, at, limit);
        self.held(piece, buffered)
    }

    fn guessed(
        &mut self,
        base: &RunEntry,
        (from, to): (u64, u64),
        limit: u64,
    ) -> Option<(u64, RunEntry, (Vec<Raw>, PieceEnd))> {
        let found: (&dyn ByteRangeSource, _) = (&self.source, self.extent());
        let found =
            ready(ChunkedRunPiece::at_cut(base, (from, to), limit, found, self.read)).unwrap();
        let buffered = Buffer(self.text).guessed(base, (from, to), limit);
        let chunk = self.read.chunk();
        match (found, buffered) {
            (None, None) => None,
            (Some((guess, piece)), Some((cut, _, buffered))) => {
                assert_eq!(piece.at(), cut, "chunk {chunk}: the cut line from {from}");
                Some((cut, guess, self.held(piece, buffered)))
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
/// its pieces' strides among `strides` where given: the cuts it held.
fn hold_chunked_runs(
    shown: &str,
    text: &[u8],
    chunks: &[usize],
    strides: Option<&[u64]>,
    met: &mut Settled,
) -> usize {
    let mut held = 0;
    for (read, read_strides, windows) in CUT_READS {
        for serial in serial_runs(text, read) {
            for &stride in strides.unwrap_or(read_strides) {
                let cuts = byte_cuts(&serial, stride);
                for (&chunk, &window) in chunks.iter().zip(windows.iter().cycle()) {
                    let mut chunked = Chunked::new(text, chunk, None);
                    let (outs, end) = cut_pieces(&mut chunked, &serial, &cuts, window, met);
                    let at = format!(
                        "{shown}: {} every {stride} bytes, {chunk} a read, {read:?}",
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
/// and pieces that are empty.
#[test]
fn a_hand_written_run_cut_anywhere_reads_a_chunk_at_a_time_as_whole() {
    for setting in ["", "SET standard_conforming_strings = off;\n"] {
        let text = format!("{setting}{RUN}-- end\n");
        let mut met = Settled::default();
        let chunks = [1, 3, 16, 4096];
        assert!(hold_chunked_runs("RUN", text.as_bytes(), &chunks, None, &mut met) > 0);
        assert!(met.settled > 0 && met.refuted > 0 && met.empty > 0, "{setting}: {met:?}");
    }
}

/// **Every fixture run cut anywhere reads a chunk at a time as out of one
/// buffer**, cut every 251 and 4099 bytes, at reads of 64 bytes, which hold
/// a fixture's long values and statements past their chunk, and of 4 KiB.
#[test]
fn every_fixture_run_cut_anywhere_reads_a_chunk_at_a_time_as_whole() {
    let (mut held, mut met) = (0, Settled::default());
    for dump in insert_dumps() {
        let text = std::fs::read(&dump).unwrap();
        let shown = dump.display().to_string();
        held += hold_chunked_runs(&shown, &text, &[64, 4096], Some(&[251, 4099]), &mut met);
    }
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
#[test]
fn an_exact_entry_s_held_bytes_are_drawn_for_before_they_are_read_back() {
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
    let ledger = Arrangement::resolve(&Allowance::Stated(1 << 30), request).ledger().clone();
    let (mut earlier, mut reader) = (ledger.holder(), ledger.holder());
    let room = ledger.capacity().unwrap();
    assert_eq!(ready(earlier.draw(0, room)), pgdt_io::Admission::Held);

    let source = InMemory::of(text.as_bytes());
    let extent = Extent::Exact(text.len() as u64);
    let mut piece = ChunkedRunPiece::cut(&entry, at, u64::MAX, extent, options(chunk));
    let mut cx = Context::from_waker(Waker::noop());
    let reads = || source.read.load(std::sync::atomic::Ordering::SeqCst);
    {
        let mut next = std::pin::pin!(piece.next_chunk(&source, Some(Drawing::held(&mut reader))));
        assert!(next.as_mut().poll(&mut cx).is_pending(), "it waits behind the earlier line");
        assert_eq!(reads(), 0, "nothing read back before its draw is admitted");
        earlier.release();
        let Poll::Ready(events) = next.as_mut().poll(&mut cx) else { panic!("admitted") };
        assert!(events.is_ok(), "{events:?}");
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
    let source = InMemory::of(text.as_bytes());
    let ledger = Ledger::unlimited();
    let mut holder = ledger.holder();
    let piece = ChunkedRunPiece::cut(&entry, at, u64::MAX, extent, options(chunk));
    let ((raws, end), _) = ready(read_chunked(&source, piece, Some(&mut holder)));
    let (whole, whole_end) = crate::scan::piece::tests::read_piece(
        text.as_bytes(),
        RunPiece::cut(&entry, at.0, at.1, u64::MAX),
    );
    assert_eq!(raws, whole);
    assert_eq!(format!("{end:?}"), format!("{whole_end:?}"));
}

/// A run of tuples whose rows pass twice them — `X''` strings, a float's
/// exponent — among others, over lines and several a line.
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
/// and every such tuple is drawn for by the piece that owns it, once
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
