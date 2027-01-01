//! A block's gatherer: its pieces and their join, the cap and density
//! merges, and its close (`docs/design/decisions.md`, "D81", "D82", "D85").

use std::any::Any;
use std::mem;
use std::sync::Arc;

use pgdt_core::internal::StatisticsScope;
use pgdt_model::{
    BlockGathered, BlockStatistics, FieldRefusal, GroupSizing, IgnoredRefusals,
    UnrepresentableTier,
    internal::{BlockObserved, BlockObserver, PieceJoin, RowObserver},
};

use super::column::ColumnGatherer;
use super::gatherer::{Closing, Groups, Sizing};
use super::piece::PieceGatherer;
use super::read::{Absorbed, Reader};
use super::strict::FieldCheck;
use crate::statistics::account::{Charge, Term};
use crate::statistics::density::density_merges;

/// **The observer of a whole block that gathers statistics**: what
/// [`observer_tracking`](super::observer_tracking) builds, handed the rows
/// the pass reads itself and folding in, in file order, the pieces the
/// leader's workers read ([`PieceGatherer`]).
pub(super) struct BlockGatherer {
    reader: Reader,
    /// The most groups the block holds, `None` under a stated size or
    /// maximum and for a block re-read at the size it holds.
    cap: Option<usize>,
    /// The fewest rows the finished block's median group is merged *towards*,
    /// `None` for an exact size and for a block re-read at the size it holds.
    /// Not a floor: the merging stops at one group, or where the next size
    /// would break `max_rows`, whichever comes first ([`density_merges`]).
    min_rows: Option<u64>,
    /// The most rows a merge here may put in the finished block's
    /// 90th-percentile group; `None` for an exact size, where none is stated,
    /// and for a block re-read at the size it holds. Not a ceiling: a block
    /// already past it at the size it gathered from merges nothing
    /// ([`density_merges`]) and finishes over it, the re-read at the finer
    /// size [`crate::statistics::StatisticsRequest::backfill`] predicts being
    /// what aims it back within one, which a block whose rows cluster can
    /// still miss.
    max_rows: Option<u64>,
    /// What the finished block records it was sized under.
    record: GroupSizing,
    /// **Last**, its charge released after everything above is freed.
    pub(super) groups: Groups,
}

impl BlockGatherer {
    /// A block gathering `columns` sized by `sizing`, checking every field
    /// by `checks` first where it is given, and charged to `charge` as it is
    /// made.
    pub(super) fn new(
        sizing: Sizing,
        columns: Vec<Option<ColumnGatherer>>,
        checks: Option<Arc<[Option<FieldCheck>]>>,
        charge: Charge,
    ) -> Self {
        let reader = Reader::new(checks, &columns);
        Self {
            reader,
            cap: sizing.cap.map(|cap| cap.max(1)),
            min_rows: sizing.min_rows,
            max_rows: sizing.max_rows,
            record: sizing.record,
            groups: Groups::new(sizing.group_size, columns, None, charge),
        }
    }

    /// Whether this block has stopped gathering rows, having declined or
    /// refused; one that declined still checks them where it checks any.
    fn stopped(&self) -> bool {
        self.reader.stopped() || self.groups.declined.is_some()
    }

    /// Decline where the last charge update found the account over its
    /// allowance.
    pub(super) fn decline_if_over(&mut self) {
        if !self.stopped() {
            self.groups.decline_if_over();
        }
    }

    /// **Merge this block's groups pairwise until they are within its cap**,
    /// whatever pieces it has out: one gathering at a finer size is merged up
    /// as it is folded in ([`Groups::merge_up`]). Mid-block, a last closed
    /// group left without a pair is taken back into the open group that
    /// follows it, which is its pair ([`Groups::reopen_last`]); `finishing`,
    /// no row follows, so it stands alone. A block can pass its cap by the
    /// groups of the one piece it is folding, which that piece held already.
    fn fit_cap(&mut self, finishing: bool) {
        let Some(cap) = self.cap else { return };
        let groups = &mut self.groups;
        if groups.groups.len() <= cap {
            return;
        }
        groups.charge_growth();
        while groups.groups.len() > cap {
            if !groups.groups.len().is_multiple_of(2) && !finishing {
                groups.reopen_last();
            }
            groups.merge_pairs();
        }
    }

    /// **Merge a finished block's groups pairwise until its median group holds
    /// its minimum**, or it is one group, or the next merge would put more
    /// than its maximum in its 90th-percentile group — the smallest size, no
    /// finer than the one it holds, at which the upper middle group reaches
    /// the minimum, and never past the coarsest at which the maximum holds
    /// ([`density_merges`]). Run after [`Self::fit_cap`], from the size the
    /// cap left: the finer sizes' rows are summed as the cap merges, and the
    /// predicate is monotone in size, so the size the cap left is never
    /// coarsened past one the minimum would have chosen for itself.
    fn fit_density(&mut self) {
        let Some(min_rows) = self.min_rows else { return };
        let rows: Vec<u64> = self.groups.groups.iter().map(|group| group.rows).collect();
        for _ in 0..density_merges(rows, min_rows, self.max_rows) {
            self.groups.merge_pairs();
        }
    }

