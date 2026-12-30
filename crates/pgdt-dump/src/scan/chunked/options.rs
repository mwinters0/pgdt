//! **What a read loop is told before its first read** — its chunk, the bound its
//! lines are held to and the concurrency its pass may use — **and what it then
//! tells its dump's owner**.

use pgdt_core::LINE_BOUND;
use pgdt_io::{
    OwnedSource, Parallelism, ReadingRun, RegisteredRun, SCAN_CHUNK_DEFAULT_SIZE_BYTES, WaitPolicy,
};

use crate::scan::RUN_CHECKPOINT_SPACING;

/// **How a chunked read loop reads**: the chunk it asks of the source, all a
/// caller states of it, and with a [`Parallelism`] a [`ScanOptions`].
/// The line it carries across a chunk boundary is held to
/// [`LINE_BOUND`], which no caller states (`docs/design/decisions.md`,
/// "D164").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadOptions {
    /// Bytes requested per read from the source, at most [`LINE_BOUND`]
    /// ([`chunk`](Self::chunk)). Defaults to
    /// [`SCAN_CHUNK_DEFAULT_SIZE_BYTES`].
    pub chunk_size_bytes: usize,
    /// The bound a line is held to: [`LINE_BOUND`] from [`Default`], and
    /// another only from a test, through [`with_line_bound`]. Private, so a
    /// caller outside this crate states a chunk by
    /// [`with_chunk_size`](Self::with_chunk_size) and never a struct literal.
    line_bound: usize,
    /// The widest window a run's checkpoints are placed in:
    /// [`RUN_CHECKPOINT_SPACING`] from [`Default`], and another only from a
    /// test, through [`with_checkpoint_spacing`].
    checkpoint_spacing: u64,
}

/// `read`, its lines held to `line_bound` in place of [`LINE_BOUND`], so a
/// test reads at a small bound what every read loop reads at the real one.
/// Reached outside this crate only through `internal`, as no caller states a
/// bound (`docs/design/decisions.md`, "D164").
#[cfg(any(test, feature = "test-support"))]
pub fn with_line_bound(read: ReadOptions, line_bound: usize) -> ReadOptions {
    ReadOptions { line_bound, ..read }
}

/// `read`, a run's checkpoints placed in windows no wider than `spacing` in
/// place of [`RUN_CHECKPOINT_SPACING`], so a test places them in a small
/// file as every pass places them in a large one
/// (`docs/design/decisions.md`, "D181").
#[cfg(any(test, feature = "test-support"))]
pub fn with_checkpoint_spacing(read: ReadOptions, spacing: u64) -> ReadOptions {
    ReadOptions { checkpoint_spacing: spacing, ..read }
}

impl ReadOptions {
    /// The widest window a run's checkpoints are placed in:
    /// [`RUN_CHECKPOINT_SPACING`].
    pub fn checkpoint_spacing(&self) -> u64 {
        self.checkpoint_spacing
    }

    /// The longest line a read loop reads, its terminator included, and
    /// refuses one longer as [`Error::LineTooLong`](pgdt_core::Error::LineTooLong): [`LINE_BOUND`]
    /// (`docs/design/postgres-invariants.md`, "I71").
    pub fn line_bound(&self) -> usize {
        self.line_bound
    }

    /// These options, reading `chunk_size_bytes` a read: how a caller outside
    /// this crate states a chunk.
    pub fn with_chunk_size(mut self, chunk_size_bytes: usize) -> Self {
        self.chunk_size_bytes = chunk_size_bytes;
        self
    }

    /// The chunk a read loop asks for: the one stated, but never longer than
    /// [`line_bound`](Self::line_bound), so a line a read holds whole is
    /// within the bound and only a line a read ends inside is measured.
    pub fn chunk(&self) -> usize {
        self.chunk_size_bytes.min(self.line_bound())
    }
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self {
            chunk_size_bytes: SCAN_CHUNK_DEFAULT_SIZE_BYTES,
            line_bound: LINE_BOUND,
            checkpoint_spacing: RUN_CHECKPOINT_SPACING,
        }
    }
}

/// What the preamble's scan reads with: its [`ReadOptions`] and the
/// concurrency it may use. Configuration only, reused across runs: the
/// caller's ask that a pass stop is `pgdt_mapping::map_file`'s own argument,
/// never a field here (`docs/design/decisions.md`, "D26"), and a mapping
/// pass takes an arrangement in its place, whose parallelism and statistics
/// allowance are one carve (`docs/design/decisions.md`, "D83").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScanOptions {
    /// The chunk every read loop of the pass reads with.
    pub read: ReadOptions,
    /// How much concurrency this scan may use, and what it may hold while it
    /// does — [`Parallelism::Serial`] by default, which is the serial code
    /// path this build has rather than a pool of one
    /// (`docs/design/decisions.md`, "D1").
    ///
    /// The pass registers it with its dump's owner as one run
    /// ([`pgdt_io::ReadingRun`]), which sizes its pools
    /// from the byte half and — for a compressed source — decides from it
    /// whether a whole block can be decoded at all. The `jobs` half is that
    /// source's retention depth past its floor, one decoded parcel per
    /// concurrent reader (`pgdt_io`'s `POOL_DEPTH`), and
    /// the ceiling on the workers `pgdt_mapping`'s `scan_region` and
    /// `scan_run` run over an open `COPY` block's interior and an `INSERT`
    /// run, which are what a `parse` splits by.
    pub parallelism: Parallelism,
}

/// **What every top-level read loop tells the owner of `source`'s dump
/// before its first read**: the chunk length it repeats until it
/// stops, so a buffer-recycling pool can keep one of that size whatever it is
/// ([`Holdings::set_read_size`](pgdt_io::Holdings::set_read_size)); that a
/// reader of `run` reads it, until what this answers is dropped, which the
/// loop holds past its last read ([`ReadingRun::register`]); and that the
/// loop grants no wait ([`Holdings::set_policy`](pgdt_io::Holdings::set_policy)):
/// the leader's fused worker is the
/// holder that needs the bound and is where one is granted (`pgdt_mapping`'s
/// `scan_region` and `scan_run`, and `docs/design/decisions.md`, "D5"). `run`
/// is the mapping pass the loop is one of, or a query's replay, apart from its
/// mapping pass.
pub fn announce_read_loop<'a>(
    source: &'a OwnedSource,
    read: ReadOptions,
    run: &ReadingRun,
) -> RegisteredRun<'a> {
    let holdings = source.holdings();
    holdings.set_read_size(read.chunk());
    let registered = run.register(source);
    holdings.set_policy(WaitPolicy::NeverWait);
    registered
}
