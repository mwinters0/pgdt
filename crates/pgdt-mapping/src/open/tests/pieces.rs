//! **A run recorded in pieces cut anywhere records what its serial read
//! does** (`docs/design/decisions.md`, "D197"): each piece's tuples and
//! statement ends handed to a recorder of its own, relative to its entry,
//! and folded in file order — its census, its statistics, what a strict
//! parse checks, the fields it goes past and those of a statement holding a
//! `\v`, or the refusal that fails it, under each value mode.

use std::path::Path;
use std::sync::Arc;

use pgdt_core::{Position, Result};
use pgdt_dump::internal::{Builder, PieceEnd, RunEntry, RunExit, RunFold, RunPiece};
use pgdt_dump::{
    ChunkedScanner, Event, ReadOptions, RunEnd, RunStart, Scanner, dump_metadata_from_spans,
};
use pgdt_fixtures::{
    HAND_WRITTEN_INSERTS, INSERT_FLAG_SETS, VERSIONS, fixture, fixtures_root, per_fixture,
};
use pgdt_model::{BlockRecord, DumpMetadata, FileLine, PostgresInvalidValues};

use super::*;
use crate::statistics::account::StatisticsAccount;
use crate::statistics::{RowGroupSize, StatisticsRequest, StatisticsSelection, StatisticsSizing};

/// What a run's serial read recorded: its start, its read at its first line,
/// its end, and its record or the refusal that failed it.
struct Serial {
    start: RunStart,
    database: Option<String>,
    entry: RunEntry,
    end: RunEnd,
    record: String,
}

/// A run being read serially: its start, its database and its read at its
/// first line, its recorder, and the refusal that failed it, once one has.
struct Reading {
    start: RunStart,
    database: Option<String>,
    entry: RunEntry,
    run: OpenRun,
    failed: Option<String>,
}

/// A record, or the refusal that failed it, as a test compares them.
fn shown(record: Result<BlockRecord>) -> String {
    format!("{record:?}")
}

/// `text`'s DDL, and the database each of its runs is in, in file order.
fn declared(text: &[u8]) -> (DumpMetadata, Vec<Option<String>>) {
    let (mut scanner, mut builder, mut databases) = (Scanner::new(), Builder::new(), Vec::new());
    while let Some(event) = scanner.next_event(text, true).unwrap() {
        match event {
            Event::Line(line) => builder.feed_line(&line),
            Event::DollarQuoteEnd(end) => builder.on_dollar_quote_end(end.offset),
            Event::LargeObjectStart(start) => builder.on_large_object_start(start.start_offset),
            Event::LargeObjectEnd(end) => builder.on_large_object_end(end.end_offset),
            Event::RunStart(start) => {
                builder.on_run_start(*start);
                databases.push(builder.database().map(str::to_owned));
            }
            Event::RunEnd(end) => builder.on_run_end(*end, BlockRecord::default()),
            Event::RunTuple(_) | Event::RunStatementEnd(_) => {}
            other => panic!("an `INSERT` dump's {other:?}"),
        }
    }
    (dump_metadata_from_spans(&builder.finish(text.len() as u64)), databases)
}

