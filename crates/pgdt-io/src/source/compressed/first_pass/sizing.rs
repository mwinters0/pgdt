//! What a codec's first pass costs, fixed at open.

use crate::parallelism::TasksAhead;

/// What a codec's pass holds and how far it runs ahead, fixed at open: what
/// the shell charges a worker, recommends, and fetches a download in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sizing {
    /// How many reaches the file is cut into for the tasks run ahead of the
    /// frontier, at least one.
    pub(crate) reaches: u64,
    /// What the pass holds besides its tasks: its decodes, and what a read
    /// skipping to its first wanted byte decodes into.
    ///
    /// **Two decodes, the frontier and one behind it**: a read moving to
    /// another pallet drops the decode it leaves before the next is begun
    /// (`Pass::begin_behind`), which an `introspect` build holds
    /// it to (`first_pass_behind_begun_holding`, counted zero by each codec's
    /// tests).
    pub(crate) pass_bytes: u64,
    /// **The frontier's one decode**, inside `pass_bytes`: what the pass
    /// holds whatever its budget, which no floor shrinks
    /// (`docs/design/decisions.md`, "D288").
    pub(crate) decoder_bytes: u64,
    /// What one task ahead of the frontier holds, zero for a codec whose pass
    /// runs none.
    pub(crate) task_bytes: u64,
    /// What the frontier holds as it takes what the tasks decoded, beside
    /// `pass_bytes`: zero likewise.
    pub(crate) taking_bytes: u64,
    /// A fetched download's piece.
    #[cfg(any(feature = "http", test))]
    pub(crate) piece: std::num::NonZeroU64,
    /// What a fetched download holds beside the frontier, and beside each task run
    /// ahead of it ([`Sizing::fetching`]).
    #[cfg(any(feature = "http", test))]
    pub(crate) download_bytes: u64,
}

impl Sizing {
    /// The tasks the pass runs ahead of its frontier: none for a codec that runs
    /// none, or over a file of one reach.
    pub(crate) fn tasks(&self) -> TasksAhead {
        TasksAhead { taking: self.taking_bytes, each: self.task_bytes, most: self.reaches - 1 }
    }

    /// The same pass over a fetched stream, whose download holds pieces for the
    /// frontier and for each task: the pass's bytes and a task's, each with its
    /// own.
    #[cfg(any(feature = "http", test))]
    pub(crate) fn fetching(self) -> Self {
        let held = |bytes: u64| bytes.saturating_add(self.download_bytes);
        let task_bytes = if self.task_bytes == 0 { 0 } else { held(self.task_bytes) };
        Self { pass_bytes: held(self.pass_bytes), task_bytes, ..self }
    }
}
