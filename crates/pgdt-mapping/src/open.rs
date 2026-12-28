//! **A `COPY` block opened in one place**: what each pass records of a block
//! and how it reads one, stated as that pass's policy, and turned into the
//! block's [`Recorder`] here (`docs/design/decisions.md`, "D170") — and what
//! an `INSERT` run's columns are founded over ([`open_run`]), the size a
//! pass gathers it at ([`run_group_size`]) and what records its rows
//! ([`OpenRun`]).

use std::sync::Arc;

use pgdt_codec::internal::{bare_number, bit_string, counter_for};
use pgdt_core::{BlockHeader, Position, Result};
use pgdt_dump::internal::{DeclaredColumn, RunFold};
use pgdt_dump::{RunEnd, RunRow, RunStart, RunTuple, StatementEnd, Unwritten};
use pgdt_model::internal::{FieldRefusalExt, PieceJoin, Recorder, RowObserver};
use pgdt_model::{
    BlockRecord, BlockStatistics, DumpMetadata, FieldRefusal, FileLine, PostgresInvalidValues,
    timescaledb,
};

use crate::context::Gathering;
use crate::statistics::account::StatisticsAccount;
use crate::statistics::gather;
use crate::statistics::request::{StatisticsBackfill, StatisticsRequest};

/// What a mapping pass records of each block it maps
/// (`docs/design/decisions.md`, "D77").
#[derive(Clone, Copy)]
pub enum Pass<'a> {
    /// [`map_file`](crate::map_file)'s: each block at the level the request
    /// gives its table, censused where that is the data level, and its
    /// data-level columns gathered, every observer charging the account and
    /// treating a field its type's `*_in` refuses as the gathering says
    /// (`Gathering`).
    Parse(Gathering<'a>),
    /// A query's: every block censused, nothing gathered, whatever level a
    /// parse would have given it (`docs/design/decisions.md`, "D35").
    Query,
}

/// What a read of a block the map already holds observes: the read its
/// caller decided to make, which the open turns into the block's observer.
#[derive(Clone, Copy)]
pub enum Reread<'a> {
    /// A back-fill's read gathering the plan's columns at its size
    /// (`StatisticsRequest::backfill`), charging the gathering's account,
    /// a field its type's `*_in` refuses met as the gathering says.
    Gathers(&'a StatisticsBackfill, Gathering<'a>),
    /// A back-fill's read gathering nothing and checking every field, as a
    /// strict parse does, for a block no strict parse checked
    /// (`docs/design/decisions.md`, "D103").
    Checks(Gathering<'a>),
    /// A query's census of a block mapped at the metadata level, observing
    /// nothing (`docs/design/decisions.md`, "D35").
    Censuses,
}

