use std::any::Any;
use std::sync::Arc;

use pgdt_core::{BlockHeader, Position, split_fields};

use super::Recorder;
use crate::block::{CensusFold, FieldCount, Kept};
use crate::internal::{BlockCensusExt, IgnoredRefusalsExt, UnrepresentableExt};
use crate::statistics::{BlockObserved, BlockObserver, PieceJoin, RowObserver};
use crate::{
    BlockCensus, BlockGathered, BlockStatistics, FieldRefusal, FileLine, GroupSizing,
    IgnoredRefusals, RowGroup, Unrepresentable, UnrepresentableTier,
};

/// Counts a first column's `inf` past the format, from a head as long,
/// and a second's fields holding `inf` anywhere past the engine, whole.
struct Infs;

impl FieldCount for Infs {
    fn tested(&self) -> &[(usize, Kept)] {
        &[(0, Kept::Head(3)), (1, Kept::Whole)]
    }

    fn tier(&self, column: usize, field: &[u8]) -> Option<UnrepresentableTier> {
        match column {
            0 => (field == b"inf").then_some(UnrepresentableTier::Format),
            1 => field.windows(3).any(|w| w == b"inf").then_some(UnrepresentableTier::Engine),
            _ => panic!("column {column} is not tested"),
        }
    }
}

/// An observer keeping each row it is handed as its fields' bytes, a run
/// at a time joined, and its offset, each field it is told PostgreSQL
/// refuses to assign, by its row's offset and its column, each field past a
/// tier, by its row and its column, each tuple's place and its fields'
/// offsets, and each statement's end.
#[derive(Default)]
struct Rows {
    rows: Vec<(u64, Vec<Vec<u8>>)>,
    refused: Vec<(u64, usize)>,
    tiers: Vec<(usize, usize, UnrepresentableTier)>,
    placed: Vec<(u64, Vec<u64>)>,
    ended: Vec<u64>,
}

impl RowObserver for Rows {
    fn holds(&self, _column: usize) -> bool {
        false
    }

    fn begin_row(&mut self, offset: u64) {
        self.rows.push((offset, vec![Vec::new()]));
    }

    fn fold(&mut self, column: usize, bytes: &[u8], ends: bool, tier: Option<UnrepresentableTier>) {
        if let Some(tier) = tier {
            assert!(ends, "a tier comes with a field's last bytes");
            self.tiers.push((self.rows.len() - 1, column, tier));
        }
        let (_, fields) = self.rows.last_mut().expect("a row begun");
        if fields.len() <= column {
            fields.resize(column + 1, Vec::new());
        }
        fields[column].extend_from_slice(bytes);
    }

    fn refused(&mut self, column: usize, field: &[u8]) {
        self.fold(column, field, true, None);
        let offset = self.rows.last().expect("a row begun").0;
        self.refused.push((offset, column));
    }

    fn end_row(&mut self, fields: usize) {
        let (_, held) = self.rows.last_mut().expect("a row begun");
        assert_eq!(held.len(), fields, "a row ends as wide as its fields");
    }

    fn place_tuple(&mut self, place: u64, field: &dyn Fn(usize) -> u64) {
        let (_, held) = self.rows.last().expect("a row ended");
        self.placed.push((place, (0..held.len()).map(field).collect()));
    }

    fn end_statement(&mut self, end_lines: u64, _vertical_tab: bool) -> Option<FieldRefusal> {
        self.ended.push(end_lines);
        None
    }

    fn reads_statements(&mut self) {}

    fn forget_statement(&mut self) {}

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

impl BlockObserver for Rows {
    fn close(self: Box<Self>, _end: u64) -> BlockObserved {
        BlockObserved {
            gathered: BlockGathered::Checked,
            ignored_refusals: None,
            vertical_tab_refusals: None,
            checked_in_full: false,
        }
    }

    fn piece(&self) -> Box<dyn RowObserver> {
        Box::new(Rows::default())
    }

    fn absorb(&mut self, later: Box<dyn RowObserver>) {
        let later = later.into_any().downcast::<Rows>().expect("a piece of these rows");
        self.rows.extend(later.rows);
    }

    fn absorb_run(&mut self, later: Box<dyn RowObserver>, _join: PieceJoin) {
        self.absorb(later);
    }