/// Every run of a statement in `text`, read and recorded serially as a
/// mapping pass under `pass` reads and records it, against `metadata`: a run
/// whose statement raises read on to its end, recording nothing more.
fn serial(
    text: &[u8],
    (metadata, databases): (&DumpMetadata, &[Option<String>]),
    pass: Pass<'_>,
) -> Vec<Serial> {
    let end = text.len() as u64;
    let mut chunked = ChunkedScanner::new(Scanner::new(), end, ReadOptions::default());
    let (mut runs, mut databases) = (Vec::new(), databases.iter());
    let mut reading: Option<Reading> = None;
    loop {
        let mut chunk = chunked.next_chunk_of(text).unwrap();
        while let Some(event) = chunk.next_event().unwrap() {
            match event {
                Event::RunStart(start) => {
                    let database = databases.next().unwrap().clone();
                    let table = start.qualified_name();
                    let declared = open_run(&table, Some(metadata), database.as_deref());
                    let (schema, named) = (start.schema.clone(), start.table.clone());
                    let header = BlockHeader { schema, table: named, columns: Vec::new() };
                    if let Some(size) = run_group_size(&header, declared.as_deref(), pass) {
                        chunk.gather_run(size);
                    }
                    chunk.declare_run(declared);
                    let entry = chunk.scanner().run_entry().unwrap();
                    let (run, failed) = (OpenRun::new(&start, &Position::in_file(0)), None);
                    reading = Some(Reading { start: *start, database, entry, run, failed });
                }
                Event::RunTuple(tuple) => {
                    let Reading { database, run, failed, .. } = reading.as_mut().unwrap();
                    let Some(row) = chunk.run_row().filter(|_| failed.is_none()) else {
                        continue;
                    };
                    let policy = Policy::Maps(pass);
                    let reads = run.tuple(
                        &tuple,
                        row,
                        || chunk.run_columns(),
                        |header, at| open(header, at, Some(metadata), database.as_deref(), policy),
                    );
                    if let Some(reads) = reads {
                        chunk.write_run_rows(reads);
                    }
                }
                Event::RunStatementEnd(end) => {
                    let Reading { run, failed, .. } = reading.as_mut().unwrap();
                    if failed.is_none()
                        && let Err(error) = run.statement_end(&end)
                    {
                        *failed = Some(shown(Err(error)));
                    }
                }
                Event::RunEnd(end) => {
                    let Reading { start, database, entry, run, failed } = reading.take().unwrap();
                    let record = failed.unwrap_or_else(|| {
                        let policy = Policy::Maps(pass);
                        shown(run.finish(&end, |header, at| {
                            open(header, at, Some(metadata), database.as_deref(), policy)
                        }))
                    });
                    // A run of no statement has no line to cut at.
                    if end.end_offset > start.offset {
                        runs.push(Serial { start, database, entry, end: *end, record });
                    }
                }
                _ => {}
            }
        }
        if chunked.at_end() {
            return runs;
        }
    }
}

/// The first line start at or past `from` before `to` in `text` that is a
/// cut line of `base`'s run, and the guess it names.
fn cut_line(text: &[u8], base: &RunEntry, from: u64, to: u64) -> Option<(u64, RunEntry)> {
    let first = match from {
        0 => Some(0),
        from if text[from as usize - 1] == b'\n' => Some(from),
        from => memchr_at(text, from).map(|nl| nl + 1),
    };
    let mut start = first?;
    while start < to {
        let line = &text[start as usize..];
        let line = &line[..line.iter().position(|&b| b == b'\n').unwrap_or(line.len())];
        if let Some(guess) = base.at_cut(line) {
            return Some((start, guess));
        }
        start = memchr_at(text, start)? + 1;
    }
    None
}

/// The first LF at or past `from` in `text`.
fn memchr_at(text: &[u8], from: u64) -> Option<u64> {
    text[from as usize..].iter().position(|&b| b == b'\n').map(|nl| from + nl as u64)
}

/// How a run recorded in pieces settled: pieces whose guess the piece before
/// settled, those read again exactly, and those read and recorded as its
/// serial read, its recorder not yet open.
#[derive(Debug, Default)]
struct Settled {
    settled: usize,
    refuted: usize,
    serial: usize,
}

/// A piece read whole out of `text` into `recorder`: what it answers.
fn read_piece(text: &[u8], mut piece: RunPiece, recorder: &mut OpenRunPiece) -> PieceEnd {
    let base = piece.base() as usize;
    while let Some(event) = piece.next_event(&text[base..], true).unwrap() {
        match event {
            Event::RunTuple(tuple) => {
                if let Some(row) = piece.run_row() {
                    recorder.tuple(&tuple, row);
                }
            }
            Event::RunStatementEnd(end) => recorder.statement_end(&end),
            other => panic!("a piece's {other:?}"),
        }
    }
    piece.end().expect("a piece read to its exit or its run's end")
}

