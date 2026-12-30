//! What the first pass asks of a codec: its index, its decodes and the step each
//! takes, and the hooks bounding them, answered by each codec's adapter over
//! its leaf crate (`docs/design/decisions.md`, "D326").

use std::sync::Arc;

use pgdt_core::{Error, Result};
use tokio::sync::Notify;

use crate::ledger::RunFloor;
use crate::source::compressed::{CompressionIndex, WindowProvider, WindowSpend};
use crate::source::holdings::{Holdings, TaskSeat};
use crate::source::positioned::Positioned;

#[cfg(any(feature = "http", test))]
use super::Download;

/// A codec, as the first pass reads it: what the pass asks of its
/// leaf crate — its index, its errors and its decode step, each adapter
/// mapping its crate's errors as it answers — and the hooks a codec whose
/// decodes can outgrow their charge answers, which a pass charged its widest
/// decode at open answers with nothing.
///
/// **A value the pass holds**, beside its decodes: what the hooks keep
/// between calls, nothing where they keep nothing.
pub(crate) trait PassCodec: Send + 'static {
    /// The codec's name, as the pass's status lines and errors carry it.
    const CODEC: &'static str;

    /// The codec's name with its article, as an error names one of its
    /// decodes: "an lz4", "a zstd".
    const A_CODEC: &'static str;

    /// Whose kept thread a local file's async reads run on, as a panicking
    /// job's error names it.
    const KEPT: &'static str;

    /// The checkpoint index the pass builds.
    type Index: PassIndex;

    /// The decode at the frontier, placing checkpoints: a [`Self::Forward`],
    /// or one that runs tasks ahead of itself.
    type Frontier: ForwardDecode<Index = Self::Index>;

    /// A forward decode behind the frontier, resumed in the open pallet.
    type Forward: ForwardDecode<Index = Self::Index>;

    /// A closed pallet's decode from its checkpoint, compared against each
    /// parcel's recorded CRC-32 as it passes its end.
    type Read: PalletDecode;

    /// A forward decode resumed at `index`'s last checkpoint from `window`.
    fn resume(index: &Self::Index, window: &[u8]) -> Result<Self::Forward>;

    /// Pallet `at`'s decode from `window`, its checkpoint's, where the index
    /// has closed that pallet; `None` where `at` begins the open one.
    fn begin(index: &Self::Index, at: usize, window: &[u8]) -> Option<Result<Self::Read>>;

    /// `index` as a cache persists it, its windows read through `windows`
    /// and what placing them spent.
    fn compression_index(
        index: Self::Index,
        windows: Arc<dyn WindowProvider>,
        spend: WindowSpend,
    ) -> CompressionIndex;

    /// Hear what the frontier has done since it was last heard, once a read
    /// has stepped it.
    fn heard(&mut self, _frontier: &Self::Frontier) {}

    /// Hear the floor of the run about to read
    /// ([`ByteRangeSource::hint_floor`](crate::ByteRangeSource::hint_floor)): a
    /// codec whose decodes can outgrow their charge checks them against it.
    fn bound(&mut self, _floor: Option<RunFloor>) {}

    /// The widest window a forward decode may be asked for under the floor last
    /// heard ([`ForwardDecode::limit_window`]), `None` where nothing bounds it.
    fn window_ceiling(&self) -> Option<u64> {
        None
    }

    /// `error`, which a read behind the frontier failed with, its decode
    /// `reached` bytes of plaintext in, as the run says it.
    fn refused(&self, error: Error, _reached: u64) -> Error {
        error
    }

    /// Say the pass over what is called `named` has completed, and what its
    /// complete `index` holds.
    fn say_complete(index: &Self::Index, named: &str) {
        let (pallets, frames) = (index.pallet_count(), index.frame_count());
        tracing::info!(
            source = %named,
            codec = %Self::CODEC,
            pallets,
            frames,
            "first pass complete, the index built",
        );
    }
}

/// What a task ahead of the frontier reads its reach from: the stream a pulled
/// feed reads, or the download a fetched one reads.
#[derive(Clone)]
pub(crate) enum Reads {
    Pulled(Arc<dyn Positioned>),
    #[cfg(any(feature = "http", test))]
    Fetched(Arc<Download>),
}

/// What a read lets run ahead of the frontier ([`ForwardDecode::lift`]).
pub(crate) struct Lift {
    pub(crate) reads: Reads,
    pub(crate) runtime: tokio::runtime::Handle,
    pub(crate) tasks: usize,
    /// Where each of them takes its thread.
    pub(crate) seats: Seats,
    /// Told each time a task lands, for a read awaiting one.
    pub(crate) landed: Arc<Notify>,
}