    /// **Fold a piece's rows**, its reader's taken in already: a declined
    /// piece declines the block, a block that declined drops it, and
    /// otherwise its groups are joined to the block's.
    fn fold_piece(&mut self, later: PieceGatherer) {
        match (self.groups.declined, later.groups.declined) {
            (Some(_), _) => drop(later),
            (None, Some(allowance)) => {
                drop(later);
                self.groups.decline(allowance);
            }
            (None, None) => {
                self.join(later);
                self.fit_cap(false);
                self.decline_if_over();
            }
        }
    }

    /// Fold `later`, a piece whose rows all follow this block's in file
    /// order, into it — leaving it as it would be had it observed those rows
    /// itself. Its first group continues this one's open group where both hold
    /// the same index, and each ordered column steps from this block's last
    /// value to the piece's first. Where this block has merged since it made
    /// the piece, the piece's groups are merged up to the size it reached
    /// ([`Groups::merge_up`]).
    ///
    /// **The piece's charge moves onto this block's in one update**, and from
    /// there this block charges what the piece still holds beside what it
    /// holds itself, as each part moves across or is freed: the account never
    /// reads the moved groups as held by neither or by both. What is left of
    /// the piece goes back to its own charge in one update, released as the
    /// piece is freed. **The pieces after it are gathering meanwhile**
    /// (`crate::interior`), each update of theirs a difference of their own,
    /// so what the account reads there is right however far the move has come:
    /// `crates/pgdt/tests/statistics_account.rs` holds every update to it.
    fn join(&mut self, mut later: PieceGatherer) {
        self.groups.take_over(&mut later.groups);
        self.join_rows(&mut later);
        self.groups.hand_back(&mut later.groups);
        drop(later);
        self.groups.charge_held();
    }

    /// [`Self::join`] but for moving the charge, draining `later` in place so
    /// that what it has left is what [`Groups::held`] reads of it.
    fn join_rows(&mut self, later: &mut PieceGatherer) {
        let (mut first, first_end) = match (later.head.take(), later.groups.open.take()) {
            (Some((group, end)), open) => {
                later.groups.open = open;
                (group, Some(end))
            }
            (None, Some(group)) => (group, None),
            // The piece held no row.
            (None, None) => return,
        };
        // The piece's own index of the group after its first.
        let following = first.index + 1;
        first.index = first.first_start / self.groups.group_size;
        let continues = self.groups.open.as_ref().is_some_and(|open| open.index == first.index);
        match &mut self.groups.open {
            Some(open) if continues => open.rows += first.rows,
            _ => {
                let cap = Closing::Block(self.cap);
                self.groups.close_through(first.first_start, first.index, cap);
                // Closing may have merged the groups, coarsening the index.
                first.index = first.first_start / self.groups.group_size;
                self.groups.open = Some(first);
            }
        }
        let (mine, theirs) = (&mut self.groups, &mut later.groups);
        for (mine, theirs) in mine.columns.iter_mut().zip(&mut theirs.columns) {
            let (Some(mine), Some(theirs)) = (mine, theirs) else { continue };
            mine.join_first(theirs, first_end.is_some(), continues);
        }
        mine.carry(theirs.held());
        // The piece moved past its first group, so the group closes where the
        // piece's next row starts and the piece's own closed groups follow.
        let Some(end) = first_end else { return };
        if mine.group_size == theirs.group_size {
            mine.append(theirs, end);
        } else {
            mine.merge_up(theirs, following, end);
        }
    }

    /// What the block gathered, declined or refused, its groups closed and
    /// merged to its cap and its density.
    fn finish(&mut self, end: u64) -> BlockGathered {
        if let Some(refusal) = self.reader.refused.take() {
            return BlockGathered::Refused(refusal);
        }
        if let Some(allowance) = self.groups.declined {
            return BlockGathered::Declined { allowance };
        }
        if let Some(group) = &self.groups.open {
            let next = group.index + 1;
            self.groups.close_through(end, next, Closing::Block(self.cap));
        }
        self.fit_cap(true);
        self.fit_density();
        let groups = &mut self.groups;
        let columns = mem::take(&mut groups.columns);
        let statistics = BlockStatistics {
            group_size: groups.group_size,
            sizing: self.record,
            groups: mem::take(&mut groups.groups),
            columns: columns.into_iter().map(|c| c.map(ColumnGatherer::finish)).collect(),
        };
        groups.charge.retain(statistics.heap_bytes());
        BlockGathered::Gathered(statistics)
    }
}

/// Under the instrument, a block's groups and the fields its reader holds are
/// dropped inside a statistics scope, so what they free is attributed as what
/// they allocated was (`pgdt_core::instrument`); its charge is released once the
/// groups are, before the reader's fields.
#[cfg(feature = "introspect")]
impl Drop for BlockGatherer {
    fn drop(&mut self) {
        let _attributed = StatisticsScope::enter();
        self.groups.free_attributed();
        self.reader.free_attributed();
    }
}