/// **`serial`'s run recorded in pieces cut at `cuts`, `window` pieces at a
/// time**, each read and recorded before any is settled, as `pgdt_dump`'s
/// own tests read one — the window's first entered exactly, the others at
/// the first cut line at or past their cuts, guessed — and folded in file
/// order, one refuted read and recorded again exactly. **Until its recorder
/// opens, a run is read a piece at a time and recorded as its serial read**,
/// each tuple and statement end folded first.
fn recorded_in_pieces(
    text: &[u8],
    serial: &Serial,
    (cuts, window): (&[u64], usize),
    metadata: &DumpMetadata,
    pass: Pass<'_>,
    met: &mut Settled,
) -> Result<BlockRecord> {
    let database = serial.database.as_deref();
    let opening =
        |header: &BlockHeader, at| open(header, at, Some(metadata), database, Policy::Maps(pass));
    let (mut fold, mut run) =
        (RunFold::default(), OpenRun::new(&serial.start, &Position::in_file(0)));
    let (start, run_end) = (serial.start.offset, serial.end.end_offset);
    let bounds: Vec<u64> = [start].into_iter().chain(cuts.iter().copied()).collect();
    let limit = |k: usize| bounds.get(k + 1).copied().unwrap_or(u64::MAX);
    let (mut exact, mut at, mut line) = (serial.entry.clone(), start, serial.start.line);
    let mut j = 0;
    loop {
        while limit(j) <= at {
            j += 1;
        }
        let Some(mut first) = run.piece(line) else {
            met.serial += 1;
            let mut piece = RunPiece::cut(&exact, at, line, limit(j));
            fold.enter(line);
            let base = piece.base() as usize;
            while let Some(event) = piece.next_event(&text[base..], true).unwrap() {
                match event {
                    Event::RunTuple(tuple) => {
                        let tuple = fold.tuple(tuple);
                        let Some(row) = piece.run_row() else { continue };
                        let reads = run.tuple(&tuple, row, || piece.run_columns(), opening);
                        if let Some(reads) = reads {
                            piece.write_run_rows(reads);
                        }
                    }
                    Event::RunStatementEnd(end) => run.statement_end(&fold.statement_end(end))?,
                    other => panic!("a piece's {other:?}"),
                }
            }
            let end = piece.end().expect("a piece read to its exit or its run's end");
            if let Some(ended) = &end.end {
                let unclosed = ended.unclosed.map(|unclosed| fold.statement_end(unclosed));
                fold.piece(&end);
                return run.finish(&fold.end(ended, unclosed), opening);
            }
            fold.piece(&end);
            let exit = end.exit.expect("an exit where the run goes on");
            (exact, at, line) = (exit.exact().clone(), exit.at(), exit.line());
            continue;
        };
        let ahead = window.min(bounds.len() - j);
        let end = read_piece(text, RunPiece::cut(&exact, at, line, limit(j)), &mut first);
        let mut read = vec![(None, first, end)];
        for (k, &from) in bounds.iter().enumerate().take(j + ahead).skip(j + 1) {
            if let Some((cut, guess)) = cut_line(text, &exact, from, limit(k).min(run_end)) {
                let mut recorder = run.piece(FileLine::FIRST).expect("an opened run");
                let piece = RunPiece::cut(&guess, cut, FileLine::FIRST, limit(k));
                let end = read_piece(text, piece, &mut recorder);
                read.push((Some((cut, guess, k)), recorder, end));
            }
        }
        let mut before: Option<RunExit> = None;
        for (guessed, recorder, end) in read {
            let (recorder, end, entered) = match (guessed, &before) {
                (None, _) => (recorder, end, line),
                (Some((cut, guess, k)), Some(exit)) => {
                    assert_eq!(exit.at(), cut, "a piece exits at the next one's cut line");
                    if exit.settles(&guess) {
                        met.settled += 1;
                        (recorder, end, FileLine::FIRST)
                    } else {
                        met.refuted += 1;
                        let mut recorder = run.piece(exit.line()).expect("an opened run");
                        let piece = RunPiece::cut(exit.exact(), cut, exit.line(), limit(k));
                        let end = read_piece(text, piece, &mut recorder);
                        (recorder, end, exit.line())
                    }
                }
                (Some(_), None) => unreachable!("a window's first is exact"),
            };
            fold.enter(entered);
            run.absorb(recorder, &mut fold)?;
            if let Some(ended) = &end.end {
                let unclosed = ended.unclosed.map(|unclosed| fold.statement_end(unclosed));
                fold.piece(&end);
                return run.finish(&fold.end(ended, unclosed), opening);
            }
            fold.piece(&end);
            before = Some(end.exit.expect("an exit where the run goes on"));
        }
        let exit = before.expect("a window's last piece exits");
        (exact, at, line) = (exit.exact().clone(), exit.at(), exit.line());
        j += ahead;
    }
}

