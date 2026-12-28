//! A run read in pieces, each entered where the piece before left it, held
//! to the run's serial read: its tuples, their rows, its statement ends and
//! its end, every checkpoint, refusal, line and hold among them.

use std::collections::BTreeMap;

use pgdt_fixtures::per_fixture_sync;

use super::*;
use crate::insert::tests::declared_of;
use crate::insert::tests::fixtures::declared;
pub(in crate::scan) use crate::insert::tests::fixtures::insert_dumps;
use crate::lex::Entry;
use crate::scan::{At, RUN_CHECKPOINT_SPACING, RunExit, RunStart};

/// What a run's read handed out, in order: a tuple and its row, as text, or
/// a statement's end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::scan) enum Out {
    Tuple(RunTuple, String),
    End(StatementEnd),
}

/// A tuple's row as text, why it has none, or that it was only checked.
pub(in crate::scan) fn row_text(row: Option<std::result::Result<RunRow<'_>, Unwritten>>) -> String {
    match row {
        Some(Ok(row)) => {
            format!("{:?} {:?} {:?} {:?}", row.raw, row.fields, row.refused, row.vertical_tab)
        }
        Some(Err(unwritten)) => format!("{unwritten:?}"),
        None => "checked".to_owned(),
    }
}

/// A run read serially: its start, its read at its first line, what it
/// handed out, and its end.
pub(in crate::scan) struct Serial {
    pub(in crate::scan) start: RunStart,
    pub(in crate::scan) entry: RunEntry,
    pub(in crate::scan) outs: Vec<Out>,
    pub(in crate::scan) end: RunEnd,
}

/// How a run is read: its checkpoints' spacing, and whether its rows are
/// written or only checked, as a pass reading no row says
/// (`ChunkEvents::write_run_rows`).
#[derive(Debug, Clone, Copy)]
pub(in crate::scan) struct Read {
    pub(in crate::scan) spacing: u64,
    pub(in crate::scan) writes: bool,
}

/// Every run of a statement in `text`, read serially as `read` says, told
/// what its table declares.
pub(in crate::scan) fn serial_runs(text: &[u8], read: Read) -> Vec<Serial> {
    let metadata = declared(text);
    let mut scanner = Scanner::new().spaced(read.spacing);
    let (mut runs, mut open) = (Vec::new(), None);
    while let Some(event) = scanner.next_event(text, true).unwrap() {
        match event {
            Event::RunStart(start) => {
                let table = start.qualified_name();
                scanner.declare_run(declared_of(metadata.database(None), &table));
                scanner.write_run_rows(read.writes);
                open = Some((*start, scanner.run_entry().unwrap(), Vec::new()));
            }
            Event::RunTuple(tuple) => {
                let row = row_text(scanner.run_row());
                open.as_mut().unwrap().2.push(Out::Tuple(tuple, row));
            }
            Event::RunStatementEnd(end) => open.as_mut().unwrap().2.push(Out::End(end)),
            Event::RunEnd(end) => {
                let (start, entry, outs) = open.take().unwrap();
                // A run of no statement has no line to cut at.
                if end.end_offset > start.offset {
                    runs.push(Serial { start, entry, outs, end: *end });
                }
            }
            _ => {}
        }
    }
    runs
}

/// What a chain of pieces met, by where each was entered.
#[derive(Debug, Default)]
struct Seen {
    /// Pieces entered at each place, by its name, and exactly.
    entered: BTreeMap<&'static str, usize>,
    /// Each lexer state a cut's line starts in, `None` outside the set.
    lexers: BTreeMap<String, usize>,
}

/// The lexer state the run's read stands in at an exit.
fn lexer_at(exit: &RunExit) -> Option<Entry> {
    exit.exact().lexer()
}

