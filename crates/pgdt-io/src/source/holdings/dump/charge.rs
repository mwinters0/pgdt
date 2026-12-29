//! What a reader of an archive's entries is charged, whichever it reads
//! (`docs/design/decisions.md`, "D308", "D333").

use crate::parallelism::{RowWork, TasksAhead, WorkerMemory};

/// **What a reader of an archive's entries holds**, but for the
/// chunk of plaintext it reads into: one figure for them all, the arrangement
/// being carved once, before any is read
/// ([`OpenedDump::set_entry_charge`](crate::OpenedDump::set_entry_charge)).
/// The default is an archive's whose readers hold nothing beside.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntryCharge {
    /// What a first pass over one holds besides its tasks, whatever the chunk and
    /// the count.
    once: u64,
    /// The tasks one runs ahead of its frontier, as a gzip file's does.
    tasks: TasksAhead,
    /// The one decode inside `once`, which no floor shrinks
    /// (`docs/design/decisions.md`, "D288").
    decoder: u64,
    /// The archive's bytes a read holds as it takes a stream's out of them,
    /// whichever way the entry is read.
    framed: usize,
}

impl EntryCharge {
    /// A first pass holding `once` bytes whatever the count, `decoder` of them
    /// its frontier's decode.
    pub(in crate::source) fn passing(once: u64, decoder: u64) -> Self {
        Self { once, decoder, ..Self::default() }
    }

    /// It, its pass running `tasks` ahead of its frontier.
    #[must_use]
    pub(in crate::source) fn running(self, tasks: TasksAhead) -> Self {
        Self { tasks, ..self }
    }

    /// It, over an entry whose reads each hold `framed` bytes of an archive.
    #[must_use]
    pub(in crate::source) fn framed(self, framed: usize) -> Self {
        Self { framed, ..self }
    }

    /// What holds either's reader.
    #[must_use]
    pub fn most(self, other: Self) -> Self {
        Self {
            once: self.once.max(other.once),
            tasks: self.tasks.larger(other.tasks),
            decoder: self.decoder.max(other.decoder),
            framed: self.framed.max(other.framed),
        }
    }

    /// The decode no floor shrinks, zero where nothing is decoded.
    pub fn decoder(self) -> u64 {
        self.decoder
    }

    /// Whether anything is decoded.
    pub(in crate::source) fn decodes(self) -> bool {
        self.decoder > 0
    }

    /// What a read of `chunk` bytes of an entry reads into.
    pub(in crate::source) fn beside(self, chunk: usize) -> usize {
        chunk.saturating_add(self.framed)
    }

    /// The cost of the readers doing `work`, each reading into `read` bytes
    /// ([`Self::beside`]), a pass over an entry filing parcels of `parcel` bytes.
    ///
    /// **A mapping pass reads one entry at a time**, so runs one first pass
    /// whatever its count, ahead of its readers where they record their rows; a
    /// replay's readers each run one, over an entry of their own, and a pass's
    /// tasks on the threads of those that run none
    /// (`docs/design/decisions.md`, "D344"). So **a park gives back a pass where
    /// it is a replay's**, its reader's own ("D333").
    pub(in crate::source) fn memory(self, read: usize, parcel: u64, work: RowWork) -> WorkerMemory {
        let read = read as u64;
        let memory = match work {
            _ if self.once == 0 => WorkerMemory::per_worker(read),
            RowWork::Replayed => {
                let task = if self.tasks.most > 0 { self.tasks.each } else { 0 };
                let own = self.once.max(task);
                WorkerMemory::per_worker(read.saturating_add(own)).lending_pass()
            }
            RowWork::Passed => {
                WorkerMemory::one_pass(read.saturating_add(self.once), read).running(self.tasks)
            }
            RowWork::Recorded => self.filing(read, parcel, true),
        };
        memory.decoding(self.decoder)
    }

    /// What a pass over an entry and its readers hold where it files parcels of
    /// `parcel` bytes ahead of them, each reading into `read` bytes, its tasks
    /// among it where it `runs_tasks`.
    pub(in crate::source) fn filing(
        self,
        read: u64,
        parcel: u64,
        runs_tasks: bool,
    ) -> WorkerMemory {
        let tasks = if runs_tasks { self.tasks } else { TasksAhead::default() };
        WorkerMemory::filing(self.once, parcel, read)
            .reading_alone(read)
            .running(tasks)
            .decoding(self.decoder)
    }
}
