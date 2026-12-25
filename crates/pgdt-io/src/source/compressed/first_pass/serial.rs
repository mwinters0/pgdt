//! The first pass of lz4, zstd and a zlib stream, written once: one forward
//! decode at the frontier placing checkpoints, one behind it reading what the
//! frontier has passed, and which of them serves a read — generic over [`SerialCodec`],
//! what each codec's adapter reads of its leaf crate (`docs/design/decisions.md`,
//! "D326").
//!
//! **The frontier is serial**: one forward decode stepped under the pass's
//! lock, nothing run ahead of it, so its started line says it reads serially;
//! it decodes inside its reader's read, no thread ahead of it
//! (`docs/design/decisions.md`, "D295"). A gzip file's pass, which runs tasks
//! ahead, is its own (`deflate/first_pass/pass.rs`).

use std::sync::Arc;

use pgdt_core::{Error, Result};

use crate::ledger::RunFloor;
use crate::source::compressed::{CompressionIndex, WindowProvider, WindowSpend};

mod feeding;
mod pass;

pub(crate) use self::pass::{Pass, SKIP_SCRATCH};

/// A codec whose first pass is one serial frontier: what the pass reads of its
/// leaf crate — its index, its errors and its decode step, each adapter
/// mapping its crate's errors as it answers — and the hooks a codec whose
/// decodes can outgrow their charge answers, which a pass charged its widest
/// decode at open answers with nothing.
///
/// **A value the pass holds**, beside its decodes: what the hooks keep
/// between calls, nothing where they keep nothing.
pub(crate) trait SerialCodec: Send + 'static {
    /// The codec's name, as the pass's status lines and errors carry it.
    const CODEC: &'static str;

    /// The codec's name with its article, as an error names one of its
    /// decodes: "an lz4", "a zstd".
    const A_CODEC: &'static str;

    /// Whose kept thread a local file's async reads run on, as a panicking
    /// job's error names it.
    const KEPT: &'static str;

    /// The checkpoint index the pass builds.
    type Index: SerialIndex;

    /// A forward decode placing checkpoints: the frontier, or one behind it
    /// resumed in the open pallet.
    type Forward: SerialForward<Index = Self::Index>;

    /// A closed pallet's decode from its checkpoint, compared against the
    /// CRC-32 the pallet recorded as it ends.
    type Read: SerialRead;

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
    fn heard(&mut self, _frontier: &Self::Forward) {}

    /// Hear the floor of the run about to read
    /// ([`CodecPass::bound`](super::CodecPass::bound)).
    fn bound(&mut self, _floor: Option<RunFloor>) {}

    /// Hold `forward` to what the floor last heard admits.
    fn limit(&self, _forward: &mut Self::Forward) {}

    /// `error`, which a forward decode failed with `reached` bytes of
    /// plaintext in, as the run says it.
    fn refused(&self, error: Error, _reached: u64) -> Error {
        error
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
pub(crate) trait SerialIndex: Clone + Send {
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
pub(crate) trait SerialForward: Decode + Send {
    /// The index it builds.
    type Index;
    /// The window a checkpoint it has just placed is read from.
    fn window(&self) -> &[u8];
    /// Take back the checkpoint it has just placed.
    fn withdraw(&mut self);
    /// The index as far as it has got.
    fn index(&self) -> Self::Index;
    /// The complete index, the input having ended.
    fn finish(self) -> Result<Self::Index>;
}

/// A codec's closed pallet's decode.
pub(crate) trait SerialRead: Decode + Send {
    /// Which pallet it decodes.
    fn pallet(&self) -> usize;
}
