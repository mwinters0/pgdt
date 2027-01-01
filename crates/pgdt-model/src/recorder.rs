//! **What a pass records of one `COPY` block's rows, in one place**: its
//! census and unrepresentable count, its observer and, for TimescaleDB's
//! catalog, its rows as text — each part fed the fields it reads of a row
//! from one split of a held row, or from the runs a streaming reader hands
//! over, which never reach a recorder holding rows as text — and
//! the block's record finished from them at its close
//! (`docs/design/decisions.md`, "D169").

use std::sync::Arc;

use pgdt_core::internal::StatisticsScope;
use pgdt_core::{BlockHeader, Position, Result, split_fields};

use crate::block::{CensusFold, FieldCount, Reach};
use crate::statistics::{BlockObserver, FieldRefusalExt, PieceJoin, RowObserver};
use crate::timescaledb::{RecordedRows, recorded_field};
use crate::{BlockGathered, BlockRecord, FieldRefusal, FileLine, LongestLine};

/// **Records one `COPY` block's rows, or one piece's**, into every part the
/// pass asked of it: the census and unrepresentable count, the block's
/// observer and its rows as text — any of them, or none.
///
/// **A held row is split once** ([`Self::row`]), each field handed to every
/// part recording it, as a streamed row's runs are ([`Self::fold`]) — D28's
/// rule on the recording path — and its tier is tested once, by the census,
/// which the observer is told ([`RowObserver::fold`]). A pass holds the
/// block's recorder, `Recorder<dyn BlockObserver>`, from its `CopyStart` to
/// its `CopyEnd`, and [`Self::finish`]es it into the block's record; a leader
/// splitting the block hands each piece one [`Self::piece`] made, a
/// `Recorder<dyn RowObserver>`, and [`Self::absorb`]s them in file order.
/// Which of the two a recorder is, its type says: a piece's can neither finish
/// nor split. One type generic over its observer rather than two composing a
/// shared row part, a piece's recorder holding each field as a block's does.
pub struct Recorder<O: ?Sized = dyn BlockObserver> {
    /// The block's first data byte, which its observer places a row against.
    data: Position,
    /// The line its header begins on, its address's, which an `INSERT` run's
    /// refusal counts its statement's `;` line from.
    line: FileLine,
    /// The census and unrepresentable count, for a block at the data level
    /// (`docs/design/decisions.md`, "D35", "D96").
    census: Option<CensusFold>,
    /// The rows as text, for a block whose rows a pass records
    /// (`docs/design/decisions.md`, "D133"): never a piece's, the leader
    /// reading such a block itself.
    rows: Option<RecordedRows>,
    /// The statistics observer, where the pass gathers or checks the block.
    observer: Option<Box<O>>,
}

impl Recorder {
    /// A recorder of the block whose first data byte is at `data`
    /// and whose header begins on `line`, recording nothing until told.
    pub fn new(data: Position, line: FileLine) -> Self {
        Self { data, line, census: None, rows: None, observer: None }
    }

    /// Census the block's rows, `width` columns wide, and count their
    /// unrepresentable values against `counter`.
    pub fn with_census(mut self, width: usize, counter: Arc<dyn FieldCount>) -> Self {
        self.census = Some(CensusFold::new(width, counter));
        self
    }

    /// Hand every row to `observer`, whose close is the block's statistics.
    pub fn with_observer(mut self, observer: Box<dyn BlockObserver>) -> Self {
        self.observer = Some(observer);
        self
    }

    /// Record the block's rows as text, which holds every row whole
    /// ([`Self::holds_rows`]).
    pub fn with_rows(mut self) -> Self {
        self.rows = Some(RecordedRows::default());
        self
    }

    /// **Its rows are an `INSERT` run's tuples**, read statement by
    /// statement, its observer told so before the first
    /// ([`RowObserver::reads_statements`]).
    pub fn with_statements(mut self) -> Self {
        if let Some(observer) = &mut self.observer {
            observer.reads_statements();
        }
        self
    }

    /// A recorder for a piece of this block: a census as wide, counted
    /// alike, and a piece of its observer, recording no row as text — a
    /// block recording its rows is never split.
    pub fn piece(&self) -> Recorder<dyn RowObserver> {
        debug_assert!(self.rows.is_none(), "a block recording its rows is read whole (D133)");
        Recorder {
            data: self.data.clone(),
            line: self.line,
            census: self.census.as_ref().map(CensusFold::fresh),
            rows: None,
            observer: self.observer.as_ref().map(|observer| observer.piece()),
        }
    }