/// **What a pass records of each block it opens**, and so how it reads one:
/// the passes' differences as data, each the pass's own business.
pub enum Policy<'a> {
    /// A forward pass mapping the block, as `pass` says: [`Pass::Parse`]
    /// censuses it by its level and attaches the observer its request and
    /// mode give it, [`Pass::Query`] censuses it and gathers nothing. Both
    /// record TimescaleDB's catalog's rows, reading such a block on the
    /// pass's own loop, never offering it to the interior
    /// (`docs/design/decisions.md`, "D133").
    Maps(Pass<'a>),
    /// A block the map holds, read again: censused, observed as the read
    /// says — a back-fill's gatherer or checker, or nothing — its rows
    /// recorded by the passes that map it and never here (D133), and a `COPY`
    /// block offered to the interior first.
    Rereads(Reread<'a>),
    /// The eager pass `map_file` is held to, a fixture's: every block
    /// censused, nothing observed, TimescaleDB's catalog's rows recorded
    /// (D133), and read serially, never offered to the interior.
    Eager,
}

/// A block as [`open`] answers it: its recorder, and how the pass reads it.
pub struct OpenBlock {
    /// What records the block's rows, from its `CopyStart` to its `CopyEnd`.
    pub recorder: Recorder,
    /// Whether a row outgrowing its chunk is streamed
    /// (`pgdt_dump::ChunkEvents::stream_rows`): not where the recorder holds
    /// every row whole ([`Recorder::holds_rows`]).
    pub streams: bool,
    /// Whether the block's rows are offered to the interior split
    /// (`crate::interior::scan_region`).
    pub offers_interior: bool,
}

/// **Open the block whose `COPY` header is `header`, on `line`, and whose
/// first data byte is at `data`** under `policy`: its census counted against the
/// DDL `metadata` states for it in `database`, its observer attached, its
/// rows recorded where the policy says, and whether it streams and is
/// offered to the interior derived from what it records, the eager pass
/// offering none.
pub fn open(
    header: &BlockHeader,
    (data, line): (Position, FileLine),
    metadata: Option<&DumpMetadata>,
    database: Option<&str>,
    policy: Policy<'_>,
) -> OpenBlock {
    let serial = matches!(policy, Policy::Eager);
    let (census, observer, records) = match policy {
        Policy::Maps(Pass::Query) | Policy::Eager => {
            (true, None, timescaledb::records_rows(header))
        }
        // A block no request tracks is observed too under
        // `PostgresInvalidValues::Strict`, to check its fields.
        Policy::Maps(Pass::Parse(gathering)) => (
            gathering.request.tracked_columns(header).is_some(),
            gather::observer_for(
                gathering.request,
                header,
                metadata,
                database,
                gathering.account,
                gathering.invalid,
            ),
            timescaledb::records_rows(header),
        ),
        Policy::Rereads(Reread::Gathers(plan, gathering)) => {
            let (account, invalid) = (gathering.account, gathering.invalid);
            let observer =
                gather::observer_tracking(plan, header, metadata, database, account, invalid);
            (true, Some(observer), false)
        }
        Policy::Rereads(Reread::Checks(gathering)) => {
            (true, Some(gather::checker(header, metadata, database, gathering.account)), false)
        }
        Policy::Rereads(Reread::Censuses) => (true, None, false),
    };
    let mut recorder = Recorder::new(data, line);
    if census {
        let counter = counter_for(header, metadata, database);
        recorder = recorder.with_census(header.columns.len(), counter);
    }
    if let Some(observer) = observer {
        recorder = recorder.with_observer(observer);
    }
    if records {
        recorder = recorder.with_rows();
    }
    // A block whose rows are counted, censused and observed holds none of
    // them: a row outgrowing its chunk is streamed, its census and its
    // observer holding only the fields they read whole.
    let streams = !recorder.holds_rows();
    let offers_interior = !records && !serial;
    OpenBlock { recorder, streams, offers_interior }
}

/// **What opens a block under a pass's policy, on any thread**: [`open`]
/// under [`Policy::Maps`] or [`Policy::Rereads`], what the policy borrows
/// owned, so a job a reader runs on a thread of its own opens there the block
/// a run's first tuple opens (`docs/design/decisions.md`, "D281").
#[derive(Clone)]
pub(crate) struct Opener(Arc<OpenFn>);

/// A [`Gathering`]'s request and account, held so an [`Opener`] lends it
/// wherever it opens a block.
struct HeldGathering {
    request: StatisticsRequest,
    account: Arc<StatisticsAccount>,
    invalid: PostgresInvalidValues,
}

impl HeldGathering {
    fn of(gathering: Gathering<'_>) -> Self {
        let (request, invalid) = (gathering.request.clone(), gathering.invalid);
        Self { request, account: Arc::clone(gathering.account), invalid }
    }

    fn lent(&self) -> Gathering<'_> {
        Gathering { request: &self.request, account: &self.account, invalid: self.invalid }
    }
}

/// [`Opener`]'s open: a block's header, where its data begins and its line,
/// and the metadata and database it is opened against.
type OpenFn = dyn Fn(&BlockHeader, (Position, FileLine), Option<&DumpMetadata>, Option<&str>) -> OpenBlock
    + Send
    + Sync;

/// What opens a block of a run its reader reads on a thread of its own:
/// [`Opener::within`] the metadata and database the run is read against.
pub(crate) type Opening =
    Arc<dyn Fn(&BlockHeader, (Position, FileLine)) -> OpenBlock + Send + Sync>;

