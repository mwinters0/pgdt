//! What the first pass reads of `pgdt_zstd_seek`: its index, its
//! errors and its decode step; and zstd's hooks, a frame wider than the pass
//! was charged held to the run's floor (`docs/design/decisions.md`, "D289")
//! and a seek table the pass sets aside said once.

use std::sync::Arc;

use pgdt_core::{Error, Result};

use super::super::super::first_pass::Named;
use super::super::super::first_pass::codec::{
    Decode, ForwardDecode, Mark, PalletDecode, PassCodec, PassIndex, Step,
};
use super::super::super::{CompressionIndex, INPUT_CHUNK, WindowProvider, WindowSpend};
use super::super::{ZSTD, ZstdIndex, widest_window, zstd_error};
use crate::ledger::RunFloor;

/// What one forward decode of the pass holds besides the plaintext it hands
/// out, inside frames declaring `window`: the decode itself, the window read
/// as a decode behind the frontier begins, and the compressed input chunk,
/// a decode resumed inside a frame holding libzstd's copy of its window in
/// place of that window (`pgdt_zstd_seek::decoder_bytes`). **Charged the widest window the pass knows at open** — its first frame's,
/// or a resumed index's widest (`docs/design/decisions.md`, "D287"), an archive entry's what its
/// archive's readers are charged — a later
/// frame declaring a wider one refused where its decode passes what the
/// run's floor leaves ("D289").
pub(super) fn decode_bytes(window: u64) -> u64 {
    pgdt_zstd_seek::decoder_bytes(window) + pgdt_zstd_seek::window_bytes(window) + INPUT_CHUNK
}

/// zstd, as the first pass reads it, and what its hooks keep.
pub(crate) struct Zstd {
    /// The window the pass was charged at open ([`super::sizing`]).
    charged: u64,
    /// The run's floor, where the run that reads has a limit: what a frame
    /// wider than `charged` is checked against.
    bound: Option<RunFloor>,
    /// What the pass's warnings and refusals call what it reads.
    named: Named,
    /// Whether the pass has said the frontier set its seek table aside.
    said_set_aside: bool,
}

impl Zstd {
    /// The pass over what is called `named`, charged frames declaring `charged`.
    pub(super) fn new(named: Named, charged: u64) -> Zstd {
        Zstd { charged, bound: None, named, said_set_aside: false }
    }

    /// **The widest window whose decode `holds` holds beside the one the
    /// pass was charged**: what the decode of a wider frame adds to the
    /// charged one, which the floor is net of already, is all it may add
    /// (`docs/design/decisions.md`, "D289").
    ///
    /// Deficiency register: `deficiency: KD233` — the ceiling counts one
    /// decode's growth, the frontier's, while a read behind the frontier
    /// inside the wider frame decodes it too (`Pass::begin_behind`), at the wider window, against the pass's charge of a
    /// second decode at the first frame's (`super::sizing`). So the band of
    /// allowances a lone wide frame is refused in at open is wider than the
    /// band the same frame is refused in after a narrower one, the difference
    /// running past its charge. **(c) unowned**; promoted by a concatenated
    /// zstd file whose later frames declare wider windows than its first, met
    /// in use.
    fn ceiling(&self, holds: u64) -> u64 {
        let charged = decode_bytes(self.charged);
        widest_window(self.charged, |window| decode_bytes(window) - charged <= holds)
    }
}

impl PassCodec for Zstd {
    const CODEC: &'static str = ZSTD;
    const A_CODEC: &'static str = "a zstd";
    const KEPT: &'static str = "a zstd first pass's frontier";

    type Index = pgdt_zstd_seek::Index;
    type Frontier = pgdt_zstd_seek::Forward;
    type Forward = pgdt_zstd_seek::Forward;
    type Read = pgdt_zstd_seek::PalletRead;

    fn resume(index: &Self::Index, window: &[u8]) -> Result<Self::Forward> {
        pgdt_zstd_seek::Forward::resume(index, window).map_err(zstd_error)
    }

    fn begin(index: &Self::Index, at: usize, window: &[u8]) -> Option<Result<Self::Read>> {
        index.pallet(at).map(|task| task.begin(window).map_err(zstd_error))
    }

    fn compression_index(
        index: Self::Index,
        windows: Arc<dyn WindowProvider>,
        spend: WindowSpend,
    ) -> CompressionIndex {
        CompressionIndex::Zstd(ZstdIndex { index, windows: Some(windows), spend: Some(spend) })
    }

    /// Say, once, that the frontier has set its seek table aside.
    fn heard(&mut self, frontier: &Self::Forward) {
        if !self.said_set_aside
            && let Some(cause) = frontier.set_aside()
        {
            self.said_set_aside = true;
            tracing::warn!(
                source = %self.named.source(),
                codec = %ZSTD,
                %cause,
                "zstd seek table set aside: the first pass contradicts it, so its checksums are \
                 not applied and the pass reads on unchecked",
            );
        }
    }