    /// Fold `later`, made by [`Self::piece`] and handed rows that all follow
    /// every row this recorder has been handed, into this one.
    pub fn absorb(&mut self, later: Recorder<dyn RowObserver>) {
        if let (Some(census), Some(later)) = (&mut self.census, &later.census) {
            census.absorb(later);
        }
        if let (Some(observer), Some(later)) = (&mut self.observer, later.observer) {
            observer.absorb(later);
        }
    }

    /// **A recorder for a piece of this `INSERT` run**, which numbers its
    /// lines from `line` ([`Self::end_piece_statement`]): a piece of it as
    /// [`Self::piece`] makes one, its observer reading statements as this
    /// one's does (`docs/design/decisions.md`, "D197").
    pub fn run_piece(&self, line: FileLine) -> Recorder<dyn RowObserver> {
        Recorder { line, ..self.piece() }
    }

    /// **Fold `later`, made by [`Self::run_piece`] and handed tuples that
    /// all follow every tuple this recorder has been handed**, standing in
    /// the run as `join` says ([`BlockObserver::absorb_run`]). The statement
    /// in flight it joins is this recorder's to end
    /// ([`Self::end_statement`]).
    pub fn absorb_run(&mut self, later: Recorder<dyn RowObserver>, join: PieceJoin) {
        if let (Some(census), Some(later)) = (&mut self.census, &later.census) {
            census.absorb(later);
        }
        if let (Some(observer), Some(later)) = (&mut self.observer, later.observer) {
            observer.absorb_run(later, join);
        }
    }

    /// **Close the block into its record**: `row_count` rows, its terminator
    /// at file offset `terminator_offset`, and `longest_line` — both the
    /// scanner's, which sees every row whether or not anything records it.
    /// The observer is closed, inside a statistics scope as what it frees was
    /// allocated (`pgdt_core::instrument`).
    ///
    /// **A gathered block's groups hold its `row_count` rows**, asserted in a
    /// debug build: a row the scanner counted and no host handed here fails
    /// every host's tests (`docs/design/decisions.md`, "D169"). **It is censused**,
    /// asserted beside it: its groups count values past a tier by what the
    /// census found ([`RowObserver::fold`]), and none without one.
    ///
    /// **A block whose observer met a field PostgreSQL refuses fails**, with
    /// [`pgdt_core::Error::FieldRefused`] naming `header`'s table and column
    /// ([`pgdt_core::Error::NullRefused`] where the field is a NULL),
    /// so a pass pushes no span for it (`roadmap.md`, "A literal is
    /// guaranteed in `*_out`'s form and never read past `*_in`'s"). An
    /// `INSERT` run's has failed as its statement closed
    /// ([`Self::end_statement`]).
    pub fn finish(
        self,
        header: &BlockHeader,
        row_count: u64,
        terminator_offset: u64,
        longest_line: Option<LongestLine>,
    ) -> Result<BlockRecord> {
        let mut record = BlockRecord {
            row_count,
            census: self.census.map(|mut census| census.take()),
            recorded_rows: self.rows.map(Box::new),
            longest_line,
            ..BlockRecord::default()
        };
        if let Some(observer) = self.observer {
            // Shared (`docs/design/decisions.md`, "D34"); a block that
            // declined records the allowance instead (D85). The `Arc` is
            // sealed inside the scope too, its allocation being part of what
            // the account retains.
            let _attributed = StatisticsScope::enter();
            let observed = observer.close(terminator_offset - self.data.offset());
            match observed.gathered {
                BlockGathered::Gathered(statistics) => {
                    debug_assert_eq!(
                        statistics.groups.iter().map(|group| group.rows).sum::<u64>(),
                        row_count,
                        "{}: a gathered block's groups hold every row its scanner counted",
                        header.table
                    );
                    debug_assert!(
                        record.census.is_some(),
                        "{}: a gathered block is censused, its groups counting by its tiers",
                        header.table
                    );
                    record.statistics = Some(Arc::new(statistics));
                }
                BlockGathered::Declined { allowance } => {
                    record.statistics_declined = Some(allowance);
                }
                BlockGathered::Refused(refusal) => {
                    return Err(refusal.into_error(header, &self.data, self.line.get()));
                }
                BlockGathered::Checked => {}
            }
            record.ignored_refusals = observed.ignored_refusals.map(Box::new);
            record.vertical_tab_refusals = observed.vertical_tab_refusals.map(Box::new);
            record.checked_in_full = observed.checked_in_full;
        }
        Ok(record)
    }

