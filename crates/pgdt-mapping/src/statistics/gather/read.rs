//! What every block observer reads a row's fields by, gathering or not: a
//! strict parse's check, a field handed over a run at a time, the rows
//! counted and the first refusal (`docs/design/decisions.md`, "D103",
//! "D138").

use std::sync::Arc;

use pgdt_codec::internal::FieldWalk;
use pgdt_core::internal::{PRINTOUT_ESCAPED_BYTES, StatisticsScope, printout_head};
use pgdt_model::internal::{IgnoredRefusalsExt, PieceJoin};
use pgdt_model::{FieldRefusal, IgnoredRefusals, StatementPlace, UnrepresentableTier};

use super::bounds::Refused;
use super::clip::{LONG_FIELD_HEAD, LongRead};
use super::column::ColumnGatherer;
use super::strict::FieldCheck;

/// **What gathers a field beside its check**: a block's or a piece's
/// columns ([`Groups`](super::gatherer::Groups)), or nothing, for the
/// strict checker (`()`). Each answer is `None` for a column it does not
/// gather, which is every column once it has stopped.
pub(super) trait Gather {
    /// What reads column `column`'s field past its head, as its runs go by.
    fn long(&self, column: usize) -> Option<LongRead>;

    /// Gather column `column`'s field held whole, past `tier` where the
    /// census found it past one: whether it is one PostgreSQL refuses and was
    /// gone past, or a refusal.
    fn observe(
        &mut self,
        column: usize,
        field: &[u8],
        tier: Option<UnrepresentableTier>,
    ) -> Option<Result<bool, Refused>>;

    /// [`Self::observe`] of a field `escaped` bytes long read past its head
    /// by `long`.
    fn observe_long(
        &mut self,
        column: usize,
        long: LongRead,
        escaped: usize,
        tier: Option<UnrepresentableTier>,
    ) -> Option<Result<bool, Refused>>;

    /// Gather column `column`'s field held whole as one PostgreSQL refuses
    /// to assign to it, whatever its text reads as: gone past, or a refusal.
    fn observe_refused(&mut self, column: usize, field: &[u8]) -> Option<Result<bool, Refused>>;

    /// Column `column`'s field just observed is one a strict check refused,
    /// which an `INSERT` run's statement goes past: kept out of every
    /// statistic a read could contradict, as a field gone past is.
    fn lose(&mut self, column: usize);

    /// The type column `column` is declared as, which a refusal names.
    fn declared_type(&self, column: usize) -> String;

    /// Free everything gathered, a field PostgreSQL refuses stopping the
    /// block.
    fn free(&mut self);
}

/// The strict checker gathers nothing.
impl Gather for () {
    fn long(&self, _: usize) -> Option<LongRead> {
        None
    }

    fn observe(
        &mut self,
        _: usize,
        _: &[u8],
        _: Option<UnrepresentableTier>,
    ) -> Option<Result<bool, Refused>> {
        None
    }

    fn observe_long(
        &mut self,
        _: usize,
        _: LongRead,
        _: usize,
        _: Option<UnrepresentableTier>,
    ) -> Option<Result<bool, Refused>> {
        None
    }

    fn observe_refused(&mut self, _: usize, _: &[u8]) -> Option<Result<bool, Refused>> {
        None
    }

    fn lose(&mut self, _: usize) {}

    fn declared_type(&self, _: usize) -> String {
        String::new()
    }

    fn free(&mut self) {}
}