impl Opener {
    /// [`open`] under [`Policy::Maps`] of `pass`, its gathering's request
    /// and account held here.
    pub(crate) fn maps(pass: Pass<'_>) -> Self {
        let held = match pass {
            Pass::Query => None,
            Pass::Parse(gathering) => Some(HeldGathering::of(gathering)),
        };
        Self(Arc::new(move |header, at, metadata, database| {
            let pass = held.as_ref().map_or(Pass::Query, |held| Pass::Parse(held.lent()));
            open(header, at, metadata, database, Policy::Maps(pass))
        }))
    }

    /// [`open`] under [`Policy::Rereads`] of `reread`, its plan and its
    /// gathering's request and account held here.
    pub(crate) fn rereads(reread: Reread<'_>) -> Self {
        let (plan, held) = match reread {
            Reread::Gathers(plan, gathering) => {
                (Some(plan.clone()), Some(HeldGathering::of(gathering)))
            }
            Reread::Checks(gathering) => (None, Some(HeldGathering::of(gathering))),
            Reread::Censuses => (None, None),
        };
        Self(Arc::new(move |header, at, metadata, database| {
            let reread = match (&plan, &held) {
                (Some(plan), Some(held)) => Reread::Gathers(plan, held.lent()),
                (None, Some(held)) => Reread::Checks(held.lent()),
                _ => Reread::Censuses,
            };
            open(header, at, metadata, database, Policy::Rereads(reread))
        }))
    }

    /// Opens a block as `open` does: a test's, recording what it is told to.
    #[cfg(test)]
    pub(crate) fn new(
        open: impl Fn(&BlockHeader, (Position, FileLine)) -> OpenBlock + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(move |header, at, _, _| open(header, at)))
    }

    /// The block whose header is `header` opened, its data beginning at
    /// `at`, against `metadata`'s DDL for `database`.
    pub(crate) fn open(
        &self,
        header: &BlockHeader,
        at: (Position, FileLine),
        metadata: Option<&DumpMetadata>,
        database: Option<&str>,
    ) -> OpenBlock {
        (self.0)(header, at, metadata, database)
    }

    /// What opens a block against `metadata`'s DDL for `database`.
    pub(crate) fn within(
        &self,
        metadata: Option<Arc<DumpMetadata>>,
        database: Option<String>,
    ) -> Opening {
        let opener = Arc::clone(&self.0);
        Arc::new(move |header, at| opener(header, at, metadata.as_deref(), database.as_deref()))
    }
}

/// **What the `INSERT` run of `table` declares**, `table` qualified as the
/// DDL's keys spell it: each of its columns as `metadata` declares it in
/// `database`, classed for a bare number and a bit-string constant by its
/// declared type, which the scanner founds the run's columns over at its
/// first tuple (`pgdt_dump::ChunkEvents::declare_run`) — `None` where the DDL
/// declares no such table.
pub fn open_run(
    table: &str,
    metadata: Option<&DumpMetadata>,
    database: Option<&str>,
) -> Option<Vec<DeclaredColumn>> {
    let ddl = metadata?.database(database).filter(|ddl| ddl.tables.contains_key(table))?;
    let declared = ddl.declared_columns(table).into_iter().map(|column| DeclaredColumn {
        name: column.name.clone(),
        generated: column.generated,
        class: bare_number(&column.declared_type, &ddl.types),
        bits: bit_string(&column.declared_type, &ddl.types),
    });
    Some(declared.collect())
}

/// **The group size `pass` gathers the `INSERT` run of `run`'s table at**, said
/// to the scanner before its first tuple (`pgdt_dump::ChunkEvents::gather_run`)
/// so each row group starts at a checkpoint (`docs/design/decisions.md`,
/// "D181"): a parse's where its request tracks the run — asked over
/// `declared`, the columns its DDL declares but a generated one, as the run's
/// header will list them, `run`'s own never asked, or, where the DDL declares
/// no such table, wherever the request gathers, the run's columns being
/// founded only at its first tuple, so such a run may be placed finer than it
/// is gathered and never coarser — and `None` for a pass gathering nothing.
pub fn run_group_size(
    run: &BlockHeader,
    declared: Option<&[DeclaredColumn]>,
    pass: Pass<'_>,
) -> Option<u64> {
    let Pass::Parse(gathering) = pass else { return None };
    let request = gathering.request;
    let tracked = match declared {
        Some(declared) => {
            let header = BlockHeader {
                schema: run.schema.clone(),
                table: run.table.clone(),
                columns: declared.iter().filter(|c| !c.generated).map(|c| c.name.clone()).collect(),
            };
            request.tracked_columns(&header).is_some()
        }
        None => request.gathers(),
    };
    tracked.then(|| request.gathered_size())
}

