//! The compressed sources, written once over a codec: the codec trait each
//! container format implements, the live piecewise decode, the piece of a read
//! a pallet answers and the short read — above the two arms, the stream pulled
//! from and the transport fetched through, the parcel cache and budget
//! they decode into and what a stream's reader is charged against it, the compression index a cache persists, and each
//! codec's adapter, holding only what touches its crate
//! (`docs/design/decisions.md`, "D15").

use std::ops::Range;

use pgdt_core::{Error, Result};

mod budget;
mod charge;
mod codec;
mod deflate;
mod entry;
mod fetched;
mod file;
mod first_pass;
mod index;
mod lz4;
pub(crate) mod parcels;
mod spacing;
mod stream;
pub(crate) mod window;
mod xz;
mod zstd;

pub use self::budget::{CheckpointBudget, WindowSpend};
pub use self::deflate::GzipIndex;
#[cfg(any(test, feature = "test-support"))]
pub use self::deflate::held::indexed_in_memory as gzip_indexed_in_memory;
#[cfg(test)]
pub(crate) use self::deflate::held::zlib_indexed_in_memory;
pub use self::fetched::FetchedCompressedSource;
pub use self::file::CompressedFileSource;
#[cfg(feature = "serde")]
pub use self::index::IndexTail;
#[cfg(feature = "test-support")]
pub use self::index::held::withdrawing as index_withdrawing;
pub use self::index::{CompressionIndex, FewPlaces};
pub(crate) use self::index::{Format, RECOGNITION_BYTES, Skippable};
pub use self::lz4::Lz4Index;
#[cfg(any(test, feature = "test-support"))]
pub use self::lz4::held::indexed_in_memory as lz4_indexed_in_memory;
pub use self::window::{
    KeptWindow, PlacedWindow, WindowFile, WindowKeeper, WindowPlace, WindowProvider, WindowStore,
};
pub use self::xz::SeekTable;
pub use self::zstd::ZstdIndex;
#[cfg(any(test, feature = "test-support"))]
pub use self::zstd::held::indexed_in_memory as zstd_indexed_in_memory;

pub(in crate::source) use self::charge::StreamCost;
use self::codec::INPUT_CHUNK;
pub(crate) use self::codec::{Codec, PalletRead, Parcels, short_read};
use self::codec::{ParcelMark, Steps, read_parcel, skip_parcel};
pub(crate) use self::deflate::{GzipFirstPass, ZlibFirstPass, is_bgzf};
pub(crate) use self::entry::ends_inside;
pub(crate) use self::first_pass::{Feed, Named};
pub(crate) use self::lz4::Lz4FirstPass;
use self::spacing::CHECKPOINT_SPACING;
pub use self::stream::EntryCodec;
pub(crate) use self::stream::{EntryStream, Fed, HeldIn, StreamBound};
#[cfg(any(feature = "http", test))]
pub(crate) use self::xz::walk_seek_table;
#[cfg(feature = "http")]
pub(crate) use self::zstd::fetch_table as fetch_zstd_table;
pub(crate) use self::zstd::{FrameHead, ZSTD_HEADER_MAX, ZstdFirstPass};
use super::positioned::Positioned;

/// The live piecewise decode: one [`PalletRead`] and the pallet it sits in, kept
/// between reads.
///
/// **It is the state machine both piecewise arms run**, handed the
/// [`Positioned`] a call reads through — the stream [`CompressedFileSource`]
/// pulls from, or a `HeldPallet`'s fetched parcel window. What the two arms do
/// not share is the loop around it, their scheduling differing: the local one
/// decodes a whole read on the one thread making it, the fetched one returns
/// to the runtime between parcels to fetch the next window
/// (`docs/design/decisions.md`, "D15", "D323").
///
/// **A kept handle continues a forward read** rather than restarting the
/// covering pallet, which is what keeps a forward scan of a single-pallet file
/// linear in the file rather than quadratic in it.
///
/// **Leaving a pallet checks what was read of it**, on either arm by one rule
/// ([`LivePallet::leave`]). The pallet a run's last read stopped inside is
/// left as that run's reading ends
/// ([`ByteRangeSource::complete_reads`](crate::ByteRangeSource::complete_reads)).
/// A handle is dropped unchecked only where its read failed or was
/// cancelled, or with its source.
struct LivePallet {
    /// Which pallet the handle is decoding.
    index: usize,
    /// The handle. Forward-only, so it serves a read at or after
    /// `read.position()` and nothing behind it.
    read: Box<dyn PalletRead>,
}