/// **A block's rows as one observer reads them**, whatever it gathers: each
/// field checked before it is gathered, where a strict parse checks them —
/// and after a decline too — the field handed over a run at a time held as
/// far as its head, the rows counted, and the first field PostgreSQL
/// refuses, after which no field of a `COPY` block is read. **An `INSERT`
/// run's are read past every such field**, each held with its statement
/// as gone past, whose end raises the first, keeps them, or forgets them
/// ([`Self::end_statement`]; `docs/design/decisions.md`, "D182").
pub(super) struct Reader {
    /// What a strict parse checks every field by, one per column, where this
    /// observer checks them
    /// ([`PostgresInvalidValues::Strict`](pgdt_model::PostgresInvalidValues::Strict)).
    checks: Option<Arc<[Option<FieldCheck>]>>,
    /// Each walking column's walk ([`FieldCheck::walk`]), built at its first
    /// field and readied as each ends — outside every statistics scope, a
    /// check being no statistic, so built and freed alike unattributed.
    walks: Vec<Option<FieldWalk>>,
    /// Whether each column's field is handed over whole
    /// ([`RowObserver::holds`](pgdt_model::internal::RowObserver::holds)),
    /// fixed for the block whatever it stops, and shared with its pieces.
    holds: Arc<[bool]>,
    /// Where the row being folded starts, relative to the block's first data
    /// byte.
    row_offset: u64,
    /// The field being handed over a run at a time, between its first run
    /// and its last.
    run: Option<RunField>,
    /// The first field this observer met that PostgreSQL refuses, by its
    /// type's `*_in`, its column's `NOT NULL` or its assignment to the column,
    /// and was not told to go past:
    /// what it gathered is freed and no further field is read — but for an
    /// `INSERT` run's, read on and raised at its statement's end. A piece
    /// carries it into the block it is absorbed into.
    pub(super) refused: Option<FieldRefusal>,
    /// The fields PostgreSQL refuses, by type, `NOT NULL` or assignment, that
    /// this observer went past, told to ignore them. A piece's is
    /// folded into its block's, its first numbered past the block's rows, as
    /// a refusal is.
    ignored: Option<IgnoredRefusals>,
    /// The rows this observer has been handed, and, in a block, those of
    /// every piece it has absorbed, **counted past a decline**, a `COPY` piece's
    /// though not once it or the block has refused: a piece made before a decline can still refuse, and its
    /// line is numbered past every row before it ([`FieldRefusal::line`]).
    rows: u64,
    /// The columns whose first gone past the row begun made, which an
    /// `INSERT` run's tuple places ([`Self::place_tuple`]).
    unplaced: Vec<usize>,
    /// The columns whose first gone past a tuple of the statement in flight
    /// made, which its `;` names ([`Self::end_statement`]).
    unended: Vec<usize>,
    /// Whether its rows are an `INSERT` run's tuples, read statement by
    /// statement ([`Self::reads_statements`]).
    statements: bool,
    /// Whether a statement of such a run raises the first field PostgreSQL
    /// refuses that it holds: the run's observer was not told to ignore
    /// them.
    raises: bool,
    /// The fields the statement in flight went past, every one PostgreSQL
    /// refuses in a run's, held apart from [`Self::ignored`] until its end
    /// keeps them or forgets them ([`Self::forget_statement`]).
    statement: Option<IgnoredRefusals>,
    /// The fields PostgreSQL refuses that a run's statements holding a `\v`
    /// went past, whatever this observer was told
    /// ([`Self::end_statement`]).
    vertical_tab: Option<IgnoredRefusals>,
}

/// What [`Reader::absorb`] found of a piece.
pub(super) enum Absorbed {
    /// The block had refused already: the piece's rows all follow that one.
    Dropped,
    /// The piece refused, its line numbered past the block's rows, and the
    /// block had not: the block refuses with it.
    Refused(FieldRefusal),
    /// Neither refused: the piece's rows are counted, and what it gathered
    /// is the block's to fold in.
    Rows,
}

impl Reader {
    /// A block's reader, checking every field by `checks` where it is
    /// given, and holding whole each field `columns` or `checks` read
    /// whole ([`ColumnGatherer::reads_whole`], [`FieldCheck::holds`]).
    pub(super) fn new(
        checks: Option<Arc<[Option<FieldCheck>]>>,
        columns: &[Option<ColumnGatherer>],
    ) -> Self {
        let checked = checks.as_deref().unwrap_or_default();
        let width = columns.len().max(checked.len());
        let holds = (0..width)
            .map(|at| {
                let gathered = columns.get(at).and_then(Option::as_ref);
                let checked = checked.get(at).and_then(Option::as_ref);
                gathered.is_some_and(ColumnGatherer::reads_whole)
                    || checked.is_some_and(FieldCheck::holds)
            })
            .collect();
        Self::with(checks, holds, None)
    }