/// Whether `pass` gathers or checks the rows of an `INSERT` run it gathers at
/// `group_size` ([`run_group_size`]), as a `COPY` block's recorder says of its
/// own (`Recorder::observes`).
pub(crate) fn run_observed(group_size: Option<u64>, pass: Pass<'_>) -> bool {
    group_size.is_some() || matches!(pass, Pass::Parse(gathering) if gathering.strict())
}

/// **What records an `INSERT` run's rows**, from its `RunStart` to its
/// `RunEnd`, as a `COPY` block's [`Recorder`] records a block's
/// (`docs/design/decisions.md`, "D182"): opened by [`open`] under its pass's
/// policy once its header is known — at its first tuple written, whose
/// columns its run founded, or at its end for a run of none — and handed each
/// tuple's row at the tuple's offset, which a row group's window is counted
/// from as a checkpoint's is ("D181"), and each statement's end, where a
/// field of it PostgreSQL refuses fails the pass ("D183").
///
/// **A run holding our shortfall still checks every row it wrote**: a
/// statement a read cannot take as written is forgotten as it ends, what its
/// rows met with it, and the rows after it are recorded as before, so a field
/// PostgreSQL refuses fails the pass and one gone past is recorded wherever
/// it is; the run then keeps nothing else ([`Self::finish`]). **A statement
/// holding a `\v` is recorded as v17 reads it**, its rows kept as any
/// statement's and each field of it PostgreSQL refuses kept apart as gone
/// past, raising nothing ("D182").
pub struct OpenRun {
    /// The run's start: its table, its first byte, its data's, and its line.
    start: RunStart,
    /// Where that first byte is, in what its reader reads.
    data: Position,
    /// Its header and recorder, once opened.
    opened: Option<(BlockHeader, Recorder)>,
    /// Whether a tuple or statement of it is our shortfall, never a `\v`:
    /// its run keeps nothing a read could contradict.
    short: bool,
}

impl OpenRun {
    /// The run `start` opens, read in what `within` is in, recording nothing
    /// until its first row.
    pub fn new(start: &RunStart, within: &Position) -> Self {
        let data = within.at(start.offset);
        Self { start: start.clone(), data, opened: None, short: false }
    }

    /// Where its first byte is, which every position in it is made from.
    pub(crate) fn data(&self) -> &Position {
        &self.data
    }

    /// Where its block stands: its first data byte and the line it is on.
    fn at(&self) -> (Position, FileLine) {
        (self.data.clone(), self.start.line)
    }

    /// The header its rows are recorded under: its table, and `columns`.
    fn header(&self, columns: Vec<String>) -> BlockHeader {
        BlockHeader { schema: self.start.schema.clone(), table: self.start.table.clone(), columns }
    }

    /// **`tuple`'s row**, or why it has none: recorded, the recorder opened
    /// first where this is the run's first row, with `columns` — the run's,
    /// founded by now — and `open`, which opens a block under the pass's
    /// policy given its header and data offset. Each field the row says
    /// PostgreSQL refuses to assign reaches its observer as such
    /// ([`Recorder::run_row`]).
    ///
    /// **Where this opened the recorder, whether it reads a run's rows**: it
    /// folds or holds them, or else its scanner need write none, only check
    /// each (`pgdt_dump::ChunkEvents::write_run_rows`;
    /// `docs/design/decisions.md`, "D193"), a tuple checked and not refused
    /// then having no row to hand here. `None` for every other tuple.
    pub fn tuple(
        &mut self,
        tuple: &RunTuple,
        row: std::result::Result<RunRow<'_>, Unwritten>,
        columns: impl FnOnce() -> Option<Vec<String>>,
        open: impl FnOnce(&BlockHeader, (Position, FileLine)) -> OpenBlock,
    ) -> Option<bool> {
        let Ok(row) = row else {
            self.short = true;
            return None;
        };
        let mut opened = None;
        if self.opened.is_none() {
            let header = self.header(columns().unwrap_or_default());
            let recorder = open(&header, self.at()).recorder.with_statements();
            opened = Some(recorder.folds() || recorder.holds_rows());
            self.opened = Some((header, recorder));
        }
        if let Some((_, recorder)) = &mut self.opened {
            let at = (tuple.offset, tuple.place, row.fields);
            recorder.run_row(at, row.raw, row.refused);
        }
        opened
    }

