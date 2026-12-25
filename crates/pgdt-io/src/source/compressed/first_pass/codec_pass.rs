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
use crate::source::compressed::CompressionIndex;
use crate::source::positioned::Positioned;

/// A codec's first pass, as the shell runs it: the decode at the frontier
/// placing checkpoints, any behind it reading what the frontier has passed,
/// what runs ahead of the frontier, and the index they build, its windows
/// stored through the `PassWindows` the pass holds.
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

    /// The frontier's plaintext offset, where a read the decode behind it
    /// serves gives way to it; refused once the frontier has failed.
    fn frontier_position(&self) -> Result<u64>;

    /// Whether the decode behind the frontier owes a check the run's reads
    /// completing must compare, marking it to be left, to no decode after it,
    /// if so.
    fn leave(&mut self) -> bool;

    /// Decode on along `route` into `out` for a read from `offset`, `filled`
    /// bytes of it already there, `parcel` told where in the stream a decode
    /// of each parcel the frontier begins may read from. A pass read out of a
    /// file, whose every byte is where it says, need tell it none.
    fn serve(
        &mut self,
        route: Route,
        offset: u64,
        out: &mut [u8],
        filled: &mut usize,
        parcel: &mut dyn FnMut(u64),
    ) -> Result<Served>;

    /// The routed decode's input, pulled from `stream` at `at`: short only
    /// where the stream ends, which is refused where its length was told and
    /// where its end is met otherwise (`docs/design/decisions.md`, "D331").
    fn refill(&mut self, route: Route, stream: &dyn Positioned, at: u64) -> Result<()>;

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

    /// Open at the frontier until it reaches the end, exact from then on, and
    /// open at nothing once the pass has failed.
    fn extent(&self) -> Extent;

    /// The index as far as the pass has got — its last pallet open until the
    /// end — its windows read through the pass's own provider: what a save
    /// persists and a later pass resumes from
    /// ([`OpenedDump::compression_index`](crate::OpenedDump::compression_index)).
    ///
    /// Deficiency register: `deficiency: KD156` — a pass stopped by its
    /// window store refusing a window's write answers the index holding that window's
    /// checkpoint, which the pass placed before handing it out (each codec's
    /// `Pass::serve_frontier`'s `stopped`) — but a gzip pass resumed and
    /// placing none since, which answers the index it resumed over — so a save of it
    /// refuses at that checkpoint's window, and a pass resumed from it would.
    /// `pgdt` saves nothing after the failure; a library caller saving or
    /// resuming does. **(c) unowned**; promoted by a caller that saves after a
    /// failed read. Closed by each codec's pass withdrawing such a checkpoint
    /// (`Forward::withdraw`), as it withdraws one its budget refuses.
    fn compression_index(&self) -> CompressionIndex;

    /// The complete index and where the stream ended, once the frontier has
    /// reached the end.
    fn complete(&self) -> Option<(CompressionIndex, u64)>;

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
    /// **Two decodes, the frontier and one behind it**: a read moving to
    /// another pallet drops the decode it leaves before the next is begun
    /// (each `pass.rs`'s `begin_behind`), which an `introspect` build holds
    /// it to (`first_pass_behind_begun_holding`, counted zero by each codec's
    /// tests).
    pub(crate) pass_bytes: u64,
    /// **The frontier's one decode**, inside `pass_bytes`: what the pass
    /// holds whatever its budget, which no floor shrinks
    /// (`docs/design/decisions.md`, "D288").
    pub(crate) decoder_bytes: u64,
    /// What one task ahead of the frontier holds.
    pub(crate) task_bytes: u64,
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

/// What a task ahead of the frontier reads its chunk from: the stream a pulled
/// feed reads, or the download a fetched one reads.
#[derive(Clone)]
pub(crate) enum Reads {
    Pulled(Arc<dyn Positioned>),
    #[cfg(any(feature = "http", test))]
    Fetched(Arc<Download>),
}

/// What a read lets run ahead of the frontier ([`CodecPass::lift`]).
pub(crate) struct Lift {
    pub(crate) reads: Reads,
    pub(crate) runtime: tokio::runtime::Handle,
    pub(crate) tasks: usize,
    /// Told each time a task lands, for a read awaiting one.
    pub(crate) landed: Arc<Notify>,
}