    fn discard(self: Box<Self>) -> (Option<IgnoredRefusals>, Option<IgnoredRefusals>) {
        (None, None)
    }
}

fn header() -> BlockHeader {
    BlockHeader {
        schema: Some("public".to_owned()),
        table: "t".to_owned(),
        columns: vec!["a".to_owned(), "b".to_owned(), "c".to_owned()],
    }
}

/// What a recorder finishes with for its census.
fn census_of(recorder: Recorder) -> BlockCensus {
    let end = recorder.data_offset();
    let record = recorder.finish(&header(), 0, end, None).expect("nothing refuses");
    record.census.expect("a censused block")
}

const ROWS: [&[u8]; 9] = [
    b"inf\tinf\t{{1,2}}",
    b"infinity\txinfx\t[0:1][1:2]={{1,2},{3,4}}\textra\t{x}",
    b"{}\t{}\t[1:2]=x",
    b"[1:0]={}\t\\N\t{\"{a}\"}",
    b"in\tf\t\t",
    b"plain\trow\tof\ttext",
    b"{{{{{{{\t[\t[a=b]",
    b"",
    b"inf",
];

/// **A row held whole is censused as one folded a run at a time**: every
/// row below, held by a recorder censusing alone — split only as far as the
/// census reads — and by one observing it too — split whole — answers the
/// census and count its fields fed in runs of each length to 12 answer: a
/// shape split inside its prefix or its brace run, a head outgrown, a row
/// wider than its header, a row holding no array.
#[test]
fn a_row_held_whole_is_censused_as_one_folded_in_runs() {
    let mut alone =
        Recorder::new(Position::in_file(0), FileLine::FIRST).with_census(3, Arc::new(Infs));
    let mut observed = Recorder::new(Position::in_file(0), FileLine::FIRST)
        .with_census(3, Arc::new(Infs))
        .with_observer(Box::new(Rows::default()));
    for raw in ROWS {
        alone.row(0, raw);
        observed.row(0, raw);
    }
    let (alone, observed) = (census_of(alone), census_of(observed));
    assert_eq!(alone, observed, "a held row's census does not hang on what else reads it");
    for run in 1..=12 {
        let mut fold = CensusFold::new(3, Arc::new(Infs));
        for raw in ROWS {
            let fields: Vec<&[u8]> = split_fields(raw).collect();
            for (column, field) in fields.iter().enumerate() {
                if fold.holds(column) {
                    fold.fold(column, field, true);
                    continue;
                }
                let mut pieces = field.chunks(run).peekable();
                if pieces.peek().is_none() {
                    fold.fold(column, &[], true);
                }
                while let Some(piece) = pieces.next() {
                    fold.fold(column, piece, pieces.peek().is_none());
                }
            }
            fold.end_row(fields.len());
        }
        assert_eq!(fold.take(), alone, "runs of {run}");
        assert_eq!(fold.take(), BlockCensus::new(3), "a take leaves nothing folded");
    }
}

/// **An observer is told the tier the census found each field past**
/// (`docs/design/decisions.md`, "D169"), once and with its last bytes: over
/// every row below handed over whole, one holding an array and one holding
/// none, and a run at a time, each field the census counts and no other.
#[test]
fn an_observer_is_told_the_tier_the_census_found() {
    use UnrepresentableTier::{Engine, Format};
    let observed = || {
        Recorder::new(Position::in_file(0), FileLine::FIRST)
            .with_census(3, Arc::new(Infs))
            .with_observer(Box::new(Rows::default()))
    };
    let past = [(0, 0, Format), (0, 1, Engine), (1, 1, Engine), (8, 0, Format)];
    let told = |mut recorder: Recorder, label: &str| {
        let observer = recorder.observer.take().expect("an observer");
        let rows = observer.into_any().downcast::<Rows>().expect("these rows");
        assert_eq!(rows.tiers, past, "{label}");
        let counts = census_of(recorder).unrepresentable;
        let counted = [(2, 0), (0, 2), (0, 0)].map(|(f, e)| Unrepresentable::counted(f, e));
        assert_eq!(counts, counted, "{label}");
    };
    let mut held = observed();
    for raw in ROWS {
        held.row(0, raw);
    }
    told(held, "held");
    for run in 1..=12 {
        let mut streamed = observed();
        for raw in ROWS {
            streamed.begin_row(0);
            let fields: Vec<&[u8]> = split_fields(raw).collect();
            for (column, field) in fields.iter().enumerate() {
                let run = if streamed.holds(column) { field.len().max(1) } else { run };
                let mut bytes = *field;
                while bytes.len() > run {
                    streamed.fold(column, &bytes[..run], false);
                    bytes = &bytes[run..];
                }
                streamed.fold(column, bytes, true);
            }
            streamed.end_row(fields.len());
        }
        told(streamed, &format!("runs of {run}"));
    }
}

/// **A block read in pieces records what it would have read whole**: its
/// rows dealt out to pieces in file order and absorbed back answer the
/// census and the rows, each placed against the block's first data byte,
/// that one recorder handed every row does.
#[test]
fn pieces_absorbed_in_file_order_record_the_whole_block() {
    let data_offset = 100;
    let whole = || {
        Recorder::new(Position::in_file(data_offset), FileLine::FIRST)
            .with_census(3, Arc::new(Infs))
            .with_observer(Box::new(Rows::default()))
    };
    let mut serial = whole();
    let mut split = whole();
    let mut pieces = vec![split.piece(), split.piece(), split.piece()];
    let mut offset = data_offset;
    for (i, raw) in ROWS.into_iter().enumerate() {
        serial.row(offset, raw);
        let piece = i * pieces.len() / ROWS.len();
        pieces[piece].row(offset, raw);
        offset += raw.len() as u64 + 1;
    }
    for piece in pieces {
        split.absorb(piece);
    }
    let (serial_rows, split_rows) = (observed_rows(&mut serial), observed_rows(&mut split));
    assert_eq!(split_rows, serial_rows);
    assert_eq!(serial_rows.first().map(|(offset, _)| *offset), Some(0), "placed in the block");
    assert_eq!(census_of(split), census_of(serial));
}

/// The rows `recorder`'s observer was handed, taken out of it.
fn observed_rows(recorder: &mut Recorder) -> Vec<(u64, Vec<Vec<u8>>)> {
    let observer = recorder.observer.take().expect("an observer");
    let rows = observer.into_any().downcast::<Rows>().expect("these rows");
    let taken = rows.rows.clone();
    recorder.observer = Some(rows as Box<dyn BlockObserver>);
    taken
}

/// **A run's row hands the fields PostgreSQL refuses to assign to its
/// observer as such**, by their places in the row, and every other field as
/// a held row's, then its tuple's place and each field's offset in the
/// block; the census folds every field as written. **A statement's end is
/// handed over by its `;` line's LFs past the block's**, and answers the
/// observer's refusal, none here.
#[test]
fn a_run_row_hands_its_refused_fields_over_as_such() {
    let observed = || {
        let recorder = Recorder::new(Position::in_file(10), FileLine::FIRST.after(4));
        recorder.with_census(3, Arc::new(Infs)).with_observer(Box::new(Rows::default()))
    };
    let (mut run, mut copy) = (observed(), observed());
    // Each row's offset, text, refused fields, place and fields' offsets.
    type RunRow<'a> = (u64, &'a [u8], &'a [usize], u64, [u64; 3]);
    let rows: [RunRow<'_>; 3] = [
        (10, b"1\tinf\t{1}", &[0, 2], 0, [11, 14, 19]),
        (20, b"inf\tx\t{2}", &[], 1, [21, 26, 29]),
        (30, b"2\t3\t4", &[1], 0, [31, 33, 35]),
    ];
    for (offset, raw, refused, place, fields) in rows {
        run.run_row((offset, place, &fields), raw, refused);
        copy.row(offset, raw);
    }
    run.end_statement(&header(), FileLine::FIRST.after(7), false).expect("nothing refuses");
    let observer = run.observer.take().expect("an observer");
    let rows = observer.into_any().downcast::<Rows>().expect("these rows");
    assert_eq!(rows.refused, [(0, 0), (0, 2), (20, 1)]);
    assert_eq!(rows.placed, [(0, vec![1, 4, 9]), (1, vec![11, 16, 19]), (0, vec![21, 23, 25])]);
    assert_eq!(rows.ended, [3]);
    assert_eq!(rows.rows, observed_rows(&mut copy), "each field handed over once");
    run.observer = Some(rows as Box<dyn BlockObserver>);
    assert_eq!(census_of(run), census_of(copy));
}

/// A recorded row is each field's text, its `COPY` escapes undone and a
/// NULL `None`.
#[test]
fn a_recorded_row_undoes_copy_escapes() {
    let mut recorder = Recorder::new(Position::in_file(0), FileLine::FIRST).with_rows();
    recorder.row(0, b"a\\tb\t\\N\tc\\\\d");
    let record = recorder.finish(&header(), 1, 0, None).expect("nothing refuses");
    let rows = record.recorded_rows.expect("rows recorded").rows;
    assert_eq!(rows, [vec![Some("a\tb".to_owned()), None, Some("c\\d".to_owned())]]);
}

/// An observer gathering one group holding every row it is handed.
#[derive(Default)]
struct Counts {
    rows: u64,
}

impl RowObserver for Counts {
    fn holds(&self, _column: usize) -> bool {
        false
    }