    /// **A statement of the run ends**: a field of it PostgreSQL refuses
    /// fails the pass here, named by `end`'s line, as a restore under
    /// `ON_ERROR_STOP` fails the statement (`docs/design/decisions.md`,
    /// "D183"), but in a statement holding a `\v`, where it is kept as gone
    /// past. A statement a read cannot take as written is our shortfall:
    /// what its rows met is forgotten, and the run keeps nothing ("D182").
    pub fn statement_end(&mut self, end: &StatementEnd) -> Result<()> {
        let Some((header, recorder)) = &mut self.opened else {
            self.short |= !end.read;
            return Ok(());
        };
        if !end.read {
            self.short = true;
            recorder.forget_statement();
            return Ok(());
        }
        recorder.end_statement(header, end.line, end.vertical_tab)
    }

    /// Whether a piece of the run can be recorded apart ([`Self::piece`]).
    pub(crate) fn records_pieces(&self) -> bool {
        self.opened.as_ref().is_some_and(|(_, recorder)| !recorder.holds_rows())
    }

    /// **A recorder of a piece of the run**, entered on `line` as the piece
    /// numbers its lines (`pgdt_dump::internal::RunPiece`): `None` until a
    /// tuple has opened its recorder, and for a run whose rows its pass
    /// records, which is read whole and never offered to the leader
    /// (`docs/design/decisions.md`, "D133", "D199").
    pub fn piece(&self, line: FileLine) -> Option<OpenRunPiece> {
        let (_, recorder) = self.opened.as_ref().filter(|(_, r)| !r.holds_rows())?;
        let (head, rest) = (recorder.run_piece(line), recorder.run_piece(line));
        Some(OpenRunPiece { head, rest, first: None, raised: None, short: false })
    }

    /// **Fold `piece`, the next of the run's in file order**, `fold` folding
    /// the pieces' answers ([`RunFold`]), entered on the piece's line and
    /// not yet handed its answers: the statement in flight it entered joined
    /// with what the pieces before met of it, and ended where the piece
    /// ended it, as [`Self::statement_end`] ends a statement, then its
    /// statements after that one, and the first field of them PostgreSQL
    /// refuses that a statement's end raised failing the pass here, so the
    /// run raises in file order (`docs/design/decisions.md`, "D197").
    pub fn absorb(&mut self, piece: OpenRunPiece, fold: &mut RunFold) -> Result<()> {
        let (before, entered) = fold.entered();
        let join = PieceJoin { before, lines: entered.get() - self.start.line.get() };
        self.short |= piece.short;
        let (_, recorder) = self.opened.as_mut().expect("a piece of an opened run");
        recorder.absorb_run(piece.head, join);
        let Some(first) = piece.first else { return Ok(()) };
        self.statement_end(&fold.statement_end(first))?;
        let (header, recorder) = self.opened.as_mut().expect("a piece of an opened run");
        recorder.absorb_run(piece.rest, PieceJoin { before: 0, ..join });
        let Some(mut raised) = piece.raised else { return Ok(()) };
        if let Some(at) = &mut raised.statement {
            at.end_lines += join.lines;
        }
        Err(raised.into_error(header, &self.data, self.start.line.get()))
    }