/// Every `stride`-th byte inside `serial`'s run, past its first.
fn byte_cuts(serial: &Serial, stride: u64) -> Vec<u64> {
    let (start, end) = (serial.start.offset, serial.end.end_offset);
    (start + stride..end).step_by(stride as usize).collect()
}

/// The passes a run is recorded under: a data-level parse gathering at a
/// small size under each value mode, a metadata-level parse, which reads no
/// row, and a query's census.
const MODES: [Option<(bool, PostgresInvalidValues)>; 5] = [
    Some((true, PostgresInvalidValues::Default)),
    Some((true, PostgresInvalidValues::Ignore)),
    Some((true, PostgresInvalidValues::Strict)),
    Some((false, PostgresInvalidValues::Default)),
    None,
];

/// What every run held met, across its passes.
#[derive(Debug, Default)]
struct Held {
    runs: usize,
    failed: usize,
    gone_past: usize,
    vertical_tab: usize,
    settled: Settled,
}

impl Held {
    /// What `self` and `other` met, together.
    fn and(self, other: Held) -> Held {
        let (a, b) = (self.settled, other.settled);
        Held {
            runs: self.runs + other.runs,
            failed: self.failed + other.failed,
            gone_past: self.gone_past + other.gone_past,
            vertical_tab: self.vertical_tab + other.vertical_tab,
            settled: Settled {
                settled: a.settled + b.settled,
                refuted: a.refuted + b.refuted,
                serial: a.serial + b.serial,
            },
        }
    }
}

/// **Each run of the file at `path` recorded in pieces cut every `strides`
/// bytes and read `windows` pieces at a time records what its serial read
/// does**, under each of [`MODES`].
async fn hold_runs(path: &Path, strides: &[u64], windows: &[usize], held: &mut Held) {
    let text = std::fs::read(path).unwrap();
    let (metadata, databases) = declared(&text);
    let account: Arc<StatisticsAccount> = Arc::default();
    let data = StatisticsRequest {
        selection: StatisticsSelection::DATA,
        sizing: StatisticsSizing::Stated(RowGroupSize::new(256).unwrap()),
    };
    let metadata_level = StatisticsRequest::METADATA;
    for mode in MODES {
        let pass = match mode {
            Some((gathers, invalid)) => {
                let request = if gathers { &data } else { &metadata_level };
                Pass::Parse(Gathering { request, account: &account, invalid })
            }
            None => Pass::Query,
        };
        for serial in serial(&text, (&metadata, &databases), pass) {
            held.runs += 1;
            held.failed += usize::from(serial.record.starts_with("Err"));
            held.gone_past += usize::from(serial.record.contains("ignored_refusals: Some"));
            held.vertical_tab += usize::from(serial.record.contains("vertical_tab_refusals: Some"));
            for &stride in strides {
                let cuts = byte_cuts(&serial, stride);
                for &window in windows {
                    let settled = &mut held.settled;
                    let pieces = (&cuts[..], window);
                    let record =
                        recorded_in_pieces(&text, &serial, pieces, &metadata, pass, settled);
                    let at = format!(
                        "{}: {} every {stride} bytes, {window} a window, {mode:?}",
                        path.display(),
                        serial.start.offset
                    );
                    assert_eq!(shown(record), serial.record, "{at}");
                }
            }
        }
    }
}