/// **Where a pass's tasks take their threads**: of the dump's owner, among the
/// threads its readers scanning rows leave them (`docs/design/decisions.md`,
/// "D346").
#[derive(Clone)]
pub(crate) struct Seats {
    pub(crate) owner: Holdings,
    /// How many threads readers scanning and tasks have between them, or none
    /// said, where [`Lift::tasks`] alone bounds them.
    pub(crate) among: Option<usize>,
}

impl Seats {
    /// A thread for one task more, where one is free.
    pub(crate) fn take(&self) -> Option<TaskSeat> {
        self.owner.task_seat(self.among.unwrap_or(usize::MAX))
    }
}

/// One step of a decode, as the pass drives either kind.
pub(crate) struct Step {
    /// Plaintext bytes written.
    pub(crate) produced: usize,
    /// The compressed offset of the checkpoint the step placed, if it did.
    pub(crate) checkpoint: Option<u64>,
    /// The first compressed byte a decode of the parcel the step met the start
    /// of may read, if it met one: a checkpoint's, or a place between two.
    pub(crate) parcel: Option<u64>,
    /// Whether the step moved the decode at all; one that did not needs more
    /// input than it was given.
    pub(crate) moved: bool,
    /// Whether the decode stands waiting for a task ahead of it, which its
    /// read awaits before stepping again: a fetched gzip file's frontier.
    pub(crate) waits: bool,
}

/// A decode the pass feeds: the frontier, or the decode behind it — each
/// codec's decode step, mapping its crate's errors.
pub(crate) trait Decode {
    /// The plaintext offset of the next byte it produces.
    fn position(&self) -> u64;
    /// The compressed offset of the next byte it takes.
    fn compressed_position(&self) -> u64;
    /// Where the compressed bytes this decode may be fed end, `None` where
    /// that is the stream's own end, as a forward decode's is.
    fn input_end(&self) -> Option<u64> {
        None
    }
    /// One decoder call over `input` into `out`.
    fn step(&mut self, input: &[u8], out: &mut [u8]) -> Result<Step>;
    /// Whether it is a closed pallet decoded to its end and compared: never,
    /// for a forward decode.
    fn pallet_ended(&self) -> bool {
        false
    }
    /// Whether a step can go on with no input held, so it is taken before any
    /// is read: a frontier's that may hand out plaintext a task decoded.
    fn steps_without_input(&self) -> bool {
        false
    }
}

/// Where a checkpoint stands, as the pass reads it off an index.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mark {
    /// Its plaintext offset.
    pub(crate) plaintext: u64,
    /// The length of the window a decode begun there reads.
    pub(crate) window_len: usize,
}

/// A codec's checkpoint index, as the pass reads it.
pub(crate) trait PassIndex: Clone + Send {
    /// How far apart its parcels begin, but for what of a block runs past.
    fn parcel_spacing(&self) -> u64;
    /// How many checkpoints it holds, the file's start the first.
    fn checkpoint_count(&self) -> usize;
    /// Checkpoint `at`.
    fn mark(&self, at: usize) -> Mark;
    /// The closed pallet holding plaintext offset `plaintext`, if one does.
    fn pallet_at(&self, plaintext: u64) -> Option<usize>;
    /// Whether the index reaches the file's end.
    fn is_complete(&self) -> bool;
    /// The file's plaintext length, once the index is complete.
    fn plaintext_end(&self) -> Option<u64>;
    /// How many pallets it holds.
    fn pallet_count(&self) -> usize;
    /// How many frames it read.
    fn frame_count(&self) -> u64;
}

/// A codec's forward decode, placing checkpoints as it reaches each.
pub(crate) trait ForwardDecode: Decode + Send {
    /// The index it builds.
    type Index;
    /// The window a checkpoint it has just placed is read from.
    fn window(&self) -> &[u8];
    /// Take back the checkpoint it has just placed.
    fn withdraw(&mut self);
    /// Refuse a frame declaring a window wider than `widest`, at its header.
    /// Nothing, for a codec whose every decode is within its charge.
    fn limit_window(&mut self, _widest: Option<u64>) {}
    /// Let tasks run ahead of it as `lift` says. Nothing, for a decode that
    /// runs none, a fetched download's room then staying its opening two
    /// pieces.
    fn lift(&mut self, _lift: &Lift) {}
    /// The index as far as it has got.
    fn index(&self) -> Self::Index;
    /// The complete index, the input having ended.
    fn finish(self) -> Result<Self::Index>;
}

/// A codec's closed pallet's decode.
pub(crate) trait PalletDecode: Decode + Send {
    /// Which pallet it decodes.
    fn pallet(&self) -> usize;
}
