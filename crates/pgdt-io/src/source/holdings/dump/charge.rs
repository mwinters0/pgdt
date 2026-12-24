//! What a reader of an archive's entries is charged, whichever it reads
//! (`docs/design/decisions.md`, "D308", "D333").

use crate::parallelism::WorkerMemory;

/// **What a reader of an archive's compressed entries holds**, but for the
/// chunk of plaintext it reads into: one figure for them all, the arrangement
/// being carved once, before any is read
/// ([`OpenedDump::set_entry_charge`](crate::OpenedDump::set_entry_charge)).
/// The default is an archive's decoding nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntryCharge {
    /// How many chunks it keeps beside the one it reads into.
    kept: u64,
    /// What decoding holds, whatever the chunk.
    held: u64,
    /// The one decode inside `held`, which no floor shrinks
    /// (`docs/design/decisions.md`, "D288").
    decoder: u64,
}

impl EntryCharge {
    /// A reader holding one decode of `decoder` bytes and, beside the chunk it
    /// reads into, the last it answered: a custom archive's
    /// ([`EntrySource`](crate::EntrySource)).
    pub fn decoding(decoder: u64) -> Self {
        Self { kept: 1, held: decoder, decoder }
    }

    /// A reader running a first pass holding `held` bytes, `decoder` of them
    /// its frontier's decode: a directory's
    /// ([`CompressedEntry`](crate::CompressedEntry)).
    pub(in crate::source) fn passing(held: u64, decoder: u64) -> Self {
        Self { kept: 0, held, decoder }
    }

    /// What holds either's reader.
    #[must_use]
    pub fn most(self, other: Self) -> Self {
        Self {
            kept: self.kept.max(other.kept),
            held: self.held.max(other.held),
            decoder: self.decoder.max(other.decoder),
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

    /// One reader's cost, reading `chunk` bytes at a time.
    pub(in crate::source) fn memory(self, chunk: usize) -> WorkerMemory {
        let chunks = (1 + self.kept).saturating_mul(chunk as u64);
        WorkerMemory::per_worker(chunks.saturating_add(self.held)).decoding(self.decoder)
    }
}
