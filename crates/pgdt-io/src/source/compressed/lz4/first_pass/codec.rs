//! What the first pass reads of `pgdt_lz4_seek`: its index, its errors
//! and its decode step. lz4's pass answers every hook with nothing, its
//! decodes charged the legacy frame's bound at open
//! (`docs/design/decisions.md`, "D285").

use std::sync::Arc;

use pgdt_core::Result;

use super::super::super::first_pass::codec::{
    Decode, ForwardDecode, Mark, PalletDecode, PassCodec, PassIndex, Step,
};
use super::super::super::{CompressionIndex, WindowProvider, WindowSpend};
use super::super::{LZ4, Lz4Index, lz4_error};

/// lz4, as the first pass reads it.
pub(crate) struct Lz4;

impl PassCodec for Lz4 {
    const CODEC: &'static str = LZ4;
    const A_CODEC: &'static str = "an lz4";
    const KEPT: &'static str = "an lz4 first pass's frontier";

    type Index = pgdt_lz4_seek::Index;
    type Frontier = pgdt_lz4_seek::Forward;
    type Forward = pgdt_lz4_seek::Forward;
    type Read = pgdt_lz4_seek::PalletRead;

    fn resume(index: &Self::Index, window: &[u8]) -> Result<Self::Forward> {
        pgdt_lz4_seek::Forward::resume(index, window).map_err(lz4_error)
    }

    fn begin(index: &Self::Index, at: usize, window: &[u8]) -> Option<Result<Self::Read>> {
        index.pallet(at).map(|task| task.begin(window).map_err(lz4_error))
    }

    fn compression_index(
        index: Self::Index,
        windows: Arc<dyn WindowProvider>,
        spend: WindowSpend,
    ) -> CompressionIndex {
        CompressionIndex::Lz4(Lz4Index { index, windows: Some(windows), spend: Some(spend) })
    }
}

impl PassIndex for pgdt_lz4_seek::Index {
    fn parcel_spacing(&self) -> u64 {
        self.spacing().get()
    }

    fn checkpoint_count(&self) -> usize {
        self.checkpoints().len()
    }

    fn mark(&self, at: usize) -> Mark {
        let checkpoint = &self.checkpoints()[at];
        Mark { plaintext: checkpoint.plaintext, window_len: checkpoint.window_len() }
    }

    fn pallet_at(&self, plaintext: u64) -> Option<usize> {
        pgdt_lz4_seek::Index::pallet_at(self, plaintext)
    }

    fn is_complete(&self) -> bool {
        pgdt_lz4_seek::Index::is_complete(self)
    }

    fn plaintext_end(&self) -> Option<u64> {
        self.end().map(|end| end.plaintext)
    }

    fn pallet_count(&self) -> usize {
        pgdt_lz4_seek::Index::pallet_count(self)
    }

    fn frame_count(&self) -> u64 {
        pgdt_lz4_seek::Index::frame_count(self)
    }
}

impl Decode for pgdt_lz4_seek::Forward {
    fn position(&self) -> u64 {
        pgdt_lz4_seek::Forward::position(self)
    }

    fn compressed_position(&self) -> u64 {
        pgdt_lz4_seek::Forward::compressed_position(self)
    }

    fn step(&mut self, input: &[u8], out: &mut [u8]) -> Result<Step> {
        let step = self.read(input, out).map_err(lz4_error)?;
        let checkpoint = step.checkpoint.map(|c| c.offset);
        let moved = checkpoint.is_some() || step.progress != pgdt_lz4_seek::Progress::default();
        Ok(Step {
            produced: step.progress.produced,
            checkpoint,
            parcel: checkpoint,
            moved,
            waits: false,
        })
    }
}

impl ForwardDecode for pgdt_lz4_seek::Forward {
    type Index = pgdt_lz4_seek::Index;

    fn window(&self) -> &[u8] {
        pgdt_lz4_seek::Forward::window(self)
    }

    fn withdraw(&mut self) {
        pgdt_lz4_seek::Forward::withdraw(self);
    }

    fn index(&self) -> Self::Index {
        pgdt_lz4_seek::Forward::index(self)
    }

    fn finish(self) -> Result<Self::Index> {
        pgdt_lz4_seek::Forward::finish(self).map_err(lz4_error)
    }
}

impl Decode for pgdt_lz4_seek::PalletRead {
    fn position(&self) -> u64 {
        pgdt_lz4_seek::PalletRead::position(self)
    }

    fn compressed_position(&self) -> u64 {
        pgdt_lz4_seek::PalletRead::compressed_position(self)
    }

    /// Fed no further than the pallet's own compressed extent, so its refusal
    /// of a pallet running on past where the index says it ends is about the
    /// file, never about bytes over-supplied.
    fn input_end(&self) -> Option<u64> {
        Some(self.task().compressed_range().end)
    }

    fn step(&mut self, input: &[u8], out: &mut [u8]) -> Result<Step> {
        let progress = self.read(input, out).map_err(lz4_error)?;
        let moved = progress != pgdt_lz4_seek::Progress::default() || self.is_finished();
        Ok(Step {
            produced: progress.produced,
            checkpoint: None,
            parcel: None,
            moved,
            waits: false,
        })
    }

    fn pallet_ended(&self) -> bool {
        self.is_finished()
    }
}

impl PalletDecode for pgdt_lz4_seek::PalletRead {
    fn pallet(&self) -> usize {
        self.task().pallet()
    }
}