    fn begin_row(&mut self, _offset: u64) {
        self.rows += 1;
    }

    fn fold(
        &mut self,
        _column: usize,
        _bytes: &[u8],
        _ends: bool,
        _tier: Option<UnrepresentableTier>,
    ) {
    }

    fn refused(&mut self, _column: usize, _field: &[u8]) {}

    fn end_row(&mut self, _fields: usize) {}

    fn place_tuple(&mut self, _place: u64, _field: &dyn Fn(usize) -> u64) {}

    fn end_statement(&mut self, _end_lines: u64, _vertical_tab: bool) -> Option<FieldRefusal> {
        None
    }

    fn reads_statements(&mut self) {}

    fn forget_statement(&mut self) {}

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

impl BlockObserver for Counts {
    fn close(self: Box<Self>, end: u64) -> BlockObserved {
        let statistics = BlockStatistics {
            group_size: end.max(1),
            sizing: GroupSizing::Stated,
            groups: vec![RowGroup { rows: self.rows, bytes: end }],
            columns: vec![None; 3],
        };
        BlockObserved {
            gathered: BlockGathered::Gathered(statistics),
            ignored_refusals: None,
            vertical_tab_refusals: None,
            checked_in_full: false,
        }
    }

    fn piece(&self) -> Box<dyn RowObserver> {
        Box::new(Counts::default())
    }