    /// **Close an `INSERT` run a read could contradict into what it keeps**:
    /// nothing it recorded but the fields its observer went past, told to
    /// ignore them or in a statement holding a `\v`
    /// ([`BlockObserver::discard`]) — no census, statistics or rows, and
    /// never checked in full, though every row it was handed was checked
    /// (`docs/design/decisions.md`, "D182"). Its refusals were raised, kept
    /// or forgotten as their statements ended.
    pub fn finish_unkept(self) -> BlockRecord {
        let (ignored, vertical_tab) = match self.observer {
            Some(observer) => {
                let _attributed = StatisticsScope::enter();
                observer.discard()
            }
            None => (None, None),
        };
        BlockRecord {
            ignored_refusals: ignored.map(Box::new),
            vertical_tab_refusals: vertical_tab.map(Box::new),
            ..BlockRecord::default()
        }
    }
}

impl<O: ?Sized + RowObserver> Recorder<O> {
    /// The block's first data byte.
    pub fn data_offset(&self) -> u64 {
        self.data.offset()
    }

    /// Whether any part folds a row's fields — the census or the observer —
    /// so a reader streaming a row hands its runs here.
    pub fn folds(&self) -> bool {
        self.census.is_some() || self.observer.is_some()
    }

    /// Whether an observer folds the block's rows, to gather statistics of them
    /// or to check them.
    pub fn observes(&self) -> bool {
        self.observer.is_some()
    }

    /// Whether every row must reach [`Self::row`] whole: a block recording
    /// its rows as text, which no run of a field can be.
    pub fn holds_rows(&self) -> bool {
        self.rows.is_some()
    }

    /// Whether column `column`'s field is wanted whole by any part folding
    /// it: its reader then holds it and hands it over once, as its last
    /// bytes.
    pub fn holds(&self, column: usize) -> bool {
        self.census.as_ref().is_some_and(|census| census.holds(column))
            || self.observer.as_ref().is_some_and(|observer| observer.holds(column))
    }

    /// **One row held whole**, its first byte at file offset `offset` and
    /// `raw` the still-escaped line without its terminator: split once, each
    /// field handed to every part.
    ///
    /// **The census reads a row holding no array only through its last
    /// tested column, and only those columns' tiers** (`CensusFold::reach`),
    /// whatever else reads the row; where nothing else does, the row is
    /// split only that far — not at all where no column is tested.
    pub fn row(&mut self, offset: u64, raw: &[u8]) {
        self.split_row(offset, raw, &[]);
    }

    /// **One `INSERT` run's row held whole**, as [`Self::row`], but for each
    /// field `refused` indexes, which PostgreSQL refuses to assign to its
    /// column (`pgdt_dump::RunRow::refused`): handed to the observer as
    /// such ([`RowObserver::refused`]), never as a value of its type. The
    /// census folds it as written. Its tuple is `place` tuples into its
    /// statement and each field at the file offset `fields` gives, which the
    /// observer places what its row met by ([`RowObserver::place_tuple`]).
    pub fn run_row(
        &mut self,
        (offset, place, fields): (u64, u64, &[u64]),
        raw: &[u8],
        refused: &[usize],
    ) {
        self.split_row(offset, raw, refused);
        if let Some(observer) = &mut self.observer {
            let data_offset = self.data.offset();
            observer.place_tuple(place, &|column| fields[column] - data_offset);
        }
    }

