//! **The floor**: the most one line, or one decode's growth, may hold, and
//! how a refusal past it names the allowance it was carved from — what a
//! [`Ledger`](super::Ledger) holds a draw against and hands a source sizing
//! its decode as it reads ([`RunFloor`]), apart from the ledger so that a
//! source names it without naming the ledger.

use std::sync::Arc;

use pgdt_core::{AllowanceFrom, Error, Holding, Position};

/// **What a ledger's refusal says of the allowance it was carved from**:
/// where it came from, and the least allowance of that kind whose floor holds
/// a charge — the carve run again with the run's other holdings fixed,
/// handed in by [`Arrangement::resolve`](crate::Arrangement::resolve), which
/// owns it (`docs/design/decisions.md`, "D211").
#[derive(Clone, Default)]
pub(crate) struct Refusing {
    pub(crate) from: Option<AllowanceFrom>,
    pub(crate) least: Option<Arc<dyn Fn(u64) -> Option<u64> + Send + Sync>>,
}

impl std::fmt::Debug for Refusing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Refusing")
            .field("from", &self.from)
            .field("least", &self.least.is_some())
            .finish()
    }
}

/// **The most one line may hold**: what the allowance leaves one reader,
/// whatever the worker count — the earliest line admitted alone up to it,
/// later lines given up and later readers parked, and any line past it
/// refused at once — once what stays beside the line and one reader's
/// decode are off it, and the allowance that was carved from, both of which a
/// refusal names ([`Ledger::refusal`](super::Ledger::refusal),
/// `docs/design/decisions.md`, "D161", "D288").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Floor {
    /// The bytes one line may hold at most.
    pub holds: u64,
    /// The bytes that came off it as staying beside the line: the statistics
    /// the run keeps, other live scans' line charges and what the allocator
    /// retains.
    pub beside: u64,
    /// The resident allowance the floor was carved from, in bytes.
    pub allowance: u64,
}

impl Refusing {
    /// Where the allowance came from, and the least of its kind whose floor
    /// holds `needs`.
    pub(crate) fn said(&self, needs: u64) -> (AllowanceFrom, Option<u64>) {
        let from = self.from.unwrap_or(AllowanceFrom::Stated);
        (from, self.least.as_ref().and_then(|least| least(needs)))
    }
}

/// **A run's [`Floor`] as a source hears it**
/// ([`ByteRangeSource::hint_floor`](crate::ByteRangeSource::hint_floor)): what
/// it leaves one reader once that reader's decode is off it, and how a refusal
/// past it names the allowance (`docs/design/decisions.md`, "D289").
#[derive(Debug, Clone)]
pub struct RunFloor {
    pub(super) floor: Floor,
    pub(super) refusing: Refusing,
}

impl RunFloor {
    /// What the floor holds past the decode the run was carved with.
    pub fn holds(&self) -> u64 {
        self.floor.holds
    }

    /// **The refusal of a decode of `decode` bytes, from `offset`, in a run
    /// carved for one of `charged`** — a later frame of a first pass, or an
    /// archive's entry, wider than the one it was charged — the floor being
    /// net of `charged` already: worded as the arrangement's refusal of a
    /// decode is, the whole decode beside what the floor holds before the
    /// charged one, and ending in the least allowance whose floor holds what
    /// `decode` adds to `charged` (`docs/design/decisions.md`, "D288",
    /// "D289").
    pub(crate) fn wider_decode_refusal(
        &self,
        offset: Position,
        decode: u64,
        charged: u64,
    ) -> Error {
        let (from, least) = self.refusing.said(decode.saturating_sub(charged));
        let Floor { holds, beside, allowance } = self.floor;
        let (needs, holds, holding) = (decode, holds.saturating_add(charged), Holding::Decoder);
        Error::LineOutgrowsMemory { offset, needs, holds, beside, allowance, holding, from, least }
    }
}
