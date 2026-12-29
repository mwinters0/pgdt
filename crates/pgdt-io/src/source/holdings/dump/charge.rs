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
        Self { once, each: 0, decoder, framed: 0 }
    }

    /// A first pass each of whose workers holds `each` bytes, `decoder` of them
    /// a decode, its frontier's or a task's.
    pub(in crate::source) fn tasking(each: u64, decoder: u64) -> Self {
        Self { once: 0, each, decoder, framed: 0 }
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
    /// (`docs/design/decisions.md`, "D344").
    pub(in crate::source) fn memory(self, read: usize, parcel: u64, work: RowWork) -> WorkerMemory {
        let read = read as u64;
        let each = |held| WorkerMemory::per_worker(read.saturating_add(held));
        let memory = match work {
            RowWork::Replayed => each(self.once.max(self.each)),
            _ if self.once == 0 => each(self.each),
            RowWork::Passed => WorkerMemory::one_pass(read.saturating_add(self.once), read),
            RowWork::Recorded => self.filing(read, parcel).reading_alone(read),
        };
        let tasking = if self.each > 0 { each(self.each) } else { WorkerMemory::default() };
        memory.most(tasking).decoding(self.decoder)
    }

    /// What a pass of one decode over an entry and its readers hold where it files
    /// parcels of `parcel` bytes ahead of them, each reading into `read` bytes.
    pub(in crate::source) fn filing(self, read: u64, parcel: u64) -> WorkerMemory {
        WorkerMemory::filing(self.once, parcel, read).decoding(self.decoder)
    }
}
