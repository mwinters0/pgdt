//! What a codec's first pass costs, fixed at open.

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
    /// A fetched download's piece.
    #[cfg(any(feature = "http", test))]
    pub(crate) piece: std::num::NonZeroU64,
    /// What a fetched download holds a worker.
    #[cfg(any(feature = "http", test))]
    pub(crate) download_bytes: u64,
}

impl Sizing {
    /// Whether the codec's pass runs tasks ahead of its frontier, however few
    /// reaches this file has: a gzip file's alone.
    pub(crate) fn runs_tasks(&self) -> bool {
        self.task_bytes > 0
    }

    /// What each worker of a pass that runs tasks holds: the pass, or a task
    /// where that is more and the file has a reach for one. `None` where the
    /// pass is one decode whatever the count.
    pub(crate) fn each(&self) -> Option<u64> {
        let task = if self.reaches > 1 { self.task_bytes } else { 0 };
        self.runs_tasks().then(|| self.pass_bytes.max(task))
    }
}