impl LivePallet {
    /// Begin pallet `index` out of `source`.
    fn begin(codec: &dyn Codec, index: usize, source: &dyn Positioned) -> Result<Self> {
        Ok(Self { index, read: codec.begin(index, source)? })
    }

    /// Whether this handle can serve `from` out of pallet `index`.
    ///
    /// **Continuing is never dearer than restarting**, so there is no
    /// arithmetic to do: restarting skips `from − pallet.start` and continuing
    /// skips `from − position`, and a live handle's position is never before
    /// its pallet's start.
    fn seats(&self, index: usize, from: u64) -> bool {
        self.index == index && !self.read.is_finished() && self.read.position() <= from
    }

    /// Skip forward to `from` and fill `out`, answering how many bytes the
    /// pallet had for it — the loop that turns a handle handing over one
    /// decoder call's output, and zero at the pallet's end, into this crate's
    /// fill contract.
    fn fill(&mut self, source: &dyn Positioned, from: u64, out: &mut [u8]) -> Result<usize> {
        self.read.advance_to(source, from)?;
        let mut filled = 0usize;
        while filled < out.len() {
            let got = self.read.read(source, &mut out[filled..])?;
            if got == 0 {
                break;
            }
            filled += got;
        }
        Ok(filled)
    }

    /// Leave the pallet at the parcel its decode is in, out of `parcels`, the
    /// file's: that parcel decoded to its end and checked, every one before
    /// it checked as the decode left it, and the pallet completed, its own
    /// checks with it, only where that parcel is its last. A parcel nothing of
    /// which was read, the decode standing at its start, owes nothing, and no
    /// parcel past it is decoded to be checked, so a run's outcome is the
    /// parcel path's whatever its budget (`docs/design/decisions.md`, "D323").
    fn leave(mut self, parcels: &Parcels, source: &dyn Positioned) -> Result<()> {
        if self.read.is_finished() {
            return Ok(());
        }
        let pallet = parcels.of_pallet(self.index);
        let at = pallet.start + self.read.parcel();
        let read_into =
            parcels.plaintext(at).is_some_and(|parcel| self.read.position() > parcel.start);
        if !read_into {
            return Ok(());
        }
        if at + 1 == pallet.end {
            return self.read.complete(source);
        }
        self.read.skip_parcel(source)
    }

    /// Which of the pallet's parcels the decode is in, counted from its first
    /// ([`PalletRead::parcel`]).
    fn parcel(&self) -> usize {
        self.read.parcel()
    }

    /// The compressed offset of the next byte the decode takes, where its
    /// codec says ([`PalletRead::compressed_position`]).
    fn compressed_position(&self) -> Option<u64> {
        self.read.compressed_position()
    }

    /// Decode the parcel the decode is in to its end, checked and discarded
    /// ([`PalletRead::skip_parcel`]).
    fn skip_parcel(&mut self, source: &dyn Positioned) -> Result<()> {
        self.read.skip_parcel(source)
    }

    /// Fill `out` from pallet `index` at `from` through the slot's handle: the
    /// live one where it can reach that byte, a fresh one otherwise, the pallet
    /// it leaves left first.
    ///
    /// This is the local arm's whole loop body, which decodes on the thread its
    /// read is made on; the fetched arm drives the
    /// same calls around an `await` instead
    /// ([`FetchedCompressedSource::read_in_pieces`]).
    fn serve(
        live: &mut Option<LivePallet>,
        codec: &dyn Codec,
        index: usize,
        source: &dyn Positioned,
        from: u64,
        out: &mut [u8],
    ) -> Result<usize> {
        if !live.as_ref().is_some_and(|seated| seated.seats(index, from)) {
            if let Some(leaving) = live.take() {
                leaving.leave(codec.parcels(), source)?;
            }
            *live = Some(LivePallet::begin(codec, index, source)?);
        }
        live.as_mut().expect("just seated").fill(source, from, out)
    }
}