/// **`serial`'s run read in pieces cut at `cuts`**, line starts inside it in
/// ascending order, each piece entered where the one before left it — at
/// the place it stands in where `guess` and it is one, held to settle it,
/// numbering its lines from the first, and else exactly, on the line the
/// exit numbers — and folded in file order: what they handed out, and the
/// run's end.
fn pieces(
    text: &[u8],
    serial: &Serial,
    cuts: &[u64],
    guess: bool,
    met: &mut Seen,
) -> (Vec<Out>, RunEnd) {
    let (mut fold, mut outs) = (RunFold::default(), Vec::new());
    let mut entry = serial.entry.clone();
    let (mut at, mut line) = (serial.start.offset, serial.start.line);
    for limit in cuts.iter().copied().chain([u64::MAX]) {
        let name = match entry.place() {
            None => "exact",
            Some((_, At::Statements)) => "statements",
            Some((_, At::Tuples { .. })) => "tuples",
            Some((_, At::Owned { .. })) => "owned",
        };
        *met.entered.entry(name).or_default() += 1;
        fold.enter(line);
        let mut piece = RunPiece::new(&entry, at, line, limit);
        let base = piece.base() as usize;
        while let Some(event) = piece.next_event(&text[base..], true).unwrap() {
            match event {
                Event::RunTuple(tuple) => {
                    outs.push(Out::Tuple(fold.tuple(tuple), row_text(piece.run_row())));
                }
                Event::RunStatementEnd(end) => outs.push(Out::End(fold.statement_end(end))),
                other => panic!("a piece's {other:?}"),
            }
        }
        let end = piece.end().expect("a piece read to its exit or its run's end");
        if let Some(run_end) = &end.end {
            let unclosed = run_end.unclosed.map(|unclosed| fold.statement_end(unclosed));
            fold.piece(&end);
            return (outs, fold.end(run_end, unclosed));
        }
        fold.piece(&end);
        let exit = end.exit.expect("an exit where the run goes on");
        *met.lexers.entry(format!("{:?}", lexer_at(&exit))).or_default() += 1;
        (entry, line) = match exit.place().and_then(|place| place.place()).filter(|_| guess) {
            Some((lexer, at)) => {
                let guessed = exit.place().unwrap().guess(lexer, at);
                assert!(exit.settles(&guessed), "a place settles its own guess");
                (guessed, FileLine::FIRST)
            }
            None => (exit.exact().clone(), exit.line()),
        };
        at = limit;
    }
    unreachable!("the last piece reads to its run's end")
}

/// What a piece handed out before it was folded: a tuple, its row as text,
/// or a statement's end.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::scan) enum Raw {
    Tuple(RunTuple, String),
    End(StatementEnd),
}

/// A piece read whole out of `text`: what it handed out, and its answers.
pub(in crate::scan) fn read_piece(text: &[u8], mut piece: RunPiece) -> (Vec<Raw>, PieceEnd) {
    let base = piece.base() as usize;
    let mut raws = Vec::new();
    while let Some(event) = piece.next_event(&text[base..], true).unwrap() {
        raws.push(match event {
            Event::RunTuple(tuple) => Raw::Tuple(tuple, row_text(piece.run_row())),
            Event::RunStatementEnd(end) => Raw::End(end),
            other => panic!("a piece's {other:?}"),
        });
    }
    (raws, piece.end().expect("a piece read to its exit or its run's end"))
}

/// The first line start at or past `from` before `to` in `text` that is a
/// cut line of `base`'s run, and the guess it names.
pub(in crate::scan) fn cut_line(
    text: &[u8],
    base: &RunEntry,
    from: u64,
    to: u64,
) -> Option<(u64, RunEntry)> {
    let first = match from {
        0 => Some(0),
        from if text[from as usize - 1] == b'\n' => Some(from),
        from => memchr::memchr(b'\n', &text[from as usize..]).map(|nl| from + nl as u64 + 1),
    };
    let starts = first.into_iter().chain(
        memchr::memchr_iter(b'\n', &text[first.unwrap_or(to) as usize..])
            .map(move |nl| first.unwrap_or(to) + nl as u64 + 1),
    );
    starts.take_while(|&start| start < to).find_map(|start| {
        let line = &text[start as usize..];
        let line = &line[..memchr::memchr(b'\n', line).unwrap_or(line.len())];
        base.at_cut(line).map(|guess| (start, guess))
    })
}