    fn with(
        checks: Option<Arc<[Option<FieldCheck>]>>,
        holds: Arc<[bool]>,
        refused: Option<FieldRefusal>,
    ) -> Self {
        Self {
            checks,
            walks: Vec::new(),
            holds,
            row_offset: 0,
            run: None,
            refused,
            ignored: None,
            rows: 0,
            unplaced: Vec::new(),
            unended: Vec::new(),
            statements: false,
            raises: false,
            statement: None,
            vertical_tab: None,
        }
    }

    /// The reader of a piece of this reader's block: the same checks and
    /// the same fields held whole, carrying a refusal already met — or, for
    /// an `INSERT` run's, reading statements as this one does, told the
    /// same, and carrying nothing, a refusal met in a statement being that
    /// statement's to raise (`docs/design/decisions.md`, "D197").
    pub(super) fn piece(&self) -> Self {
        let checks = self.checks.clone();
        if self.statements {
            let mut piece = Self::with(checks, Arc::clone(&self.holds), None);
            piece.reads_statements(self.raises);
            return piece;
        }
        Self::with(checks, Arc::clone(&self.holds), self.refused.clone())
    }

    pub(super) fn holds(&self, column: usize) -> bool {
        self.holds.get(column).copied().unwrap_or(false)
    }

    /// Whether this reader checks every field as a strict parse does.
    pub(super) fn checks_every_field(&self) -> bool {
        self.checks.is_some()
    }

    /// The fields gone past, told to ignore them, taken as the block closes.
    pub(super) fn take_ignored(&mut self) -> Option<IgnoredRefusals> {
        debug_assert!(self.statement.is_none(), "a run's every statement ends before it closes");
        self.ignored.take()
    }

    /// The fields a run's statements holding a `\v` went past, taken as the
    /// block closes.
    pub(super) fn take_vertical_tab(&mut self) -> Option<IgnoredRefusals> {
        self.vertical_tab.take()
    }

    /// **Its rows are an `INSERT` run's tuples**: every field PostgreSQL
    /// refuses is gone past and held with its statement until its end, which
    /// raises the first where this reader `raises` — what it was told — and
    /// the statement holds no `\v` (`docs/design/decisions.md`, "D182").
    /// What gathers a column then goes past such a field as an ignoring
    /// parse does, the caller says so to it.
    pub(super) fn reads_statements(&mut self, raises: bool) {
        self.statements = true;
        self.raises = raises;
    }

    /// Whether it has stopped reading fields: at a field PostgreSQL refuses
    /// in a `COPY` block, which fails its pass. A run's reads on: a later
    /// tuple of the statement may hold a `\v`, which keeps the refusal apart.
    pub(super) fn stopped(&self) -> bool {
        self.refused.is_some() && !self.statements
    }

    /// A row begins at `offset`: a field a row the file's end cut short left
    /// being handed over is dropped, and the row is counted.
    pub(super) fn begin_row(&mut self, offset: u64) {
        self.abandon_run();
        self.rows += 1;
        self.row_offset = offset;
        self.unplaced.clear();
    }

    /// A row ends, its last field folded already.
    pub(super) fn end_row(&self) {
        debug_assert!(self.run.is_none(), "a row ends with its last field");
    }

    /// The next `bytes` of field `column`, `ends` where they are its last, the
    /// field past `tier` where the census found it past one. `gather` is
    /// handed in and not held by the reader, which would be a saving resting
    /// on codegen (`docs/design/decisions.md`, "D108").
    pub(super) fn fold(
        &mut self,
        column: usize,
        bytes: &[u8],
        (ends, tier): (bool, Option<UnrepresentableTier>),
        gather: &mut impl Gather,
    ) {
        if self.stopped() {
            return;
        }
        if ends && self.run.is_none() {
            self.field(column, bytes, tier, gather);
        } else {
            self.field_run(column, bytes, (ends, tier), gather);
        }
    }