/// Which part of a read `pallet` answers: where in the caller's buffer it lands,
/// the first plaintext offset wanted from it, and how many bytes — or `None`
/// where the two ranges do not actually overlap.
///
/// One function because all four read arms ask it of the same two ranges, and
/// four copies of the arithmetic can disagree about a boundary.
fn piece_of(pallet: Range<u64>, offset: u64, end: u64) -> Option<(usize, u64, usize)> {
    let from = pallet.start.max(offset);
    let to = pallet.end.min(end);
    if to <= from {
        return None;
    }
    Some((usize::try_from(from - offset).ok()?, from, usize::try_from(to - from).ok()?))
}

/// The codec an index describes, over a compressed file of `stored_size`
/// bytes, checked against that length without reading a byte — a seek
/// table's consistency here too, a gzip, lz4 or zstd index's where its parts are
/// read back (`pgdt_gzip_seek::Index::from_parts`); an index that does not describe the file is refused
/// ([`index_refused`]).
pub(in crate::source) fn codec_over(
    index: CompressionIndex,
    stored_size: u64,
) -> Result<std::sync::Arc<dyn Codec>> {
    match index {
        CompressionIndex::Xz(table) => {
            Ok(std::sync::Arc::new(xz::XzCodec::over(table, stored_size)?))
        }
        CompressionIndex::Gzip(index) => {
            Ok(std::sync::Arc::new(deflate::DeflateCodec::over(index, stored_size)?))
        }
        CompressionIndex::Lz4(index) => {
            Ok(std::sync::Arc::new(lz4::Lz4Codec::over(index, stored_size)?))
        }
        CompressionIndex::Zstd(index) => {
            Ok(std::sync::Arc::new(zstd::ZstdCodec::over(index, stored_size)?))
        }
    }
}

impl EntryCodec {
    /// A decode of an archive's one stream, held in `held`, from its first
    /// byte, refusing a frame `bound` cannot hold the decode of, no index kept:
    /// a custom archive's entry's, or a file a directory is read by, its rows
    /// aside.
    pub(crate) fn begin(
        self,
        bound: Option<StreamBound>,
        held: HeldIn,
    ) -> Result<Box<dyn EntryStream>> {
        Ok(match self {
            Self::Gzip => Box::new(deflate::entry_stream(held)?),
            Self::Lz4 => Box::new(lz4::entry_stream()),
            Self::Zstd => Box::new(zstd::ZstdStream::new(bound)),
        })
    }

    /// What a decode of a stream opening with `head` holds besides the
    /// plaintext it hands out and the compressed bytes it is fed: for zstd
    /// what the window its first frame declares sizes, which the least is
    /// taken of where `head` is no frame's header, its decode refusing it
    /// (`docs/design/decisions.md`, "D287"); for lz4 the most any frame makes
    /// it hold ("D285").
    pub(crate) fn decoder_bytes(self, head: &[u8]) -> u64 {
        match self {
            Self::Gzip => deflate::STREAM_BYTES,
            Self::Lz4 => lz4::STREAM_BYTES,
            Self::Zstd => zstd::stream_bytes(head),
        }
    }
}

/// Whether `error` is a codec refusing an index handed in as not describing
/// the file — what [`open`](crate::open) turns into
/// [`Recognized::Mismatch`](crate::Recognized::Mismatch) rather than a rebuild.
pub(crate) fn index_refused(error: &Error) -> bool {
    xz::refuses_table(error)
        || deflate::refuses_index(error)
        || lz4::refuses_index(error)
        || zstd::refuses_index(error)
}
