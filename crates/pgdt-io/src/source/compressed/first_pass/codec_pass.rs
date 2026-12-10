//! What a codec's first pass is to the shell running it (`FirstPass`): the
//! calls the shell makes under the pass's lock, what they answer, and what
//! the pass costs, fixed at open.

use pgdt_core::Result;
use tokio::sync::Notify;

use std::sync::Arc;

#[cfg(any(feature = "http", test))]
use super::Download;
use crate::ledger::RunFloor;
use crate::source::Extent;
use crate::source::compressed::{CompressionIndex, DumpFile};

/// A codec's first pass, as the shell runs it: the decode at the frontier
/// placing checkpoints, any behind it reading what the frontier has passed,
/// what runs ahead of the frontier, and the index they build, its windows
/// spilled through a `Spill` the pass holds.
///
/// **Every call is made under the pass's lock**, one read's at a time, so a
/// pass places its checkpoints in file order whichever thread reads.
pub(crate) trait CodecPass: Send + 'static {
    /// The codec's name, as the pass's status lines carry it.
    const CODEC: &'static str;

    /// Whose kept thread a local file's async reads run on, as a panicking
    /// job's error names it.
    const KEPT: &'static str;

    /// How many compressed bytes a fetched read behind the frontier asks the
    /// transport for at a time.
    #[cfg(any(feature = "http", test))]
    const INPUT_CHUNK: u64;

    /// Which decode serves a read from `offset`: the frontier at or past it,
    /// one behind it otherwise.
    fn route(&mut self, offset: u64) -> Result<Route>;

    /// Whether the decode behind the frontier owes a check the run's reads
    /// completing must compare, marking it to be left, to no decode after it,
    /// if so.
    fn leave(&mut self) -> bool;

    /// Decode on along `route` into `out` for a read from `offset`, `filled`
    /// bytes of it already there.
    fn serve(
        &mut self,
        route: Route,
        offset: u64,
        out: &mut [u8],
        filled: &mut usize,
        stored_size: u64,
    ) -> Result<Served>;

    /// The routed decode's input, pulled from `file` at `at`.
    fn refill_from_file(
        &mut self,
        route: Route,
        file: &DumpFile,
        at: u64,
        stored_size: u64,
    ) -> Result<()>;

    /// The routed decode's input, `bytes` fetched from `at`.
    #[cfg(any(feature = "http", test))]
    fn supply(&mut self, route: Route, at: u64, bytes: &[u8]);

    /// Let the frontier run tasks ahead of it as `lift` says, where it still
    /// decodes, and size a fetched download's room to them.
    fn lift(&mut self, lift: &Lift);

    /// Hear the floor of the run about to read
    /// ([`ByteRangeSource::hint_floor`](crate::ByteRangeSource::hint_floor)):
    /// a pass whose frontier meets decodes its charge did not size checks
    /// them against its floor. Nothing, for a pass charged its widest decode
    /// at open.
    fn bound(&mut self, _floor: Option<RunFloor>) {}

    /// Open at the frontier until it reaches the end, exact from then on.
    fn extent(&self) -> Extent;

    /// The index as far as the pass has got, its windows read through the
    /// pass's own provider.
    fn compression_index(&self) -> CompressionIndex;

    /// The complete index, once the frontier has reached the end.
    fn complete(&self) -> Option<CompressionIndex>;

    /// Say the pass has completed, naming the file `named`, and what its
    /// complete index holds.
    fn say_complete(&self, named: &str);
}

/// What a codec's pass holds and how far it runs ahead, fixed at open: what
/// the shell charges a worker, recommends, and fetches a download in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sizing {
    /// How many chunks the file is cut into for the tasks run ahead of the
    /// frontier, at least one.
    pub(crate) chunks: u64,
    /// What the pass holds besides its tasks: its decodes, and what a read
    /// skipping to its first wanted byte decodes into.
    ///
    /// Deficiency register: `deficiency: KD227` — each codec's pass charges two
    /// decodes, the frontier and one behind it, but builds the next decode
    /// behind before dropping the one it leaves
    /// (`self.behind = Some(self.begin_behind(..)?)` in each `pass.rs`), so
    /// as a read moves to another unit it holds three, the new one's window
    /// and engine beside the old one's. **(b) owned by P18**, 18.7.2's
    /// `zstd-resident` reading a first pass against its charge as reads move
    /// between units behind its frontier.
    pub(crate) pass_bytes: u64,
    /// **The frontier's one decode**, inside `pass_bytes`: what the pass
    /// holds whatever its budget, which no floor shrinks
    /// (`docs/design/decisions.md`, "D288").
    pub(crate) decoder_bytes: u64,
    /// What one task ahead of the frontier holds: for a pass whose frontier
    /// leads its reader ([`leads`](Self::leads)), that lead's plaintext.
    pub(crate) task_bytes: u64,
    /// **Whether the frontier decodes ahead of the pass's one reader**, on
    /// one thread of the pass's own, its lead one unit and charged as a task
    /// ([`Lead`](super::Lead)) — a serial codec's, never gzip's, whose tasks
    /// run ahead in its place.
    pub(crate) leads: bool,
    /// What the pass's one partition costs while it is open.
    pub(crate) reader_bytes: u64,
    /// A fetched download's piece.
    #[cfg(any(feature = "http", test))]
    pub(crate) piece: std::num::NonZeroU64,
    /// What a fetched download holds a worker.
    #[cfg(any(feature = "http", test))]
    pub(crate) download_bytes: u64,
}

/// Which decode a read is served by.
#[derive(Clone, Copy)]
pub(crate) enum Route {
    Frontier,
    Behind,
}

/// What a decode step left a read at.
pub(crate) enum Served {
    /// The read's buffer is full.
    Full,
    /// The decode needs the compressed bytes from this offset on.
    Needs(u64),
    /// The decode reached the file's end, the read holding what there was.
    Ended,
    /// The frontier stands waiting for a task ahead, whose landing the read
    /// awaits before serving on: a fetched feed's.
    Waits,
}

/// What a task ahead of the frontier reads its chunk from: the file a pulled
/// feed reads, or the download a fetched one reads.
#[derive(Clone)]
pub(crate) enum Reads {
    File(Arc<DumpFile>),
    #[cfg(any(feature = "http", test))]
    Fetched(Arc<Download>),
}

/// What a read lets run ahead of the frontier ([`CodecPass::lift`]).
pub(crate) struct Lift {
    pub(crate) reads: Reads,
    pub(crate) stored_size: u64,
    pub(crate) runtime: tokio::runtime::Handle,
    pub(crate) tasks: usize,
    /// Told each time a task lands, for a read awaiting one.
    pub(crate) landed: Arc<Notify>,
}
