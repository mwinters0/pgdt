//! The strict checker: a block's observer that gathers nothing and checks
//! every field as a strict parse does (`docs/design/decisions.md`, "D103").

use std::any::Any;
use std::sync::Arc;

use pgdt_core::internal::StatisticsScope;
use pgdt_model::internal::{BlockObserved, BlockObserver, PieceJoin, RowObserver};
use pgdt_model::{BlockGathered, FieldRefusal, IgnoredRefusals, UnrepresentableTier};

use super::read::{Absorbed, Reader};
use super::strict::FieldCheck;
use crate::statistics::account::{Charge, Term};

/// **An observer gathering nothing that checks every field of its block**,
/// what [`checker`](super::checker()) builds; its pieces are checkers too,
/// recovered as one by its `absorb`. It answers
/// [`BlockGathered::Checked`], or [`BlockGathered::Refused`] at the first
/// field refused, and never declines.
pub(super) struct Checker {
    reader: Reader,
    /// **Charges nothing**: it counts this checker among the observers the
    /// account may be short of
    /// ([`StatisticsAccount`](crate::statistics::account::StatisticsAccount)),
    /// what it holds to check being charged to no account
    /// (`docs/design/decisions.md`, "D81"). Last, as every observer's is.
    charge: Charge,
}

impl Checker {
    /// A checker of every field by `checks`, counted by `charge`.
    pub(super) fn new(checks: Arc<[Option<FieldCheck>]>, charge: Charge) -> Self {
        Self { reader: Reader::new(Some(checks), &[]), charge }
    }
}

/// Under the instrument, what a checker allocated in a statistics scope is
/// freed in one (`pgdt_core::instrument`).
#[cfg(feature = "introspect")]
impl Drop for Checker {
    fn drop(&mut self) {
        self.reader.free_attributed();
    }
}

impl RowObserver for Checker {
    fn holds(&self, column: usize) -> bool {
        self.reader.holds(column)
    }

    fn begin_row(&mut self, offset: u64) {
        self.reader.begin_row(offset);
    }

    fn fold(&mut self, column: usize, bytes: &[u8], ends: bool, tier: Option<UnrepresentableTier>) {
        self.reader.fold(column, bytes, (ends, tier), &mut ());
    }

    fn refused(&mut self, column: usize, field: &[u8]) {
        self.reader.refused_field(column, field, &mut ());
    }

    fn end_row(&mut self, _fields: usize) {
        self.reader.end_row();
    }

    fn place_tuple(&mut self, place: u64, field: &dyn Fn(usize) -> u64) {
        self.reader.place_tuple(place, field);
    }

    fn end_statement(&mut self, end_lines: u64, vertical_tab: bool) -> Option<FieldRefusal> {
        self.reader.end_statement(end_lines, vertical_tab)
    }

    fn reads_statements(&mut self) {
        self.reader.reads_statements(true);
    }

    fn forget_statement(&mut self) {
        self.reader.forget_statement();
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

/// A checker's pieces are checkers, each a row observer alone.
impl BlockObserver for Checker {
    fn close(mut self: Box<Self>, _end: u64) -> BlockObserved {
        let _attributed = StatisticsScope::enter();
        let gathered = match self.reader.refused.take() {
            Some(refusal) => BlockGathered::Refused(refusal),
            None => BlockGathered::Checked,
        };
        let ignored_refusals = self.reader.take_ignored();
        let vertical_tab_refusals = self.reader.take_vertical_tab();
        BlockObserved { gathered, ignored_refusals, vertical_tab_refusals, checked_in_full: true }
    }

    fn piece(&self) -> Box<dyn RowObserver> {
        let _attributed = StatisticsScope::enter();
        let charge = Charge::new(Arc::clone(self.charge.account()), Term::Pieces);
        Box::new(Self { reader: self.reader.piece(), charge })
    }

    /// A refusal outranks everything, and the earlier row's a later one's
    /// ([`Reader::absorb`]).
    fn absorb(&mut self, later: Box<dyn RowObserver>) {
        let _attributed = StatisticsScope::enter();
        let mut later = later.into_any().downcast::<Self>().expect("a piece of this checker");
        if let Absorbed::Refused(refusal) = self.reader.absorb(&mut later.reader) {
            drop(later);
            self.reader.refuse(refusal, &mut ());
        }
    }

    /// A run's piece refuses nothing as it is folded: its statements raise
    /// as each ends ([`Reader::absorb_run`]).
    fn absorb_run(&mut self, later: Box<dyn RowObserver>, join: PieceJoin) {
        let _attributed = StatisticsScope::enter();
        let mut later = later.into_any().downcast::<Self>().expect("a piece of this checker");
        self.reader.absorb_run(&mut later.reader, join);
    }

    fn discard(mut self: Box<Self>) -> (Option<IgnoredRefusals>, Option<IgnoredRefusals>) {
        debug_assert!(self.reader.refused.is_none(), "a run's refusal ends with its statement");
        (self.reader.take_ignored(), self.reader.take_vertical_tab())
    }
}