/// How a run read in pieces cut anywhere settled: pieces whose guess the
/// piece before settled, those read again exactly, and cuts no cut line
/// followed before the next.
#[derive(Debug, Default)]
pub(in crate::scan) struct Settled {
    pub(in crate::scan) settled: usize,
    pub(in crate::scan) refuted: usize,
    pub(in crate::scan) empty: usize,
}

impl Settled {
    /// The cuts each fixture's pieces held, summed, and how they settled,
    /// summed.
    pub(in crate::scan) fn summed(each: Vec<(usize, Settled)>) -> (usize, Settled) {
        each.into_iter().fold((0, Settled::default()), |(held, sum), (cuts, met)| {
            let settled = sum.settled + met.settled;
            let (refuted, empty) = (sum.refuted + met.refuted, sum.empty + met.empty);
            (held + cuts, Settled { settled, refuted, empty })
        })
    }
}

/// **How a chain of pieces cut anywhere reads each**: out of one buffer
/// ([`Buffer`]), or a chunk at a time from a source.
pub(in crate::scan) trait Pieces {
    /// The piece entered at `entry`, at `at` on `line`, to the first cut
    /// line at or past `limit`, read whole.
    fn read(&mut self, entry: &RunEntry, at: (u64, FileLine), limit: u64) -> (Vec<Raw>, PieceEnd);
    /// The piece guessed at the first cut line at or past `from` before `to`
    /// over `base`'s run, to the first at or past `limit`, read whole: its
    /// cut line, its guess and what it read — `None` where no cut line is.
    fn guessed(
        &mut self,
        base: &RunEntry,
        span: (u64, u64),
        limit: u64,
    ) -> Option<(u64, RunEntry, (Vec<Raw>, PieceEnd))>;
}

/// A run's pieces read out of one buffer, the file whole.
pub(in crate::scan) struct Buffer<'t>(pub(in crate::scan) &'t [u8]);

impl Pieces for Buffer<'_> {
    fn read(
        &mut self,
        entry: &RunEntry,
        (at, line): (u64, FileLine),
        limit: u64,
    ) -> (Vec<Raw>, PieceEnd) {
        read_piece(self.0, RunPiece::cut(entry, at, line, limit))
    }

    fn guessed(
        &mut self,
        base: &RunEntry,
        (from, to): (u64, u64),
        limit: u64,
    ) -> Option<(u64, RunEntry, (Vec<Raw>, PieceEnd))> {
        let (cut, guess) = cut_line(self.0, base, from, to)?;
        let read = read_piece(self.0, RunPiece::cut(&guess, cut, FileLine::FIRST, limit));
        Some((cut, guess, read))
    }
}

