//! What a reader of an archive's entries is charged, whichever it reads
//! (`docs/design/decisions.md`, "D308", "D333").

use crate::parallelism::WorkerMemory;

/// **What a reader of an archive's entries holds**, but for the
/// chunk of plaintext it reads into: one figure for them all, the arrangement
/// being carved once, before any is read
/// ([`OpenedDump::set_entry_charge`](crate::OpenedDump::set_entry_charge)).
/// The default is an archive's whose readers hold nothing beside.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntryCharge {
    /// What a first pass over one holds, whatever the chunk.
    held: u64,
    /// The one decode inside `held`, which no floor shrinks
    /// (`docs/design/decisions.md`, "D288").
    decoder: u64,
    /// The archive's bytes a read holds as it takes a stream's out of them,
    /// whichever way the entry is read.
    framed: usize,
}

impl EntryCharge {
    /// A reader running a first pass holding `held` bytes, `decoder` of them
    /// its frontier's decode.
    pub(in crate::source) fn passing(held: u64, decoder: u64) -> Self {
        Self { held, decoder, framed: 0 }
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
            held: self.held.max(other.held),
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

    /// The cost of one reader, running a first pass where an entry needs one,
    /// reading into `read` bytes ([`Self::beside`]).
    pub(in crate::source) fn memory(self, read: usize) -> WorkerMemory {
        let bytes = (read as u64).saturating_add(self.held);
        WorkerMemory::per_worker(bytes).decoding(self.decoder)
    }
}