    /// **Field `column` of the row begun, held whole, is one PostgreSQL
    /// refuses to assign to its column** whatever its text reads as
    /// ([`RowObserver::refused`](pgdt_model::internal::RowObserver::refused)):
    /// refused where this reader checks every field, its column checked or
    /// not, the refusal being known without reading it — a run's gathering
    /// it as gone past — and otherwise as gathering its column answers —
    /// gone past, told to ignore it, or refused.
    pub(super) fn refused_field(&mut self, column: usize, field: &[u8], gather: &mut impl Gather) {
        if self.stopped() {
            return;
        }
        debug_assert!(self.run.is_none(), "a refused field is handed over whole");
        if let Some(checks) = self.checks.as_deref() {
            let (offset, line, value) = (self.row_offset, self.rows, printout_head(field));
            let refusal = match checks.get(column).and_then(Option::as_ref) {
                Some(check) => check.refusal(offset, line, column, value),
                None => {
                    let declared_type = gather.declared_type(column);
                    FieldRefusal { offset, line, statement: None, column, declared_type, value }
                }
            };
            let _attributed = StatisticsScope::enter();
            if self.statements {
                // Gathered as gone past, its column ignoring refusals.
                let _ = gather.observe_refused(column, field);
            }
            return self.met(column, refusal, false, gather);
        }
        let _attributed = StatisticsScope::enter();
        let Some(observed) = gather.observe_refused(column, field) else { return };
        self.observed(column, observed, gather, || printout_head(field));
    }

    /// **The row just ended is an `INSERT` run's tuple**, `place` tuples into
    /// its statement, `field` saying where each column's field is: the
    /// refusal it stopped at and each first it went past are placed, to be
    /// named by their statement's `;` (`docs/design/decisions.md`, "D183").
    pub(super) fn place_tuple(&mut self, place: u64, field: &dyn Fn(usize) -> u64) {
        let placed = |column| StatementPlace { field: field(column), place, end_lines: 0 };
        if let Some(refusal) = &mut self.refused
            && refusal.statement.is_none()
        {
            refusal.statement = Some(placed(refusal.column));
        }
        for column in self.unplaced.drain(..) {
            let held = if self.statements { &mut self.statement } else { &mut self.ignored };
            if let Some(first) = held.as_mut().and_then(|held| held.first_mut(column)) {
                first.statement = Some(placed(column));
                self.unended.push(column);
            }
        }
    }

    /// **The statement holding every tuple placed since the last ends**, its
    /// `;` `end_lines` LFs into the block, or into a piece of it: the first refusal it would stop at
    /// and each first gone past in it are named by that line, and the
    /// refusal is answered ("D183"). What it went past is kept with the
    /// block's — a column's first staying the earliest — apart where it holds
    /// a `\v` (`vertical_tab`), which raises nothing, a major below the
    /// floor its rows are read under possibly taking each ("D182").
    pub(super) fn end_statement(
        &mut self,
        end_lines: u64,
        vertical_tab: bool,
    ) -> Option<FieldRefusal> {
        for column in self.unended.drain(..) {
            let held = if self.statements { &mut self.statement } else { &mut self.ignored };
            let first = held.as_mut().and_then(|held| held.first_mut(column));
            if let Some(at) = first.and_then(|first| first.statement.as_mut()) {
                at.end_lines = end_lines;
            }
        }
        let gone_past = self.statement.take();
        if vertical_tab {
            debug_assert!(self.statements, "only a run's statement holds a `\\v`");
            IgnoredRefusals::fold(&mut self.vertical_tab, gone_past);
            self.refused = None;
            return None;
        }
        let Some(refusal) = self.refused.as_mut() else {
            IgnoredRefusals::fold(&mut self.ignored, gone_past);
            return None;
        };
        if let Some(at) = &mut refusal.statement {
            at.end_lines = end_lines;
        }
        Some(refusal.clone())
    }

    /// **The statement holding every tuple placed since the last is our
    /// shortfall**: the refusal it stopped at and what it went past are
    /// forgotten, and the rows after it are read as before, what was gathered
    /// having been kept for them ("D182").
    pub(super) fn forget_statement(&mut self) {
        debug_assert!(self.statements, "only a run's tuples are read by statement");
        let _attributed = StatisticsScope::enter();
        self.unplaced.clear();
        self.unended.clear();
        self.statement = None;
        self.refused = None;
    }