/// **`serial`'s run read in pieces cut at `cuts`, any offsets inside it in
/// ascending order, `window` pieces at a time**: the window's first entered
/// exactly where the piece before left the run, and each other at the first
/// cut line at or past its cut, guessed from it over the window's first's
/// entry and numbering its lines from the first, all read before any is
/// settled; each held in file order to the exit of the one before, and one
/// it refutes read again exactly, on the line that exit numbers.
pub(in crate::scan) fn cut_pieces(
    pieces: &mut dyn Pieces,
    serial: &Serial,
    cuts: &[u64],
    window: usize,
    met: &mut Settled,
) -> (Vec<Out>, RunEnd) {
    let (mut fold, mut outs) = (RunFold::default(), Vec::new());
    let (start, run_end) = (serial.start.offset, serial.end.end_offset);
    let bounds: Vec<u64> = [start].into_iter().chain(cuts.iter().copied()).collect();
    let limit = |k: usize| bounds.get(k + 1).copied().unwrap_or(u64::MAX);
    let (mut exact, mut at, mut line) = (serial.entry.clone(), start, serial.start.line);
    let mut j = 0;
    loop {
        // A window begins with the piece whose cut its first line's start
        // passes: those before it hold no cut line.
        while limit(j) <= at {
            j += 1;
        }
        let ahead = window.min(bounds.len() - j);
        // Every piece of the window read before any is settled.
        let first = pieces.read(&exact, (at, line), limit(j));
        let mut read = vec![(None, first)];
        for (k, &from) in bounds.iter().enumerate().take(j + ahead).skip(j + 1) {
            match pieces.guessed(&exact, (from, limit(k).min(run_end)), limit(k)) {
                Some((cut, guess, piece)) => read.push((Some((cut, guess, k)), piece)),
                None => met.empty += 1,
            }
        }
        // Settled in file order.
        let mut before: Option<RunExit> = None;
        for (guessed, (raws, end)) in read {
            let (raws, end, entered) = match (guessed, &before) {
                (None, _) => (raws, end, line),
                (Some((cut, guess, k)), Some(exit)) => {
                    assert_eq!(exit.at(), cut, "a piece exits at the next one's cut line");
                    if exit.settles(&guess) {
                        met.settled += 1;
                        (raws, end, FileLine::FIRST)
                    } else {
                        met.refuted += 1;
                        let (raws, end) = pieces.read(exit.exact(), (cut, exit.line()), limit(k));
                        (raws, end, exit.line())
                    }
                }
                (Some(_), None) => unreachable!("a window's first is exact"),
            };
            fold.enter(entered);
            for raw in raws {
                outs.push(match raw {
                    Raw::Tuple(tuple, row) => Out::Tuple(fold.tuple(tuple), row),
                    Raw::End(end) => Out::End(fold.statement_end(end)),
                });
            }
            if let Some(run_end) = &end.end {
                let unclosed = run_end.unclosed.map(|unclosed| fold.statement_end(unclosed));
                fold.piece(&end);
                return (outs, fold.end(run_end, unclosed));
            }
            fold.piece(&end);
            before = Some(end.exit.expect("an exit where the run goes on"));
        }
        let exit = before.expect("a window's last piece exits");
        (exact, at, line) = (exit.exact().clone(), exit.at(), exit.line());
        j += ahead;
    }
}

/// Every `every`-th line start inside `serial`'s run, past its first line.
fn cuts(text: &[u8], serial: &Serial, every: usize) -> Vec<u64> {
    let (start, end) = (serial.start.offset as usize, serial.end.end_offset as usize);
    memchr::memchr_iter(b'\n', &text[start..end])
        .map(|nl| (start + nl + 1) as u64)
        .filter(|&cut| cut < end as u64)
        .step_by(every)
        .collect()
}

/// Each read a run is held at, and the lines it is cut at: every line,
/// every other, every seventh and every sixty-fourth at the default spacing;
/// at a spacing placing a checkpoint at most tuples, every line and every
/// seventh, rows written and only checked.
const READS: [(Read, &[usize]); 3] = [
    (Read { spacing: RUN_CHECKPOINT_SPACING, writes: true }, &[1, 2, 7, 64]),
    (Read { spacing: 64, writes: true }, &[1, 7]),
    (Read { spacing: 64, writes: false }, &[1, 7]),
];

