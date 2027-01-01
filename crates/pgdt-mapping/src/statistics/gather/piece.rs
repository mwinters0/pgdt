//! A piece's gatherer: the rows of one piece of a block the leader split,
//! gathered to be joined into the block's in file order
//! (`docs/design/decisions.md`, "D85").

use std::any::Any;

use pgdt_core::internal::StatisticsScope;
use pgdt_model::internal::RowObserver;
use pgdt_model::{FieldRefusal, UnrepresentableTier};

use super::gatherer::{Closing, Groups, OpenGroup};
use super::read::Reader;

/// **The observer of one piece of a block**, made by
/// [`BlockGatherer`](super::block::BlockGatherer)'s `piece` and handed back
/// to its `absorb`, which recovers this type: it lists no group ahead of
/// its first row's, holds that group open once a row moves past it, merges
/// nothing, being merged up to its block's size as it is joined, and is
/// joined rather than closed.
pub(super) struct PieceGatherer {
    pub(super) reader: Reader,
    /// The piece's first group once a later row has moved past it, with where
    /// its last row ends. **Held open, not closed**: the rows before the piece
    /// may have begun it, and only the block's join knows. Each column's
    /// state over it is its own held head.
    pub(super) head: Option<(OpenGroup, u64)>,
    /// **Last**, its charge released after everything above is freed.
    pub(super) groups: Groups,
}

impl PieceGatherer {
    pub(super) fn new(reader: Reader, groups: Groups) -> Self {
        Self { reader, head: None, groups }
    }

    /// Whether this piece has stopped gathering rows, having declined or
    /// refused.
    fn stopped(&self) -> bool {
        self.reader.stopped() || self.groups.declined.is_some()
    }
}

/// Under the instrument, a piece's fields are dropped inside a statistics
/// scope, as a block's are ([`BlockGatherer`](super::block::BlockGatherer)).
#[cfg(feature = "introspect")]
impl Drop for PieceGatherer {
    fn drop(&mut self) {
        let _attributed = StatisticsScope::enter();
        self.groups.free_attributed();
        self.reader.free_attributed();
        self.head = None;
    }
}

/// **A piece answers its rows alone**: it is absorbed into the block that
/// made it, never closed, and makes no piece of its own.
impl RowObserver for PieceGatherer {
    fn holds(&self, column: usize) -> bool {
        self.reader.holds(column)
    }

    fn begin_row(&mut self, offset: u64) {
        self.reader.begin_row(offset);
        if self.stopped() {
            return;
        }
        let _attributed = StatisticsScope::enter();
        self.groups.open_row(offset, Closing::Piece(&mut self.head));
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