/// A run of `--rows-per-insert` statements over lines: a `\v` after a field
/// its type refuses and a NULL its `NOT NULL` refuses, a statement holding a
/// refused field that a later tuple makes our shortfall, and, where
/// `raising`, two refused fields in a statement of their own — each statement
/// cut inside wherever it is cut, so what one met reaches the piece ending
/// it from the pieces before.
fn hand_written(raising: bool) -> String {
    let raised = match raising {
        true => "\t(6, 'e'),\n\t('w', 'f'),\n\t(7, 'g'),\n\t('u', 'h');\n",
        false => "\t(6, 'e');\n",
    };
    format!(
        "CREATE TABLE public.t (\n    a integer,\n    b text NOT NULL\n);\n\n\
         INSERT INTO public.t VALUES\n\t(1, 'a'),\n\t(2, 'b');\n\
         INSERT INTO public.t VALUES\n\t('x', 'c'),\n\t(3, NULL),\n\t(4, E'a\\vb'),\n\t(5, 'd');\n\
         INSERT INTO public.t VALUES\n{raised}\
         INSERT INTO public.t VALUES\n\t(8, 'h'),\n\t('v', 'i'),\n\t(9, 'z') RETURNING a;\n\
         INSERT INTO public.t VALUES\n\t(10, 'j'),\n\t(11, 'k');\n\n-- end\n"
    )
}

/// **A hand-written run recorded in pieces cut anywhere records what its
/// serial read does**, under each value mode: a field refused before a `\v`
/// in its statement kept apart, one in our shortfall's statement forgotten
/// and one in a statement of its own raised, gone past or failing the parse
/// — wherever the pieces cut the statements holding them.
///
/// **The one test that sees a piece's places and lines moved wrong**, a
/// refusal in a later tuple of a statement a cut separates from its start
/// being what shows them, and no generated fixture holding one. The join it
/// holds is [`OpenRun::absorb`]'s, which the parallel pass calls too.
#[tokio::test]
async fn a_hand_written_run_recorded_in_pieces_records_as_it_reads_whole() {
    let dir = tempfile::tempdir().unwrap();
    for raising in [false, true] {
        let path = dir.path().join(format!("raising-{raising}.sql"));
        std::fs::write(&path, hand_written(raising)).unwrap();
        let mut held = Held::default();
        hold_runs(&path, &[7, 17, 41, 97], &[1, 2, 3, 5], &mut held).await;
        assert_eq!(held.runs, MODES.len(), "{raising}: {held:?}");
        assert_eq!(held.failed, if raising { 2 } else { 0 }, "{raising}: {held:?}");
        assert!(held.vertical_tab > 0, "{raising}: {held:?}");
        assert_eq!(held.gone_past > 0, raising, "'w' alone is gone past and kept: {held:?}");
        let Settled { settled, refuted, serial } = held.settled;
        assert!(settled > 0 && refuted > 0 && serial > 0, "{raising}: {held:?}");
    }
}

/// **Every fixture run recorded in pieces cut anywhere records what its
/// serial read does**, cut every 251 and 4099 bytes and read three pieces a
/// window, under each value mode.
///
/// Breadth, not placement: a generated fixture is `pg_dump`'s output of
/// valid data, holding a refused field only by accident, so a piece's places
/// and lines moved wrong pass here and fail
/// [`a_hand_written_run_recorded_in_pieces_records_as_it_reads_whole`].
#[test]
fn every_fixture_run_recorded_in_pieces_records_as_it_reads_whole() {
    let mut dumps: Vec<_> =
        HAND_WRITTEN_INSERTS.iter().map(|name| pgdt_fixtures::inserts(name).0).collect();
    for version in VERSIONS {
        for entry in std::fs::read_dir(fixtures_root().join(version.to_string())).unwrap() {
            let schema = entry.unwrap().file_name().into_string().unwrap();
            for set in INSERT_FLAG_SETS {
                dumps.push(fixture(version, &schema, set));
            }
        }
    }
    dumps.retain(|dump| dump.exists());
    let each = per_fixture(dumps, |dump| async move {
        let mut held = Held::default();
        hold_runs(&dump, &[251, 4099], &[3], &mut held).await;
        held
    });
    let held = each.into_iter().fold(Held::default(), Held::and);
    assert!(held.runs > 1_000, "{held:?}");
    assert!(held.failed > 0 && held.gone_past > 0, "{held:?}");
    assert!(held.settled.settled > held.settled.refuted, "{held:?}");
}