    /// **Close the run at `end` into what its pass recorded**, the record
    /// [`pgdt_dump::internal::Builder::on_run_end`] completes: the statement
    /// its end closed with no `;` ended first ([`Self::statement_end`]), and
    /// its recorder finished as a block's is, opened with `open` where no
    /// tuple opened it, so a run of no rows records what an empty block does.
    /// **A run holding an unwritten tuple or an unread statement keeps
    /// nothing but the fields its rows went past** ([`Recorder::finish_unkept`]),
    /// since a read refuses its table under any floor; nor does one listing
    /// no columns, which is no block. One holding a `\v` keeps what any run
    /// keeps, its rows read as v17 reads them, as every floor that reads it
    /// does ("D182").
    pub fn finish(
        mut self,
        end: &RunEnd,
        open: impl FnOnce(&BlockHeader, (Position, FileLine)) -> OpenBlock,
    ) -> Result<BlockRecord> {
        if let Some(unclosed) = &end.unclosed {
            self.statement_end(unclosed)?;
        }
        debug_assert!(!self.short || end.unread.is_some(), "a shortfall is its run's finding");
        if self.short || end.unread.is_some() {
            let unkept = self.opened.map(|(_, recorder)| recorder.finish_unkept());
            return Ok(unkept.unwrap_or_default());
        }
        let (header, recorder) = match self.opened {
            Some(opened) => opened,
            None => {
                let Some(columns) = end.columns.clone() else {
                    return Ok(BlockRecord::default());
                };
                let header = self.header(columns);
                let recorder = open(&header, self.at()).recorder;
                (header, recorder)
            }
        };
        // The run's end is its last line's, which its last row's ends.
        let record = recorder.finish(&header, end.row_count, end.end_offset, None)?;
        debug_assert!(
            record.statistics.as_deref().is_none_or(|statistics| groups_start_on(
                statistics,
                |row| end.checkpoints.iter().any(|checkpoint| checkpoint.row == row)
            )),
            "{}: each of a run's row groups starts at a checkpoint",
            header.table
        );
        Ok(record)
    }
}

/// **What records a piece of an `INSERT` run's tuples**, made by
/// [`OpenRun::piece`] and folded by [`OpenRun::absorb`]: each tuple and
/// statement end handed as the piece answers it, relative to its entry
/// (`docs/design/decisions.md`, "D194"), and two recorders, the first
/// reading the statement the piece was entered inside until its first
/// statement end — whose own end the run states only once the pieces before
/// are folded — and the second the rest, each statement it ends ended as
/// the run's serial read ends it but for the first refusal one raises, held
/// until the piece is folded (D197).
pub struct OpenRunPiece {
    head: Recorder<dyn RowObserver>,
    rest: Recorder<dyn RowObserver>,
    /// The piece's first statement end, as the piece answered it.
    first: Option<StatementEnd>,
    /// The first field PostgreSQL refuses that a statement after it raised.
    raised: Option<FieldRefusal>,
    /// Whether a tuple of it is our shortfall, or a statement after its
    /// first: [`OpenRun`]'s, as the serial read sets it.
    short: bool,
}

impl OpenRunPiece {
    /// **`tuple`'s row**, or why it has none, `tuple` as the piece answers
    /// it: recorded, as [`OpenRun::tuple`] records one.
    pub fn tuple(&mut self, tuple: &RunTuple, row: std::result::Result<RunRow<'_>, Unwritten>) {
        let Ok(row) = row else {
            self.short = true;
            return;
        };
        let recorder = if self.first.is_none() { &mut self.head } else { &mut self.rest };
        recorder.run_row((tuple.offset, tuple.place, row.fields), row.raw, row.refused);
    }

    /// **A statement of the piece ends**, `end` as the piece answers it: its
    /// first kept for [`OpenRun::absorb`] to end, and each after it ended
    /// as [`OpenRun::statement_end`] ends one, but for a refusal it raises,
    /// the first of which is held.
    pub fn statement_end(&mut self, end: &StatementEnd) {
        if self.first.is_none() {
            self.first = Some(*end);
            return;
        }
        if !end.read {
            self.short = true;
            self.rest.forget_statement();
            return;
        }
        let raised = self.rest.end_piece_statement(end.line, end.vertical_tab);
        self.raised = self.raised.take().or(raised);
    }
}

/// **Whether each of a run's row groups starts at a checkpoint**, which
/// `checkpoint` says of a row by its index: the first row of every group of
/// `statistics` holding any, the run's first excepted, which its header
/// resumes at ("D181").
pub fn groups_start_on(statistics: &BlockStatistics, checkpoint: impl Fn(u64) -> bool) -> bool {
    let mut row = 0;
    statistics.groups.iter().filter(|group| group.rows > 0).all(|group| {
        let first = row;
        row += group.rows;
        first == 0 || checkpoint(first)
    })
}

#[cfg(test)]
mod tests;
