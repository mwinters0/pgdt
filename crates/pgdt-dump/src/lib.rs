//! The parsers and the cache: the SQL lexer, the scanner, the DDL statement
//! grammar, the `INSERT` reader, the map builder, the preamble's prepass, and
//! persisting and reloading the model (`docs/design/decisions.md`, "D68"). No Arrow (D74).

mod archive;
mod block_source;
pub mod cache;
mod ddl;
mod insert;
mod lex;
mod map;
mod preamble;
mod scan;

pub use ddl::dump_metadata_from_spans;
pub use map::{attach_text, check_tiling};
pub use preamble::preamble_only;
pub use scan::{
    Checkpoint, ChunkEvents, ChunkedScanner, CopyEnd, CopyStart, DollarQuoteEnd, Event, Excess,
    LargeObjectEnd, LargeObjectStart, Line, RUN_CHECKPOINT_SPACING, ReadOptions, Row, RunEnd,
    RunRow, RunStart, RunTuple, ScanOptions, Scanned, ScannedLine, Scanner, StatementEnd,
    StatementStart, StreamedRow, Unwritten, scan,
};

/// What a crate above reaches that is not this crate's API: public only
/// because a crate boundary forced it, and named here so a caller reaching
/// past the API names the word.
pub mod internal {
    pub use crate::archive::{Frontier, enter_at, mark_cut, reach};
    pub use crate::block_source::{
        EntryRead, block_source, entry_codec, entry_source, inserts_whole, read_out,
    };
    #[cfg(any(test, feature = "test-support"))]
    pub use crate::cache::file::{
        CACHE_MAGIC, CacheFile, CacheFileRef, ContainerKind, StreamIndex, check_saves,
        read_cache_file, write_cache_file,
    };
    #[cfg(any(test, feature = "test-support"))]
    pub use crate::cache::identity::{SourceIdentity, advisory_identity_diagnostics};
    /// A cache loaded or written with no [`CacheMode`](crate::cache::CacheMode)
    /// around it — for the tests that write one by hand or read back what a
    /// run saved; a caller loads through the mode and saves through its
    /// watched save.
    #[cfg(any(test, feature = "test-support"))]
    pub use crate::cache::store::{load, load_offline, save};
    pub use crate::ddl::Invocations;
    pub use crate::insert::DeclaredColumn;
    pub use crate::lex::Entry;
    pub use crate::map::{Builder, derived_diagnostics, finish_block, finish_run, line_at};
    pub use crate::preamble::{Preamble, Prepass, scan_preamble};
    /// A `COPY` block's piece scanned out of one span, which a piece's read
    /// ([`scan_read`]) does over each span it holds.
    #[cfg(any(test, feature = "test-support"))]
    pub use crate::scan::scan_piece;
    // `GivenUp` and `Passes` reach a crate above only as values it never
    // names, and `LineMapping` this crate's `line_growth` example alone: none
    // is here for another crate's code (`docs/design/decisions.md`, "D106").
    pub use crate::scan::{
        Absorbing, At, Begun, BegunStatement, BlockEndings, ChunkCarry, ChunkedRunPiece, Drawing,
        EnteredStatement, FieldFold, GivenUp, Here, LineMapping, Met, Passes, PastOwn, PieceEnd,
        PieceEntry, PieceScan, RUN_ROW_FACTOR, ReadScan, Reading, ReadsChunks, RunChunk, RunEntry,
        RunExit, RunFold, RunPiece, RunPieceEvents, announce_read_loop, draw_absorbed, draw_here,
        draw_past_own, folding, held_charge, line_rows, merge, scan_read,
    };
    /// [`ReadOptions`](crate::ReadOptions) at a line bound, or a run's
    /// checkpoints at a spacing, a test states.
    #[cfg(any(test, feature = "test-support"))]
    pub use crate::scan::{with_checkpoint_spacing, with_line_bound};
}