/// **Each run of `text` read in pieces reads as its serial read does**,
/// under each of [`READS`], each piece entered exactly and, where a place
/// is, at it.
fn hold_runs(shown: &str, text: &[u8], met: &mut Seen) -> usize {
    let mut held = 0;
    for (read, everies) in READS {
        for serial in serial_runs(text, read) {
            for &every in everies {
                let cuts = cuts(text, &serial, every);
                for guess in [false, true] {
                    let mut chain = Seen::default();
                    let (outs, end) = pieces(text, &serial, &cuts, guess, &mut chain);
                    let at = format!(
                        "{shown}: {} every {every} {read:?}, guessing {guess}",
                        serial.start.offset
                    );
                    assert_eq!(outs, serial.outs, "{at}");
                    assert_eq!(end, serial.end, "{at}");
                    if every == 1 && guess {
                        for (name, count) in chain.entered {
                            *met.entered.entry(name).or_default() += count;
                        }
                        for (lexer, count) in chain.lexers {
                            *met.lexers.entry(lexer).or_default() += count;
                        }
                    }
                }
                held += cuts.len();
            }
        }
    }
    held
}

/// A hand-written run whose lines start in each entry and outside the set
/// six ways: a literal over lines, plain and escape, one whose backslash
/// escapes its newline, a literal closing a line that a quote after the
/// newline continues, a `/* */` comment, a quoted identifier, a bit string
/// and a dollar-quoted body each over a line; statements of several tuples
/// a line, one a tuple a line, a refused one, and blank lines between them.
pub(in crate::scan) const RUN: &str = "INSERT INTO public.t VALUES (1, 'a\n\
b''\n\
c');\n\
INSERT INTO public.t VALUES (2, E'd\\\n\
'', \\'e\n\
f');\n\
\n\
INSERT INTO public.t VALUES (3, 'g'\n\
'h'), (4, 'i\n\
j'), (5, 'k');\n\
INSERT INTO public.t VALUES\n\
\t(6, 'l'),\n\
\t(7, 'm\n\
n'),\n\
\t(8, 'o');\n\
\n\
\n\
INSERT INTO public.t VALUES (9, /* p\n\
*/ 'q');\n\
INSERT INTO public.t VALUES (10, 1 +\n\
2), (11, 'r\n\
s');\n\
INSERT INTO public.t (\"u\n\
\") VALUES (B'1\n\
0');\n\
INSERT INTO public.t VALUES (12, $$v\n\
$$);\n";

/// **A hand-written run read in pieces reads as its serial read does**,
/// under either setting, wherever it is cut: entered exactly where a line
/// starts outside the set or inside a refused statement, and at its place
/// everywhere else.
#[test]
fn a_hand_written_run_read_in_pieces_reads_as_it_reads_whole() {
    for setting in ["", "SET standard_conforming_strings = off;\n"] {
        let text = format!("{setting}{RUN}-- end\n");
        let mut met = Seen::default();
        let held = hold_runs("RUN", text.as_bytes(), &mut met);
        assert!(held > 0);
        for name in ["exact", "statements", "tuples", "owned"] {
            assert!(met.entered.get(name).is_some_and(|&n| n > 0), "{setting}: {met:?}");
        }
        assert!(met.lexers.get("None").is_some_and(|&n| n > 0), "{setting}: {met:?}");
    }
}