    fn absorb(&mut self, later: Box<dyn RowObserver>) {
        self.rows += later.into_any().downcast::<Counts>().expect("a piece of these counts").rows;
    }

    fn absorb_run(&mut self, later: Box<dyn RowObserver>, _join: PieceJoin) {
        self.absorb(later);
    }

    /// What it went past, as the rows it was handed, told to and in a
    /// statement holding a `\v` alike, so a test sees the observer was asked.
    fn discard(self: Box<Self>) -> (Option<IgnoredRefusals>, Option<IgnoredRefusals>) {
        let first = |column| FieldRefusal {
            offset: 0,
            line: self.rows,
            statement: None,
            column,
            declared_type: String::new(),
            value: None,
        };
        let mut held = None;
        IgnoredRefusals::add(&mut held, first(0));
        (held.clone(), held)
    }
}

/// A recorder gathering the block, handed `ROWS` but the last.
fn gathering_all_but_one() -> Recorder {
    let mut recorder = Recorder::new(Position::in_file(0), FileLine::FIRST)
        .with_census(3, Arc::new(Infs))
        .with_observer(Box::new(Counts::default()));
    for raw in &ROWS[..ROWS.len() - 1] {
        recorder.row(0, raw);
    }
    recorder
}

/// **A gathered block holds every row its scanner counted**: a recorder
/// finishes the rows it was handed, and in a debug build fails one the
/// scanner counted past them, a row no host handed on.
#[test]
fn a_gathered_block_holds_the_rows_it_was_handed() {
    let handed = ROWS.len() as u64 - 1;
    let record =
        gathering_all_but_one().finish(&header(), handed, 0, None).expect("nothing refuses");
    assert_eq!(record.statistics.expect("gathered").groups[0].rows, handed);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "a gathered block's groups hold every row its scanner counted")]
fn a_row_counted_and_never_handed_fails_the_close() {
    let counted = ROWS.len() as u64;
    let _ = gathering_all_but_one().finish(&header(), counted, 0, None);
}

/// **A gathered block is censused**, its groups counting the values past a
/// tier by what the census found: in a debug build one that is not fails its
/// close, where it would count none.
#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "a gathered block is censused")]
fn a_block_gathered_without_a_census_fails_the_close() {
    let recorder = Recorder::new(Position::in_file(0), FileLine::FIRST)
        .with_observer(Box::new(Counts::default()));
    let _ = recorder.finish(&header(), 0, 0, None);
}

/// **A run a read could contradict keeps only what its observer went past**,
/// finished short of the rows its scanner counted without failing the close
/// (`docs/design/decisions.md`, "D182"): its census, statistics and rows are
/// dropped, and it is never checked in full.
#[test]
fn a_run_finished_unkept_keeps_only_what_it_went_past() {
    let recorder = gathering_all_but_one().with_rows();
    let record = recorder.finish_unkept();
    let went_past = record.ignored_refusals.as_deref().expect("the observer was asked");
    assert_eq!(went_past.columns[0].first.line, ROWS.len() as u64 - 1);
    assert_eq!(record.vertical_tab_refusals.as_deref(), Some(went_past), "kept apart");
    let kept = (&record.census, &record.statistics, &record.recorded_rows);
    assert_eq!(kept, (&None, &None, &None));
    assert!(!record.checked_in_full);
}
