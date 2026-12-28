//! What the first pass reads of `pgdt_gzip_seek`, over a gzip file and a zlib
//! stream alike: its index, its errors and its decode steps
//! (`docs/design/decisions.md`, "D326").

use std::marker::PhantomData;
use std::sync::Arc;

use pgdt_core::Result;

use super::super::super::first_pass::codec::{
    Decode, ForwardDecode, Mark, PalletDecode, PassCodec, PassIndex, Step,
};
use super::super::super::{CompressionIndex, WindowProvider, WindowSpend};
use super::super::{GZIP, GzipIndex, gzip_error, parcel_opens};

/// gzip, as the first pass reads it with `F` its frontier: a gzip file's, which
/// runs tasks ahead of itself, or a zlib stream's, a plain forward decode. Every
/// hook bounding a decode is answered with nothing: any stream's is held within
/// what the pass is charged.
pub(crate) struct Deflate<F>(PhantomData<F>);

impl<F> Deflate<F> {
    pub(super) fn new() -> Deflate<F> {
        Deflate(PhantomData)
    }
}

impl<F> PassCodec for Deflate<F>
where
    F: ForwardDecode<Index = pgdt_gzip_seek::Index> + 'static,
{
    const CODEC: &'static str = GZIP;
    const A_CODEC: &'static str = "a gzip";
    const KEPT: &'static str = "a gzip first pass's frontier";

    type Index = pgdt_gzip_seek::Index;
    type Frontier = F;
    type Forward = pgdt_gzip_seek::Forward;
    type Read = pgdt_gzip_seek::PalletRead;

    fn resume(index: &Self::Index, window: &[u8]) -> Result<Self::Forward> {
        pgdt_gzip_seek::Forward::resume(index, window).map_err(gzip_error)
    }

    fn begin(index: &Self::Index, at: usize, window: &[u8]) -> Option<Result<Self::Read>> {
        index.pallet(at).map(|task| task.begin(window).map_err(gzip_error))
    }

    fn compression_index(
        index: Self::Index,
        windows: Arc<dyn WindowProvider>,
        spend: WindowSpend,
    ) -> CompressionIndex {
        CompressionIndex::Gzip(GzipIndex { index, windows: Some(windows), spend: Some(spend) })
    }

    /// Its frames named as gzip names them.
    fn say_complete(index: &Self::Index, named: &str) {
        let (pallets, members) = (index.pallet_count(), index.member_count());
        tracing::info!(
            source = %named,
            codec = %GZIP,
            pallets,
            members,
            "first pass complete, the index built",
        );
    }
}

impl PassIndex for pgdt_gzip_seek::Index {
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
        pgdt_gzip_seek::Index::pallet_at(self, plaintext)
    }

    fn is_complete(&self) -> bool {
        pgdt_gzip_seek::Index::is_complete(self)
    }

    fn plaintext_end(&self) -> Option<u64> {
        self.end().map(|end| end.plaintext)
    }

    fn pallet_count(&self) -> usize {
        pgdt_gzip_seek::Index::pallet_count(self)
    }

    /// Its members, a zlib stream being read as one.
    fn frame_count(&self) -> u64 {
        self.member_count()
    }
}

impl Decode for pgdt_gzip_seek::Forward {
    fn position(&self) -> u64 {
        pgdt_gzip_seek::Forward::position(self)
    }

    fn compressed_position(&self) -> u64 {
        pgdt_gzip_seek::Forward::compressed_position(self)
    }

    fn step(&mut self, input: &[u8], out: &mut [u8]) -> Result<Step> {
        let step = self.read(input, out).map_err(gzip_error)?;
        let checkpoint = step.checkpoint.map(|c| c.bit / 8);
        let parcel = step.checkpoint.map(|c| parcel_opens(c.bit));
        let moved = checkpoint.is_some() || step.progress != pgdt_gzip_seek::Progress::default();
        Ok(Step { produced: step.progress.produced, checkpoint, parcel, moved, waits: false })
    }
}

impl ForwardDecode for pgdt_gzip_seek::Forward {
    type Index = pgdt_gzip_seek::Index;

    fn window(&self) -> &[u8] {
        pgdt_gzip_seek::Forward::window(self)
    }

    fn withdraw(&mut self) {
        pgdt_gzip_seek::Forward::withdraw(self);
    }

    fn index(&self) -> Self::Index {
        pgdt_gzip_seek::Forward::index(self)
    }

    fn finish(self) -> Result<Self::Index> {
        pgdt_gzip_seek::Forward::finish(self).map_err(gzip_error)
    }
}

impl Decode for pgdt_gzip_seek::PalletRead {
    fn position(&self) -> u64 {
        pgdt_gzip_seek::PalletRead::position(self)
    }

    fn compressed_position(&self) -> u64 {
        pgdt_gzip_seek::PalletRead::compressed_position(self)
    }

    /// Fed no further than the pallet's own compressed extent, so its refusal
    /// of a pallet running on past where the index says it ends is about the
    /// stream, never about bytes over-supplied.
    fn input_end(&self) -> Option<u64> {
        Some(self.task().compressed_range().end)
    }

    fn step(&mut self, input: &[u8], out: &mut [u8]) -> Result<Step> {
        let progress = self.read(input, out).map_err(gzip_error)?;
        let moved = progress != pgdt_gzip_seek::Progress::default() || self.is_finished();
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

impl PalletDecode for pgdt_gzip_seek::PalletRead {
    fn pallet(&self) -> usize {
        self.task().pallet()
    }
}
