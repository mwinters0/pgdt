//! The parsers and the cache: the SQL lexer, the scanner, the DDL statement
//! grammar, the `INSERT` reader, the map builder, the preamble's prepass, and
//! persisting and reloading the model (`docs/design/decisions.md`, "D68"). No Arrow (D74).

pub mod cache;
mod ddl;
// Its transcoder read by its tests alone until a run's tuples are handed on
// as rows.
#[cfg_attr(not(test), expect(dead_code, unused_imports))]
mod insert;
mod lex;
mod map;
mod preamble;
mod scan;

pub use ddl::dump_metadata_from_spans;
pub use map::{attach_text, check_tiling};
pub use preamble::preamble_only;
pub use scan::{
    ChunkEvents, ChunkedScanner, CopyEnd, CopyScanner, CopyStart, DollarQuoteEnd, Event,
    LargeObjectEnd, LargeObjectStart, Line, ReadOptions, Row, RunEnd, RunStart, RunTuple,
    ScanOptions, ScannedLine, StreamedRow, scan,
};

/// What a crate above reaches that is not this crate's API: public only
/// because a crate boundary forced it, and named here so a caller reaching
/// past the API names the word.
pub mod internal {
    #[cfg(any(test, feature = "test-support"))]
    pub use crate::cache::file::{
        CACHE_MAGIC, CacheFile, CacheFileRef, ContainerKind, read_cache_file, write_cache_file,
    };
    #[cfg(any(test, feature = "test-support"))]
    pub use crate::cache::identity::{SourceIdentity, advisory_identity_diagnostics};
    /// A cache loaded or written with no [`CacheMode`](crate::cache::CacheMode)
    /// around it — for the tests that write one by hand or read back what a
    /// run saved; a caller loads through the mode and saves through its
    /// watched save.
    #[cfg(any(test, feature = "test-support"))]
    pub use crate::cache::store::{load, load_offline, save};
    pub use crate::insert::DeclaredColumn;
    pub use crate::map::{Builder, derived_diagnostics, finish_block};
    pub use crate::preamble::scan_preamble;
    /// [`ReadOptions`](crate::ReadOptions) at a line bound a test states.
    #[cfg(any(test, feature = "test-support"))]
    pub use crate::scan::with_line_bound;
    pub use crate::scan::{
        ChunkCarry, ChunkPass, CopyScannerExt, Drawing, FieldFold, GivenUp, LineMapping, Passes,
        PieceEndings, RowEnding, StreamedLine, announce_read_loop, draw_absorbing,
    };
}