    /// **The statement holding every run row since the last ends**, its `;`
    /// on `end`, the line psql numbers it: each refusal met in it named by
    /// that line, and the pass failing where the observer would stop at one,
    /// as a restore under `ON_ERROR_STOP` fails the statement
    /// (`docs/design/decisions.md`, "D183") — the error naming `header`'s
    /// table and column — but for a statement holding a `\v`
    /// (`vertical_tab`), whose refusals are kept as gone past
    /// ([`RowObserver::end_statement`]).
    pub fn end_statement(
        &mut self,
        header: &BlockHeader,
        end: FileLine,
        vertical_tab: bool,
    ) -> Result<()> {
        let Some(observer) = &mut self.observer else { return Ok(()) };
        match observer.end_statement(end.get() - self.line.get(), vertical_tab) {
            Some(refusal) => Err(refusal.into_error(header, &self.data, self.line.get())),
            None => Ok(()),
        }
    }

    /// **A statement of a run's piece ends**, as [`Self::end_statement`]
    /// ends one, its `;` on `end` as the piece numbers it: the refusal it
    /// raises answered rather than failing anything, its `;` line counted
    /// from the line the piece was entered on, so the run raises it only
    /// once the piece settles, and in file order
    /// (`docs/design/decisions.md`, "D197").
    pub fn end_piece_statement(
        &mut self,
        end: FileLine,
        vertical_tab: bool,
    ) -> Option<FieldRefusal> {
        let observer = self.observer.as_mut()?;
        observer.end_statement(end.get() - self.line.get(), vertical_tab)
    }

    /// **The statement holding every run row since the last is our
    /// shortfall**: what its rows met is forgotten by the observer
    /// ([`RowObserver::forget_statement`]), the rows after it read as before
    /// (`docs/design/decisions.md`, "D182").
    pub fn forget_statement(&mut self) {
        if let Some(observer) = &mut self.observer {
            observer.forget_statement();
        }
    }

    /// A row held whole, split once, each field to every part: `refused`
    /// indexes those the observer is handed as refused.
    fn split_row(&mut self, offset: u64, raw: &[u8], refused: &[usize]) {
        let census = self.census.as_ref().map(|census| census.reach(raw));
        let reach = match census {
            _ if self.observer.is_some() || self.rows.is_some() => usize::MAX,
            Some(Reach::Shaped) => usize::MAX,
            Some(Reach::Tested(fields)) => fields,
            None => return,
        };
        if reach == 0 {
            return;
        }
        if let Some(observer) = &mut self.observer {
            observer.begin_row(offset - self.data.offset());
        }
        let mut recorded = self.rows.as_ref().map(|_| Vec::new());
        let mut fields = 0;
        for (column, field) in split_fields(raw).take(reach).enumerate() {
            let tier = match (&mut self.census, census) {
                (Some(fold), Some(Reach::Shaped)) => fold.fold(column, field, true),
                (Some(fold), Some(Reach::Tested(fields))) if column < fields => {
                    fold.test(column, field)
                }
                _ => None,
            };
            if let Some(observer) = &mut self.observer {
                if !refused.is_empty() && refused.contains(&column) {
                    observer.refused(column, field);
                } else {
                    observer.fold(column, field, true, tier);
                }
            }
            if let Some(recorded) = &mut recorded {
                recorded.push(recorded_field(field));
            }
            fields = column + 1;
        }
        self.end_row(fields);
        if let (Some(rows), Some(recorded)) = (&mut self.rows, recorded) {
            rows.rows.push(recorded);
        }
    }

    /// A streamed row begins, its first byte at file offset `offset`, ahead
    /// of any of its fields' runs.
    pub fn begin_row(&mut self, offset: u64) {
        debug_assert!(self.rows.is_none(), "a recorded row is held whole");
        if let Some(observer) = &mut self.observer {
            observer.begin_row(offset - self.data.offset());
        }
    }

    /// The next `bytes` of field `column` of the row begun, `ends` where
    /// they are its last, to every part folding it.
    pub fn fold(&mut self, column: usize, bytes: &[u8], ends: bool) {
        let tier = self.census.as_mut().and_then(|census| census.fold(column, bytes, ends));
        if let Some(observer) = &mut self.observer {
            observer.fold(column, bytes, ends, tier);
        }
    }

    /// The row ends, `fields` wide, its last field's end folded already.
    pub fn end_row(&mut self, fields: usize) {
        if let Some(census) = &mut self.census {
            census.end_row(fields);
        }
        if let Some(observer) = &mut self.observer {
            observer.end_row(fields);
        }
    }
}

#[cfg(test)]
mod tests;