/// **A straddling tuple is the piece's before**: cut inside a tuple, the
/// piece before reads it whole and stops past its `)`, handing out nothing
/// after it, and its exit is the place inside it at the limit; the piece
/// after reads past it to the next tuple.
#[test]
fn a_tuple_straddling_a_limit_is_the_piece_s_before() {
    let text = "INSERT INTO t VALUES (1, 'a\nb'), (2, 'c');\n-- end\n";
    let read = Read { spacing: RUN_CHECKPOINT_SPACING, writes: true };
    let serial = serial_runs(text.as_bytes(), read).pop().unwrap();
    let limit = text.find("b'").unwrap() as u64;
    let mut piece = RunPiece::new(&serial.entry, 0, FileLine::FIRST, limit);
    let mut tuples = Vec::new();
    while let Some(event) = piece.next_event(text.as_bytes(), true).unwrap() {
        match event {
            Event::RunTuple(tuple) => tuples.push(tuple.index),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(tuples, [0]);
    let end = piece.end().unwrap();
    let exit = end.exit.unwrap();
    assert_eq!(
        exit.place().and_then(RunEntry::place),
        Some((Entry::Plain, At::Owned { arity: 2 }))
    );
    assert_eq!(exit.exact().held_from(), Some(text.find('(').unwrap() as u64));
    for entry in [exit.exact().clone(), exit.place().unwrap().clone()] {
        let mut after = RunPiece::new(&entry, limit, FileLine::FIRST.after(1), u64::MAX);
        let base = after.base() as usize;
        let mut events = Vec::new();
        while let Some(event) = after.next_event(&text.as_bytes()[base..], true).unwrap() {
            events.push(match event {
                Event::RunTuple(tuple) => format!("tuple {} at {}", tuple.index, tuple.offset),
                Event::RunStatementEnd(end) => format!("end on {}", end.line.get()),
                other => panic!("{other:?}"),
            });
        }
        let second = text.find("(2").unwrap();
        assert_eq!(events, [format!("tuple 0 at {second}"), "end on 2".to_owned()]);
    }
}

/// **Every fixture run read in pieces reads as its serial read does**,
/// cut at every line, every other, every seventh and every sixty-fourth,
/// each piece entered where the one before left it — exactly, and at the
/// place it stands in wherever it is one. **Every line of every fixture run
/// starts inside the set**, between tokens or inside a plain or an escape
/// literal, hand-written ones included.
#[test]
fn every_fixture_run_read_in_pieces_reads_as_it_reads_whole() {
    let checked = per_fixture_sync(insert_dumps(), |dump| {
        let (text, mut met) = (std::fs::read(&dump).unwrap(), Seen::default());
        (hold_runs(&dump.display().to_string(), &text, &mut met), met)
    });
    let (mut held, mut met) = (0, Seen::default());
    for (cuts, seen) in checked {
        held += cuts;
        for (name, count) in seen.entered {
            *met.entered.entry(name).or_default() += count;
        }
        for (lexer, count) in seen.lexers {
            *met.lexers.entry(lexer).or_default() += count;
        }
    }
    assert!(held > 50_000, "{held} cuts");
    assert_eq!(met.lexers.get("None"), None, "{met:?}");
    for lexer in [Entry::Code, Entry::Plain, Entry::Escape] {
        assert!(met.lexers.get(&format!("{:?}", Some(lexer))).is_some_and(|&n| n > 0), "{met:?}");
    }
    for name in ["statements", "tuples", "owned"] {
        assert!(met.entered.get(name).is_some_and(|&n| n > 0), "{met:?}");
    }
}

/// Every `stride`-th byte inside `serial`'s run, past its first.
pub(in crate::scan) fn byte_cuts(serial: &Serial, stride: u64) -> Vec<u64> {
    let (start, end) = (serial.start.offset, serial.end.end_offset);
    (start + stride..end).step_by(stride as usize).collect()
}

/// Each read a run cut anywhere is held at, the strides it is cut at and the
/// windows it is read in.
pub(in crate::scan) const CUT_READS: [(Read, &[u64], &[usize]); 2] = [
    (Read { spacing: RUN_CHECKPOINT_SPACING, writes: true }, &[17, 251, 4099], &[2, 5]),
    (Read { spacing: 64, writes: false }, &[17, 251], &[3]),
];

/// **Each run of `text` read in pieces cut anywhere reads as its serial read
/// does**, under each of [`CUT_READS`].
fn hold_cut_runs(shown: &str, text: &[u8], met: &mut Settled) -> usize {
    let mut held = 0;
    for (read, strides, windows) in CUT_READS {
        for serial in serial_runs(text, read) {
            for &stride in strides {
                let cuts = byte_cuts(&serial, stride);
                for &window in windows {
                    let (outs, end) = cut_pieces(&mut Buffer(text), &serial, &cuts, window, met);
                    let at = format!(
                        "{shown}: {} every {stride} bytes, {window} a window, {read:?}",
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

/// **A hand-written run cut anywhere reads as its serial read does**, under
/// either setting: its pieces entered at cut lines — a restated `INSERT
/// INTO` and a `\t(` tuple — some guesses settled and the rest read again.
#[test]
fn a_hand_written_run_cut_anywhere_reads_as_it_reads_whole() {
    for setting in ["", "SET standard_conforming_strings = off;\n"] {
        let text = format!("{setting}{RUN}-- end\n");
        let mut met = Settled::default();
        assert!(hold_cut_runs("RUN", text.as_bytes(), &mut met) > 0);
        assert!(met.settled > 0 && met.refuted > 0 && met.empty > 0, "{setting}: {met:?}");
    }
}

/// **A cut line inside a literal is no place a guess settles**: a line of a
/// value restating the run's `INSERT INTO` is cut at and guessed between
/// statements, and the piece before, owning the tuple open there, refutes
/// it; the cut line after it, guessed alike, settles. The first window,
/// before any statement kept a layout, guesses nothing.
#[test]
fn a_cut_line_inside_a_literal_is_refuted() {
    let text = "INSERT INTO public.t VALUES (0, 'z');\n\
        INSERT INTO public.t VALUES (1, 'a\nINSERT INTO public.t VALUES (2, ''b'');\nc');\n\
        INSERT INTO public.t VALUES (3, 'd');\n-- end\n";
    let read = Read { spacing: RUN_CHECKPOINT_SPACING, writes: true };
    let serial = serial_runs(text.as_bytes(), read).pop().unwrap();
    let mut met = Settled::default();
    let cuts = [5, 10, 20, 60, 115];
    let (outs, end) = cut_pieces(&mut Buffer(text.as_bytes()), &serial, &cuts, 3, &mut met);
    assert_eq!((outs, end), (serial.outs, serial.end));
    assert_eq!((met.settled, met.refuted, met.empty), (1, 1, 2), "{met:?}");
}

/// **A checkpoint in a piece read again exactly names its statement's own
/// start and head**, the piece before having been guessed inside that
/// statement, which its read knows no start of.
#[test]
fn a_piece_read_again_after_a_guessed_one_names_its_statements_start() {
    let text = "INSERT INTO public.t VALUES (0, 'z');\n\
        INSERT INTO public.t VALUES\n\t(1, 'a'),\n\t(2, 'b'),\n\t(3, 'c\n\t(9, ''d'');\n'),\n\
        \t(4, 'e'),\n\t(5, 'f');\n-- end\n";
    let read = Read { spacing: 1, writes: true };
    let serial = serial_runs(text.as_bytes(), read).pop().unwrap();
    let mut met = Settled::default();
    // The first window, of the first statement, keeps the layout the next
    // guesses over.
    let at = |line| text.find(line).unwrap() as u64;
    let cuts = [5, 10, 20, at("\t(1"), at("\t(2"), at("\t(9"), at("\t(5")];
    let (outs, end) = cut_pieces(&mut Buffer(text.as_bytes()), &serial, &cuts, 4, &mut met);
    assert_eq!((outs, end), (serial.outs, serial.end));
    assert_eq!((met.settled, met.refuted), (2, 1), "{met:?}");
}

/// **Every fixture run cut anywhere reads as its serial read does**, cut
/// every 17, 251 and 4099 bytes and read a few pieces a window, and most
/// pieces guessed at a cut line settle.
#[test]
fn every_fixture_run_cut_anywhere_reads_as_it_reads_whole() {
    let checked = per_fixture_sync(insert_dumps(), |dump| {
        let (text, mut met) = (std::fs::read(&dump).unwrap(), Settled::default());
        (hold_cut_runs(&dump.display().to_string(), &text, &mut met), met)
    });
    let (held, met) = Settled::summed(checked);
    assert!(held > 10_000, "{held} cuts");
    assert!(met.settled > met.refuted, "{met:?}");
}