    /// **Stop at a field PostgreSQL refuses**: the pass fails on it, so what
    /// was gathered is freed rather than finished, and no later field is read
    /// (`roadmap.md`, "A literal is guaranteed in `*_out`'s form and never
    /// read past `*_in`'s") — but for a run's tuple, whose statement's end
    /// raises it or, the statement being our shortfall, forgets it, the
    /// gathering then reading the rows after it ("D182"). Not freed for a
    /// run, even one keeping nothing: where nothing checks every field, the
    /// gathering is what checks the rows after it.
    pub(super) fn refuse(&mut self, refusal: FieldRefusal, gather: &mut impl Gather) {
        self.refused = Some(refusal);
        if !self.statements {
            gather.free();
        }
    }

    /// **Take in `later`'s refusal, its fields gone past and its rows**,
    /// `later` reading a piece whose rows all follow this reader's. A
    /// refusal outranks everything a piece gathered, and the earlier row's
    /// outranks a later one's: a reader that refused takes nothing, and one
    /// that has not takes a piece's, its line numbered past this reader's
    /// rows.
    pub(super) fn absorb(&mut self, later: &mut Reader) -> Absorbed {
        if self.refused.is_some() {
            return Absorbed::Dropped;
        }
        if let Some(mut refusal) = later.refused.take() {
            refusal.line += self.rows;
            return Absorbed::Refused(refusal);
        }
        for (held, later) in [
            (&mut self.ignored, &mut later.ignored),
            (&mut self.vertical_tab, &mut later.vertical_tab),
        ] {
            let mut later = later.take();
            for column in later.iter_mut().flat_map(|later| &mut later.columns) {
                column.first.line += self.rows;
            }
            IgnoredRefusals::fold(held, later);
        }
        self.rows += later.rows;
        Absorbed::Rows
    }

    /// **Take in `later`'s tuples, `later` reading a piece of this reader's
    /// `INSERT` run whose tuples all follow this reader's**, standing in the
    /// run as `join` says: what it went past in each statement it ended is
    /// counted with this reader's, its `;` line moved to the block's; and
    /// its statement in flight is joined to this reader's — the refusal this
    /// one would stop at staying first, each column's first gone past the
    /// earliest, the places of a statement it was entered inside moved past
    /// the tuples before its entry — for this reader to end
    /// (`docs/design/decisions.md`, "D197"). Every refusal it holds is
    /// numbered past this reader's rows, as [`Self::absorb`] numbers a
    /// piece's.
    pub(super) fn absorb_run(&mut self, later: &mut Reader, join: PieceJoin) {
        debug_assert!(self.statements && later.statements, "a run's pieces read statements");
        debug_assert!(later.unplaced.is_empty(), "a piece ends between tuples");
        let rows = self.rows;
        for (held, later) in [
            (&mut self.ignored, &mut later.ignored),
            (&mut self.vertical_tab, &mut later.vertical_tab),
        ] {
            let mut later = later.take();
            for column in later.iter_mut().flat_map(|later| &mut later.columns) {
                column.first.line += rows;
                if let Some(at) = &mut column.first.statement {
                    at.end_lines += join.lines;
                }
            }
            IgnoredRefusals::fold(held, later);
        }
        let in_flight = |refusal: &mut FieldRefusal| {
            refusal.line += rows;
            if let Some(at) = &mut refusal.statement {
                at.place += join.before;
            }
        };
        if let Some(mut refused) = later.refused.take() {
            in_flight(&mut refused);
            self.refused.get_or_insert(refused);
        }
        let mut statement = later.statement.take();
        for column in statement.iter_mut().flat_map(|statement| &mut statement.columns) {
            in_flight(&mut column.first);
        }
        for column in later.unended.drain(..) {
            let held = self.statement.as_mut().and_then(|held| held.first_mut(column));
            if held.is_none() {
                self.unended.push(column);
            }
        }
        IgnoredRefusals::fold(&mut self.statement, statement);
        self.rows += later.rows;
    }

    /// One field of the row begun, held whole: checked, then gathered.
    fn field(
        &mut self,
        column: usize,
        field: &[u8],
        tier: Option<UnrepresentableTier>,
        gather: &mut impl Gather,
    ) {
        let check = self.checks.as_deref().and_then(|checks| checks.get(column)?.as_ref());
        if let Some(check) = check {
            let walk = walk_of(&mut self.walks, check, column);
            if let Some(value) = check.refused(walk, field) {
                let refusal = check.refusal(self.row_offset, self.rows, column, value);
                let _attributed = StatisticsScope::enter();
                if self.statements {
                    // A run's is gathered as gone past.
                    if let Some(Ok(false)) = gather.observe(column, field, tier) {
                        gather.lose(column);
                    }
                }
                return self.met(column, refusal, false, gather);
            }
        }
        let _attributed = StatisticsScope::enter();
        let Some(observed) = gather.observe(column, field, tier) else { return };
        self.observed(column, observed, gather, || printout_head(field));
    }