    fn bound(&mut self, floor: Option<RunFloor>) {
        self.bound = floor;
    }

    /// **A forward decode refuses a frame whose decode the run's floor cannot
    /// hold beside its charge**, at that frame's header, before a decoder or
    /// history is built for it; a run without limit lifts the ceiling
    /// (`docs/design/decisions.md`, "D289").
    fn window_ceiling(&self) -> Option<u64> {
        self.bound.as_ref().map(|floor| self.ceiling(floor.holds()))
    }

    /// `error` as the run's refusal where it is a forward decode meeting a
    /// frame wider than its ceiling: the frame's whole decode, past what the
    /// floor holds before the charged one, naming the least allowance whose
    /// floor holds the difference (`docs/design/decisions.md`, "D289").
    fn refused(&self, error: Error, reached: u64) -> Error {
        let cause = error.codec_cause::<pgdt_zstd_seek::Error>();
        match (cause, &self.bound) {
            (Some(&pgdt_zstd_seek::Error::WindowCeiling { offset, window, .. }), Some(floor)) => {
                let (decode, charged) = (decode_bytes(window), decode_bytes(self.charged));
                floor.wider_decode_refusal(self.named.at(offset, reached), decode, charged)
            }
            _ => error,
        }
    }
}

impl PassIndex for pgdt_zstd_seek::Index {
    fn parcel_spacing(&self) -> u64 {
        self.spacing().parcel.get()
    }

    fn checkpoint_count(&self) -> usize {
        self.checkpoints().len()
    }

    fn mark(&self, at: usize) -> Mark {
        let checkpoint = &self.checkpoints()[at];
        Mark { plaintext: checkpoint.plaintext, window_len: checkpoint.window_len() }
    }

    fn pallet_at(&self, plaintext: u64) -> Option<usize> {
        pgdt_zstd_seek::Index::pallet_at(self, plaintext)
    }

    fn is_complete(&self) -> bool {
        pgdt_zstd_seek::Index::is_complete(self)
    }

    fn plaintext_end(&self) -> Option<u64> {
        self.end().map(|end| end.plaintext)
    }

    fn pallet_count(&self) -> usize {
        pgdt_zstd_seek::Index::pallet_count(self)
    }

    fn frame_count(&self) -> u64 {
        pgdt_zstd_seek::Index::frame_count(self)
    }
}

impl Decode for pgdt_zstd_seek::Forward {
    fn position(&self) -> u64 {
        pgdt_zstd_seek::Forward::position(self)
    }

    fn compressed_position(&self) -> u64 {
        pgdt_zstd_seek::Forward::compressed_position(self)
    }

    fn step(&mut self, input: &[u8], out: &mut [u8]) -> Result<Step> {
        let step = self.read(input, out).map_err(zstd_error)?;
        let (checkpoint, parcel) = (step.checkpoint.map(|c| c.offset), step.parcel_start);
        let moved = parcel.is_some() || step.progress != pgdt_zstd_seek::Progress::default();
        Ok(Step { produced: step.progress.produced, checkpoint, parcel, moved, waits: false })
    }
}

impl ForwardDecode for pgdt_zstd_seek::Forward {
    type Index = pgdt_zstd_seek::Index;

    fn window(&self) -> &[u8] {
        pgdt_zstd_seek::Forward::window(self)
    }

    fn withdraw(&mut self) {
        pgdt_zstd_seek::Forward::withdraw(self);
    }

    fn limit_window(&mut self, widest: Option<u64>) {
        pgdt_zstd_seek::Forward::limit_window(self, widest);
    }

    fn index(&self) -> Self::Index {
        pgdt_zstd_seek::Forward::index(self)
    }

    fn finish(self) -> Result<Self::Index> {
        pgdt_zstd_seek::Forward::finish(self).map_err(zstd_error)
    }
}

impl Decode for pgdt_zstd_seek::PalletRead {
    fn position(&self) -> u64 {
        pgdt_zstd_seek::PalletRead::position(self)
    }

    fn compressed_position(&self) -> u64 {
        pgdt_zstd_seek::PalletRead::compressed_position(self)
    }

    /// Fed no further than the pallet's own compressed extent, so its refusal
    /// of a pallet running on past where the index says it ends is about the
    /// file, never about bytes over-supplied.
    fn input_end(&self) -> Option<u64> {
        Some(self.task().compressed_range().end)
    }

    fn step(&mut self, input: &[u8], out: &mut [u8]) -> Result<Step> {
        let progress = self.read(input, out).map_err(zstd_error)?;
        let moved = progress != pgdt_zstd_seek::Progress::default() || self.is_finished();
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

impl PalletDecode for pgdt_zstd_seek::PalletRead {
    fn pallet(&self) -> usize {
        self.task().pallet()
    }
}
