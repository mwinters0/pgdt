//! A zlib stream's first pass, the serial pass ([`Pass`]) run by the
//! codec-neutral shell ([`FirstPass`]), and what that pass reads of
//! `pgdt_gzip_seek`: its index, its errors and its decode step
//! (`docs/design/decisions.md`, "D326"). A stream's end need not be stated,
//! which a pass cut into chunks has to be told ("D331").

use std::num::NonZeroU64;
use std::sync::Arc;

use pgdt_core::Result;
use pgdt_gzip_seek::Framing;

use super::super::super::first_pass::serial::{
    Decode, Mark, Pass, SKIP_SCRATCH, SerialCodec, SerialForward, SerialIndex, SerialRead, Step,
};
use super::super::super::first_pass::{Feed, FirstPass, Named, PassWindows, Sizing, Started};
use super::super::super::window::WindowStore;
use super::super::super::{CompressionIndex, WindowProvider, WindowSpend};
use super::super::{GZIP, GzipIndex, gzip_error, parcel_opens};
use super::{DECODE_BYTES, SPILLING};

/// A zlib stream read by its first pass, building its index as a forward
/// decode reaches each checkpoint.
///
/// **What the frontier hands out is checked at the stream's end**, by the
/// Adler-32 its trailer holds; each parcel's CRC-32 is recorded from the
/// plaintext this pass decodes, and a read behind the frontier inside a closed
/// pallet is compared against it, as [`Pass`] leaves the pallet.
pub(crate) type ZlibFirstPass = FirstPass<Pass<Zlib>>;

impl FirstPass<Pass<Zlib>> {
    /// A pass from the stream's first byte, placing checkpoints at `store`'s
    /// spacing and keeping their windows in it, its status lines naming the
    /// stream `named`. `end` is where the stream ends, `None` where nothing
    /// states it.
    ///
    /// # Errors
    ///
    /// The inflater's, where it cannot be made.
    pub(crate) fn fresh(
        named: Named,
        feed: Feed,
        end: Option<u64>,
        store: &WindowStore,
    ) -> Result<ZlibFirstPass> {
        Self::spaced(named, feed, end, store.spacing(), store)
    }

    /// [`FirstPass::fresh`], placing checkpoints at `spacing`.
    pub(crate) fn spaced(
        named: Named,
        feed: Feed,
        end: Option<u64>,
        spacing: NonZeroU64,
        store: &WindowStore,
    ) -> Result<ZlibFirstPass> {
        let frontier = pgdt_gzip_seek::Forward::new(Framing::Zlib, spacing).map_err(gzip_error)?;
        // The stream's start is a checkpoint the pass places with its first
        // step, so none is held yet.
        let windows = PassWindows::fresh(0, store, &SPILLING);
        let pass = Pass::new(Zlib, end, frontier, 0, Arc::new(windows));
        Ok(FirstPass::over(named, feed, end, pass, SIZING, Started::Fresh))
    }
}

/// What any pass over a zlib stream holds.
pub(in crate::source::compressed) fn serial_sizing() -> Sizing {
    SIZING
}

/// What the pass holds, running nothing ahead of its frontier: one chunk,
/// and no task.
const SIZING: Sizing = Sizing {
    chunks: 1,
    pass_bytes: 2 * DECODE_BYTES + SKIP_SCRATCH as u64,
    decoder_bytes: DECODE_BYTES,
    task_bytes: 0,
    reader_bytes: DECODE_BYTES + SKIP_SCRATCH as u64,
    #[cfg(any(feature = "http", test))]
    piece: PIECE,
    #[cfg(any(feature = "http", test))]
    download_bytes: 2 * PIECE.get(),
};

/// A fetched download's piece: the input chunk, so the frontier's refill is
/// one piece's rest.
#[cfg(any(feature = "http", test))]
const PIECE: NonZeroU64 = NonZeroU64::new(super::super::INPUT_CHUNK).unwrap();

/// A zlib stream, as the serial pass reads it, every hook answered with
/// nothing: any stream's decode is held within what the pass is charged.
pub(crate) struct Zlib;

impl SerialCodec for Zlib {
    const CODEC: &'static str = GZIP;
    const A_CODEC: &'static str = "a gzip";
    const KEPT: &'static str = "a gzip first pass's frontier";

    type Index = pgdt_gzip_seek::Index;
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
}

impl SerialIndex for pgdt_gzip_seek::Index {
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

    /// The one member a zlib stream is read as.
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
        Ok(Step { produced: step.progress.produced, checkpoint, parcel, moved })
    }
}

impl SerialForward for pgdt_gzip_seek::Forward {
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
        Ok(Step { produced: progress.produced, checkpoint: None, parcel: None, moved })
    }

    fn pallet_ended(&self) -> bool {
        self.is_finished()
    }
}

impl SerialRead for pgdt_gzip_seek::PalletRead {
    fn pallet(&self) -> usize {
        self.task().pallet()
    }
}

#[cfg(test)]
mod tests;