    /// The next `bytes` of a field handed over a run at a time, `ends` where
    /// they are its last: held while they fit its head, and past it read
    /// as they go by — by its column's statistics and its check — and never
    /// held (`docs/design/decisions.md`, "D138").
    fn field_run(
        &mut self,
        column: usize,
        bytes: &[u8],
        (ends, tier): (bool, Option<UnrepresentableTier>),
        gather: &mut impl Gather,
    ) {
        let mut run = self.run.take().unwrap_or_else(|| RunField::new(column));
        debug_assert_eq!(run.column, column, "a field's runs are handed over in turn");
        run.escaped += bytes.len();
        if !run.outgrown {
            if run.head.len() + bytes.len() <= RUN_HEAD {
                run.head.extend_from_slice(bytes);
                if ends {
                    self.field(column, &run.head, tier, gather);
                } else {
                    self.run = Some(run);
                }
                return;
            }
            // Outgrown: what it held is read first, and kept as its head.
            run.outgrown = true;
            {
                let _attributed = StatisticsScope::enter();
                run.long = gather.long(column);
            }
            self.read_run(&mut run, None);
            let kept = RUN_HEAD - run.head.len();
            run.head.extend_from_slice(&bytes[..kept]);
        }
        self.read_run(&mut run, Some(bytes));
        if ends {
            self.end_run(run, tier, gather);
        } else {
            self.run = Some(run);
        }
    }

    /// Feed `bytes` — or, where `None`, `run`'s head — to what reads a field
    /// past its head: its column's statistics and its check.
    fn read_run(&mut self, run: &mut RunField, bytes: Option<&[u8]>) {
        let bytes = bytes.unwrap_or(&run.head);
        if let Some(long) = &mut run.long {
            let _attributed = StatisticsScope::enter();
            long.run(bytes);
        }
        let check = self.checks.as_deref().and_then(|checks| checks.get(run.column)?.as_ref());
        if let Some(check) = check
            && let Some(walk) = walk_of(&mut self.walks, check, run.column)
        {
            walk.run(bytes);
        }
    }

    /// A field read past its head has ended: checked, then gathered, as a
    /// field held whole is.
    fn end_run(
        &mut self,
        mut run: RunField,
        tier: Option<UnrepresentableTier>,
        gather: &mut impl Gather,
    ) {
        let column = run.column;
        let check = self.checks.as_deref().and_then(|checks| checks.get(column)?.as_ref());
        if let Some(check) = check {
            let walk = walk_of(&mut self.walks, check, column);
            if let Some(value) = check.refused_read(walk, run.escaped, &run.head) {
                let refusal = check.refusal(self.row_offset, self.rows, column, value);
                let _attributed = StatisticsScope::enter();
                let long = run.long.take();
                if self.statements {
                    // A run's is gathered as gone past.
                    let observed =
                        long.and_then(|long| gather.observe_long(column, long, run.escaped, tier));
                    if let Some(Ok(false)) = observed {
                        gather.lose(column);
                    }
                }
                return self.met(column, refusal, false, gather);
            }
        }
        let _attributed = StatisticsScope::enter();
        let Some(long) = run.long.take() else { return };
        let observed = gather.observe_long(column, long, run.escaped, tier);
        let Some(observed) = observed else { return };
        self.observed(column, observed, gather, || printout_head(&run.head));
    }

    /// Drop a field a row the file's end cut short left being handed over,
    /// its walk readied for the next.
    fn abandon_run(&mut self) {
        let Some(mut run) = self.run.take() else { return };
        if let Some(Some(walk)) = self.walks.get_mut(run.column) {
            walk.start();
        }
        let _attributed = StatisticsScope::enter();
        drop(run.long.take());
    }

