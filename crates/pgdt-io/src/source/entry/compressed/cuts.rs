//! Where the pieces of an entry end before its first pass has begun, and once a
//! read has begun it (`docs/design/decisions.md`, "D345").

use std::ops::Range;
use std::sync::OnceLock;

use tokio::sync::Notify;
use tokio::sync::futures::Notified;

use crate::partition::{Placed, Places, Placing};
use crate::source::ByteRangeSource;

/// **A leader's cuts of an entry, asked for before a byte of it is read**: nothing
/// places the first ([`Placed::Resting`]), so the leader reads one piece alone,
/// whose read begins the pass, and the pass places every later one.
///
/// So an entry no longer than that piece costs what one reader of it does, no
/// other thread being woken for its cuts.
pub(super) struct Cuts {
    range: Range<u64>,
    chunk: usize,
    budget: u64,
    placing: OnceLock<Placing>,
    /// Told of nothing: a leader waits on an entry unbegun beside a piece out
    /// alone, whose folding wakes it.
    unbegun: Notify,
}

impl Cuts {
    /// Those of `range`, for a leader reading `chunk` bytes at a time under
    /// `budget`.
    pub(super) fn of(range: Range<u64>, chunk: usize, budget: u64) -> Self {
        let (placing, unbegun) = (OnceLock::new(), Notify::new());
        Self { range, chunk, budget, placing, unbegun }
    }

    /// `pass` runs over the entry, and places its pieces from here on, once it has
    /// met the entry's end too: the parcels it filed are still to be read. One that
    /// had met it already places none, and those few are read a piece at a time.
    pub(super) fn placed_by(&self, pass: &dyn ByteRangeSource) {
        let advice = pass.partitions(self.range.clone(), self.chunk, self.budget);
        if let Some(placing) = advice.placing() {
            let _ = self.placing.set(placing.clone());
        }
    }
}

impl Places for Cuts {
    fn piece_end(&self, start: u64) -> Placed {
        self.placing.get().map_or(Placed::Resting, |placing| placing.piece_end(start))
    }

    fn moved(&self) -> Notified<'_> {
        self.placing.get().map_or_else(|| self.unbegun.notified(), Placing::moved)
    }
}
