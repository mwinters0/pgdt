//! What a reader of an archive's entries is charged, whichever it reads
//! (`docs/design/decisions.md`, "D308", "D333").

use crate::parallelism::{RowWork, WorkerMemory};

/// **What a reader of an archive's entries holds**, but for the
/// chunk of plaintext it reads into: one figure for them all, the arrangement
/// being carved once, before any is read
/// ([`OpenedDump::set_entry_charge`](crate::OpenedDump::set_entry_charge)).
/// The default is an archive's whose readers hold nothing beside.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntryCharge {
    /// What a first pass over one holds, whatever the chunk, where the pass is
    /// one decode whatever the count.
    once: u64,
    /// What each worker of a pass that runs tasks ahead of its frontier holds, as
    /// a gzip file's does.
    each: u64,
    /// What such a pass holds besides its tasks, inside one worker's `each`.
    beside_tasks: u64,
    /// The one decode inside either, which no floor shrinks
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

    /// A first pass holding `pass` bytes besides its tasks, each of whose workers
    /// is billed `each`, `decoder` bytes of them a decode, its frontier's or a
    /// task's.
    pub(in crate::source) fn tasking(pass: u64, each: u64, decoder: u64) -> Self {
        Self { each, beside_tasks: pass, decoder, ..Self::default() }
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
            each: self.each.max(other.each),
            beside_tasks: self.beside_tasks.max(other.beside_tasks),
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
    /// replay's readers each run one, over an entry of their own
    /// (`docs/design/decisions.md`, "D344"). **A park gives back a pass where what
    /// it is credited holds one**: a replay's reader's own, and at a mapping pass
    /// recording nothing one whose tasks each worker is billed ("D333").
    pub(in crate::source) fn memory(self, read: usize, parcel: u64, work: RowWork) -> WorkerMemory {
        let read = read as u64;
        let each = |pass: u64| {
            let memory = WorkerMemory::per_worker(read.saturating_add(pass));
            if pass > 0 { memory.lending_pass() } else { memory }
        };
        let runs_tasks = self.each > 0;
        let memory = match work {
            RowWork::Replayed => each(self.once.max(self.each)),
            _ if self.once == 0 => each(0),
            RowWork::Passed => WorkerMemory::one_pass(read.saturating_add(self.once), read),
            RowWork::Recorded => self.filing(read, parcel).reading_alone(read),
        };
        let tasking = match work {
            RowWork::Recorded if runs_tasks => self.recorded_tasks(read, parcel),
            RowWork::Passed if runs_tasks => each(self.each),
            _ => WorkerMemory::default(),
        };
        memory.most(tasking).decoding(self.decoder)
    }

    /// What the workers of a pass that runs tasks hold recording its rows, each
    /// reading into `read` bytes: a parked reader gives back its parcel of `parcel`
    /// bytes and its read, the tasks staying the pass's (`docs/design/decisions.md`,
    /// "D346").
    fn recorded_tasks(self, read: u64, parcel: u64) -> WorkerMemory {
        let reader = self.filing_beside_tasks(read, parcel).bytes_per_worker();
        WorkerMemory::per_worker(read.saturating_add(self.each)).lending(reader)
    }

    /// What a pass that runs tasks and its readers hold apart from those tasks
    /// where it files parcels of `parcel` bytes ahead of them, each reading into
    /// `read` bytes: what lets it go ahead of them at all.
    pub(in crate::source) fn filing_beside_tasks(self, read: u64, parcel: u64) -> WorkerMemory {
        WorkerMemory::filing(self.beside_tasks, parcel, read).decoding(self.decoder)
    }

    /// **What such a pass, its tasks and its readers hold** then: what a count of
    /// workers costs, no less at any than the parcels its readers scan, which a
    /// file with no task billed leaves out of [`Self::memory`].
    pub(in crate::source) fn filing_with_tasks(self, read: u64, parcel: u64) -> WorkerMemory {
        let tasks = self.recorded_tasks(read, parcel);
        self.filing_beside_tasks(read, parcel).most(tasks).decoding(self.decoder)
    }

    /// What a pass of one decode over an entry and its readers hold where it files
    /// parcels of `parcel` bytes ahead of them, each reading into `read` bytes.
    pub(in crate::source) fn filing(self, read: u64, parcel: u64) -> WorkerMemory {
        WorkerMemory::filing(self.once, parcel, read).decoding(self.decoder)
    }
}