impl RowObserver for BlockGatherer {
    fn holds(&self, column: usize) -> bool {
        self.reader.holds(column)
    }

    fn begin_row(&mut self, offset: u64) {
        self.reader.begin_row(offset);
        // **Each field is checked before it is gathered, and whether or not
        // gathering has declined**: a strict parse reads every field of
        // every row.
        if self.stopped() {
            return;
        }
        let _attributed = StatisticsScope::enter();
        if self.groups.open_row(offset, Closing::Block(self.cap)) {
            self.fit_cap(false);
        }
    }

    fn fold(&mut self, column: usize, bytes: &[u8], ends: bool, tier: Option<UnrepresentableTier>) {
        self.reader.fold(column, bytes, (ends, tier), &mut self.groups);
    }

    fn refused(&mut self, column: usize, field: &[u8]) {
        self.reader.refused_field(column, field, &mut self.groups);
    }

    fn end_row(&mut self, _fields: usize) {
        self.reader.end_row();
        if !self.stopped() {
            self.groups.end_row();
        }
    }

    fn place_tuple(&mut self, place: u64, field: &dyn Fn(usize) -> u64) {
        self.reader.place_tuple(place, field);
    }

    fn end_statement(&mut self, end_lines: u64, vertical_tab: bool) -> Option<FieldRefusal> {
        self.reader.end_statement(end_lines, vertical_tab)
    }

    fn reads_statements(&mut self) {
        let refusing = self.groups.ignore_refusals();
        let raises = refusing || self.reader.checks_every_field();
        self.reader.reads_statements(raises);
    }

    fn forget_statement(&mut self) {
        self.reader.forget_statement();
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

impl BlockObserver for BlockGatherer {
    /// **The block's charge becomes its retained bytes** once the interning
    /// maps are freed, in one update of the account — and a block that
    /// declined answers the allowance it declined under, holding nothing to
    /// retain.
    fn close(mut self: Box<Self>, end: u64) -> BlockObserved {
        let _attributed = StatisticsScope::enter();
        let ignored_refusals = self.reader.take_ignored();
        let vertical_tab_refusals = self.reader.take_vertical_tab();
        let checked_in_full = self.reader.checks_every_field();
        let gathered = self.finish(end);
        BlockObserved { gathered, ignored_refusals, vertical_tab_refusals, checked_in_full }
    }

    fn piece(&self) -> Box<dyn RowObserver> {
        let _attributed = StatisticsScope::enter();
        let columns = self.groups.columns.iter().map(|c| c.as_ref().map(ColumnGatherer::fresh));
        let charge = Charge::new(Arc::clone(self.groups.charge.account()), Term::Pieces);
        // A piece of a block that has already stopped gathers nothing: it
        // still reads its rows for the census and the block's extent, and
        // holds no statistic while it does.
        let groups =
            Groups::new(self.groups.group_size, columns.collect(), self.groups.declined, charge);
        Box::new(PieceGatherer::new(self.reader.piece(), groups))
    }

    /// **A declined piece declines its block**, the block having lost that
    /// piece's rows and being unable to state statistics over the rest
    /// (`docs/design/decisions.md`, "D85"); a block that declined while
    /// pieces were out drops every one it is handed instead of folding it.
    ///
    /// **A refusal outranks a decline, and the earlier row's outranks a later
    /// one's** ([`Reader::absorb`]). Every other piece's rows are counted,
    /// folded or dropped.
    fn absorb(&mut self, later: Box<dyn RowObserver>) {
        let _attributed = StatisticsScope::enter();
        let later = later.into_any().downcast::<PieceGatherer>().expect("a piece of this block");
        let mut later = *later;
        match self.reader.absorb(&mut later.reader) {
            Absorbed::Dropped => drop(later),
            Absorbed::Refused(refusal) => {
                drop(later);
                self.reader.refuse(refusal, &mut self.groups);
            }
            Absorbed::Rows => self.fold_piece(later),
        }
    }

    /// **A run's piece refuses nothing as it is folded**: what it met is its
    /// statements', each raised as it ends ([`Reader::absorb_run`]), and its
    /// rows are folded as any piece's are (`docs/design/decisions.md`,
    /// "D197").
    fn absorb_run(&mut self, later: Box<dyn RowObserver>, join: PieceJoin) {
        let _attributed = StatisticsScope::enter();
        let later = later.into_any().downcast::<PieceGatherer>().expect("a piece of this run");
        let mut later = *later;
        self.reader.absorb_run(&mut later.reader, join);
        self.fold_piece(later);
    }
    /// What it gathered is dropped, its charge released with it, never
    /// retained as a block's statistics are.
    fn discard(mut self: Box<Self>) -> (Option<IgnoredRefusals>, Option<IgnoredRefusals>) {
        debug_assert!(self.reader.refused.is_none(), "a run's refusal ends with its statement");
        (self.reader.take_ignored(), self.reader.take_vertical_tab())
    }
}