    /// What gathering column `column`'s field answered: a value PostgreSQL
    /// refuses, by type, `NOT NULL` or assignment to the column, gone past or
    /// refused, quoted as `value` quotes the field.
    fn observed(
        &mut self,
        column: usize,
        observed: Result<bool, Refused>,
        gather: &mut impl Gather,
        value: impl FnOnce() -> Option<String>,
    ) {
        let ignored = match observed {
            Ok(false) => return,
            Ok(true) => true,
            Err(Refused) => false,
        };
        let refusal = FieldRefusal {
            offset: self.row_offset,
            line: self.rows,
            statement: None,
            column,
            declared_type: gather.declared_type(column),
            value: value(),
        };
        self.met(column, refusal, ignored, gather);
    }

    /// **A field PostgreSQL refuses**, `gone_past` where this reader was told
    /// to ignore it: in a `COPY` block counted with the block's where it was
    /// and otherwise refused; in a run's tuple held with its statement as
    /// gone past either way, its column's statistics having kept nothing of
    /// it, and the first its statement would stop at kept to raise at its
    /// end — every one, the statement holding a `\v`, being gone past there
    /// ("D182").
    fn met(
        &mut self,
        column: usize,
        refusal: FieldRefusal,
        gone_past: bool,
        gather: &mut impl Gather,
    ) {
        if self.statements {
            if (self.raises || !gone_past) && self.refused.is_none() {
                self.refused = Some(refusal.clone());
            }
            if IgnoredRefusals::add(&mut self.statement, refusal) {
                self.unplaced.push(column);
            }
        } else if gone_past {
            if IgnoredRefusals::add(&mut self.ignored, refusal) {
                self.unplaced.push(column);
            }
        } else {
            self.refuse(refusal, gather);
        }
    }

    /// Under the instrument, the fields this reader holds, allocated in a
    /// statistics scope, are freed in one, and its walks and the
    /// field being handed over outside every one, as they were, whatever
    /// scope the reader is dropped in (`pgdt_core::instrument`). What else it
    /// has is freed in the scope its holder drops it in.
    #[cfg(feature = "introspect")]
    pub(super) fn free_attributed(&mut self) {
        let _attributed = StatisticsScope::enter();
        drop(std::mem::take(&mut self.holds));
        let run = self.run.take().map(|mut run| {
            drop(run.long.take());
            run
        });
        let _unattributed = StatisticsScope::leave();
        drop((run, std::mem::take(&mut self.walks)));
    }
}

/// The most of a field handed over in runs that is held: all of it while it
/// is no longer, read then as a field handed over whole is, and past it its
/// head — as much as a long text's reading keeps, and as a refusal is quoted
/// by.
const RUN_HEAD: usize =
    if LONG_FIELD_HEAD > PRINTOUT_ESCAPED_BYTES { LONG_FIELD_HEAD } else { PRINTOUT_ESCAPED_BYTES };

/// **A field handed over a run at a time**
/// ([`RowObserver::fold`](pgdt_model::internal::RowObserver::fold)): its
/// head as `COPY` wrote it, and once it outgrows that, what its column's
/// statistics read of it as its runs go by, its check's walk being the
/// column's own.
struct RunField {
    column: usize,
    /// Its first [`RUN_HEAD`] bytes: all of it while it is no longer.
    head: Vec<u8>,
    /// Its bytes so far.
    escaped: usize,
    /// Whether it outgrew its head, read from there as it goes by.
    outgrown: bool,
    /// Its text past its head, as its column's statistics read it — `None`
    /// for a column gathering nothing. Made, fed and freed in a statistics
    /// scope, as everything gathering holds is.
    long: Option<LongRead>,
}

impl RunField {
    fn new(column: usize) -> Self {
        Self { column, head: Vec::new(), escaped: 0, outgrown: false, long: None }
    }
}

/// Column `column`'s walk where `check` walks, built at its first field.
fn walk_of<'w>(
    walks: &'w mut Vec<Option<FieldWalk>>,
    check: &FieldCheck,
    column: usize,
) -> Option<&'w mut FieldWalk> {
    if walks.len() <= column {
        walks.resize_with(column + 1, || None);
    }
    let slot = &mut walks[column];
    if slot.is_none() {
        *slot = check.walk();
    }
    slot.as_mut()
}
