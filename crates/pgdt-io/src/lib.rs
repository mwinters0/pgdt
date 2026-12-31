//! The byte sources — local, compressed, fetched, remote — and memory and
//! parallelism (`docs/design/decisions.md`, "D68"). The `http` feature is
//! this crate's.
//!
//! Two concepts: the byte sources, `source` and the arms
//! nested under its read contract; and memory and parallelism — the allowance
//! and its discovery (`memory`), its resolution into what a pass runs under
//! (`arrangement`), the arrangement and what a worker holds (`parallelism`),
//! what a run's held lines may draw past their chunk term (`ledger`), the
//! cores a compressed stream is recommended (`cores`), the one blocking thread a
//! reader keeps its jobs on (`kept`), and where a range is cut (`partition`).

#![forbid(unsafe_code)]

mod arrangement;
mod cores;
mod kept;
mod ledger;
mod memory;
mod parallelism;
mod partition;
mod source;
#[cfg(test)]
mod test_support;

pub use arrangement::{Allowance, Arrangement, ArrangementRequest, Jobs};
pub use ledger::{Admission, Draw, Floor, Holder, Ledger, RunFloor};
pub use memory::{DEFAULT_MEMORY_BUDGET, MemoryLimit, available_memory, discover_memory_limit};
pub use parallelism::{BatchSpan, Parallelism, RowWork, WorkerMemory};
pub use partition::{
    AtHand, Decoded, HeldBack, PartitionBoundaries, PartitionRead, Partitioning, Placed, Placing,
    RetainedUnit,
};
pub use source::{
    BlockingRead, BuiltOver, ByteRangeSource, CONTENTS_FILE, CheckpointBudget, CompressedEntry,
    CompressedFileSource, CompressionIndex, DirectoryFiles, DirectorySource, EntryCharge,
    EntryCodec, EntryFileSource, EntrySource, EntryStored, Extent, FetchedCompressedSource,
    FewPlaces, FirstRead, FoldThreads, FoundFile, GzipIndex, Holdings, Identity, KeptWindow,
    KnownCompression, LocalFileSource, Lz4Index, MemberSource, OpenedDump, Origin, OriginProbe,
    OwnedSource, Ownerless, ParcelHold, ParkedReader, PlacedWindow, ReadingRun, Recognized,
    Recommendation, RegisteredRun, RemoteIdentity, SCAN_CHUNK_DEFAULT_SIZE_BYTES, Scanning,
    SeekTable, TAR_BLOCK, TarBlock, UnseatedReaders, WaitPolicy, WindowFile, WindowKeeper,
    WindowPlace, WindowProvider, WindowSpend, WindowStore, ZstdIndex, entry_end, large_objects_end,
    member_end, open, tar_ends_whole,
};
#[cfg(feature = "http")]
pub use source::{REMOTE_READ_TIMEOUT, RemoteSource};

/// What a crate above reaches that is not this crate's API: public only
/// because a crate boundary forced it, and named here so a caller reaching
/// past the API names the word.
///
/// The memory constants a test reasons in are here and no embedder's;
/// discovery against a root a test built is this crate's own
/// (`docs/design/decisions.md`, "D11").
pub mod internal {
    /// An arrangement of a parallelism a test states, at any budget, under
    /// no allowance: what a test above this crate plans a replay under.
    #[cfg(feature = "test-support")]
    pub use crate::arrangement::arrangement_of;
    /// A reader's own thread, which a reader in a crate above reads and
    /// scans its chunks on (`docs/design/decisions.md`, "D281").
    pub use crate::kept::ReaderThread;
    /// A future's output and the jobs it sent to kept threads: what a test
    /// pins a reader's jobs a chunk by.
    #[cfg(feature = "test-support")]
    pub use crate::kept::counting_jobs;
    /// How many jobs sent to a kept thread have not yet answered: what a
    /// test polling a reader by hand waits out.
    #[cfg(feature = "test-support")]
    pub use crate::kept::jobs_in_flight;
    /// A future's next poll, its jobs on kept threads waited out: what a test
    /// reads a reader's own wait by.
    #[cfg(feature = "test-support")]
    pub use crate::kept::settled_poll;
    /// What the interior split tells its run's ledger of a piece out past its
    /// width by (`Ledger::past_the_count`).
    pub use crate::ledger::PastCount;
    pub use crate::memory::{MEMORY_MARGIN_PERCENT, MEMORY_RESERVE, MEMORY_UNPOOLED_BOUND};
    pub use crate::parallelism::{memory_budget_display, worker_count};
    pub use crate::partition::cut;
    /// A compression index a tail at a time, as a cache appends one a first
    /// pass is still adding to.
    #[cfg(feature = "serde")]
    pub use crate::source::IndexTail;
    /// What an opened dump's owner is told, as a test tapping it hears it
    /// (`Holdings::tap`): what a test records a run's registrations, parks,
    /// read size and wait by.
    #[cfg(feature = "test-support")]
    pub use crate::source::Told;
    /// A gzip file's complete index, built by a forward pass over the file
    /// held in memory at a spacing the test states, its windows held beside
    /// it: what a test above this crate builds an index through.
    #[cfg(feature = "test-support")]
    pub use crate::source::gzip_indexed_in_memory;
    /// An index built so, places a test chooses withdrawn from it as a first
    /// pass withdraws those its budget does not afford.
    #[cfg(feature = "test-support")]
    pub use crate::source::index_withdrawing;
    pub use crate::source::is_weak_tag;
    /// An lz4 file's complete index, built by a forward pass over the file
    /// held in memory at a spacing the test states, its windows held beside
    /// it: what a test above this crate builds an index through.
    #[cfg(feature = "test-support")]
    pub use crate::source::lz4_indexed_in_memory;
    /// Every pool alive in this process and what each may hold, and the most
    /// parcels alive at once: what a test pins who holds a run's buffers by,
    /// and what its parcels come to.
    #[cfg(feature = "test-support")]
    pub use crate::source::pool::census::{
        PoolKind, PoolReading, most_parcels_alive, parcels_decoded, pool_census,
    };
    /// A first pass over a zstd file at a spacing the test states: what a test
    /// above this crate reads a fixture in many parcels through.
    #[cfg(feature = "test-support")]
    pub use crate::source::zstd_first_pass_spaced;
    /// A zstd file's complete index, built by a forward pass over the file
    /// held in memory at the two spacings the test states, its windows held
    /// beside it: what a test above this crate builds an index through.
    #[cfg(feature = "test-support")]
    pub use crate::source::zstd_indexed_in_memory;
    /// A first pass over a gzip file, its spacing and its tasks' reach a test's:
    /// what one above this crate reads a small file by several tasks through.
    #[cfg(feature = "test-support")]
    pub use crate::source::{ThreadsTaken, gzip_first_pass_cut};
    /// A ledger an earlier line holds on, and a reader's future polled to a
    /// draw that waits behind that line, its line asserted waiting, then read
    /// on: what a test pins a reader's job ending on such a draw by.
    #[cfg(feature = "test-support")]
    pub use crate::{arrangement::waiting_ledger, ledger::waits_behind};
}
