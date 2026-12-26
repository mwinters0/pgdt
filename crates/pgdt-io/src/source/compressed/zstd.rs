//! The zstd adapter: the codec over `pgdt_zstd_seek`'s checkpoints, each pallet
//! decoded from its checkpoint with the window its provider reads, and the
//! bridge from a [`Positioned`] read to the bytes a `pgdt_zstd_seek` decode is
//! fed — with its submodules, what the serial first pass finding a file's
//! checkpoints reads of `pgdt_zstd_seek`, the seek table a local seekable-format file's index is read
//! from instead, the layout the index names and an archive entry's stream, the
//! only production modules of the compressed layer naming
//! `pgdt_zstd_seek`.

use std::ops::Range;

use pgdt_core::{Error, Result};

use super::{
    Codec, CompressionIndex, INPUT_CHUNK, PalletRead, ParcelMark, Parcels, Steps, read_parcel,
    short_read, skip_parcel,
};
use crate::source::positioned::Positioned;

mod checkpoints;
mod first_pass;
#[cfg(any(test, feature = "test-support"))]
pub(crate) mod held;
mod seekable;
mod stream;

#[cfg(feature = "serde")]
pub(in crate::source::compressed) use self::checkpoints::Parts;
pub use self::checkpoints::ZstdIndex;
pub(crate) use self::checkpoints::{FrameHead, ZSTD_HEADER_MAX, is_zstd};
pub(crate) use self::first_pass::ZstdFirstPass;
pub(super) use self::first_pass::sizing as pass_sizing;
#[cfg(feature = "http")]
pub(crate) use self::seekable::fetch_table;
pub(crate) use self::seekable::{Table, read_table};
pub(crate) use self::stream::file_stream;

/// The format's name, which the codec error and a message carry.
const ZSTD: &str = "zstd";

/// How many plaintext bytes a piecewise read throws away per decoder call
/// while skipping to its first wanted byte, or draining a pallet to its check:
/// on the stack, as the other adapters' is.
const SKIP_CHUNK: usize = 4096;

/// What one decode inside a frame declaring `window` holds besides its
/// output: what the frame makes the decode hold, and the window read as it
/// begins, dropped once the decode holds its copy
/// (`docs/design/decisions.md`, "D287").
fn decoder_bytes(window: u64) -> u64 {
    pgdt_zstd_seek::decoder_bytes(window) + pgdt_zstd_seek::window_bytes(window)
}

/// **The widest window `admits` admits**, `least` where it admits none wider:
/// what a decode held to a run's floor is told to refuse a frame past
/// (`docs/design/decisions.md`, "D289"). What a decode holds grows with its
/// window, so every one up to the answer is admitted.
fn widest_window(least: u64, admits: impl Fn(u64) -> bool) -> u64 {
    if admits(pgdt_zstd_seek::WINDOW_MAX) {
        return pgdt_zstd_seek::WINDOW_MAX;
    }
    let (mut admitted, mut refused) = (least, pgdt_zstd_seek::WINDOW_MAX);
    while refused - admitted > 1 {
        let mid = admitted + (refused - admitted) / 2;
        match admits(mid) {
            true => admitted = mid,
            false => refused = mid,
        }
    }
    admitted
}

impl FrameHead<'_> {
    /// What the header of the file's first zstd frame states: what a fresh
    /// pass derives its spacing from and is charged by before it reads a
    /// block (`docs/design/decisions.md`, "D286", "D287").
    ///
    /// # Errors
    ///
    /// `pgdt_zstd_seek`'s, as the codec error: a header that is not zstd's
    /// or is cut short, one declaring a window past what libzstd decodes, and
    /// one naming a dictionary, refused naming its ID.
    pub(crate) fn descriptor(&self) -> pgdt_core::Result<pgdt_zstd_seek::Descriptor> {
        let (header, at) =
            if is_zstd(self.leading) { (self.leading, 0) } else { (self.behind, self.behind_at) };
        pgdt_zstd_seek::Descriptor::read(header, at).map_err(zstd_error)
    }
}

/// A `pgdt_zstd_seek` failure as this crate's codec error, naming its format.
fn zstd_error(cause: pgdt_zstd_seek::Error) -> Error {
    Error::codec(ZSTD, cause)
}

/// Whether `error` is `pgdt_zstd_seek` saying its input ended early.
pub(super) fn ends_inside(error: &Error) -> bool {
    matches!(error.codec_cause(), Some(pgdt_zstd_seek::Error::Truncated { .. }))
}

/// Whether `error` is `pgdt_zstd_seek`, or this adapter on its behalf,
/// refusing an index handed in as not describing the file
/// ([`super::index_refused`]).
///
/// Deficiency register: `deficiency: KD229` — `Forward::resume` also refuses
/// a saved window whose entropy will not load, as `Error::RepeatOffset`,
/// `Error::Table` or `Error::Zstd` (a block checkpoint's window with its
/// first repeat offset zeroed), which this does not match, so `open` answers
/// that cache with the error rather than `Recognized::Mismatch`. A cache
/// damaged since its save never reaches here, its window's CRC-32 refusing
/// it first (`docs/design/decisions.md`, "D114"), so only a window saved so
/// does. **(c) unowned**; promoted by such a cache met in use.
pub(super) fn refuses_index(error: &Error) -> bool {
    matches!(error.codec_cause(), Some(pgdt_zstd_seek::Error::InvalidIndex { .. }))
}

/// A zstd file's pallets as the compressed arms read them, each the span from
/// one checkpoint to the next.
///
/// **The index and its window provider, and what is read off them once**: a
/// [`pgdt_zstd_seek::PalletTask`] holds no index, sharing its parcel starts by
/// count, so naming a pallet takes no lock, and a pallet's window is read as its decode begins and
/// dropped once the decode holds it.
pub(super) struct ZstdCodec {
    layout: ZstdIndex,
    compressed_size: u64,
    parcels: Parcels,
    decoder_bytes: u64,
}

impl ZstdCodec {
    /// The codec over a complete index, checked against the compressed file's
    /// own length, **reading no bytes**: an index ending elsewhere than the
    /// file is `pgdt_zstd_seek::Error::InvalidIndex` ([`refuses_index`]).
    ///
    /// An index that stops short of the file's end is refused as a caller's
    /// error rather than as another file's: only a first pass continues one,
    /// which [`open`](crate::open) runs over it. So is one whose pallets begin
    /// with a window and no provider to read it through.
    pub(super) fn over(layout: ZstdIndex, stored_size: u64) -> Result<Self> {
        let Some(compressed_size) = layout.compressed_size() else {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "a zstd index that stops short of the file's end is continued only by a first \
                 pass, which `pgdt_io::open` runs over it",
            )));
        };
        if compressed_size != stored_size {
            return Err(zstd_error(pgdt_zstd_seek::Error::InvalidIndex {
                reason: "the index ends elsewhere than the file does",
            }));
        }
        let pallets = layout.pallet_count();
        if layout.windows.is_none()
            && (0..pallets).any(|pallet| layout.window_len(pallet) != Some(0))
        {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "a zstd index whose pallets begin with a window was handed in with no window \
                 provider to read them through",
            )));
        }
        // A pallet decode is charged the widest window any frame declares,
        // which a complete index states (`docs/design/decisions.md`, "D287").
        let largest = layout.index.largest_window().expect("a complete index counts a frame");
        let decoder_bytes = decoder_bytes(largest);
        // A decode rests at each parcel start's offset (D321), so each
        // parcel's extent runs from its start's to the next's.
        let parcels = Parcels::of((0..pallets).map(|pallet| {
            let (task, compressed) = (layout.task(pallet), layout.task(pallet).compressed_range());
            let marks: Vec<ParcelMark> = task
                .parcel_starts()
                .iter()
                .enumerate()
                .map(|(i, start)| match i {
                    0 => ParcelMark::at(start.plaintext, compressed.start),
                    _ => ParcelMark::at(start.plaintext, start.offset),
                })
                .collect();
            (task.plaintext_range(), compressed.end, marks)
        }));
        Ok(Self { layout, compressed_size, parcels, decoder_bytes })
    }

    /// Pallet `pallet`'s task, or the short read past the last.
    fn task(&self, pallet: usize) -> Result<pgdt_zstd_seek::PalletTask> {
        if pallet >= self.layout.pallet_count() {
            return Err(short_read());
        }
        Ok(self.layout.task(pallet))
    }

    /// A forward decode of pallet `pallet`, begun with its window, which is read
    /// here and dropped once the decode holds it.
    fn read(&self, pallet: usize) -> Result<ZstdRead> {
        let task = self.task(pallet)?;
        let mut window = vec![0u8; task.window_len()];
        if !window.is_empty() {
            let provider = self.layout.windows.as_ref().ok_or_else(|| {
                Error::Io(std::io::Error::other("a zstd pallet's window has no provider"))
            })?;
            provider.read_window(pallet, &mut window)?;
        }
        let read = task.begin(&window).map_err(zstd_error)?;
        let compressed = task.compressed_range();
        Ok(ZstdRead { read, compressed, input: Vec::new(), input_at: 0, input_len: 0 })
    }

    /// The input term a decode over a source that lends nothing holds:
    /// capped by the file rather than its widest pallet, which a first pass's
    /// budget widens, so a file's charge is the same at any share
    /// (`docs/design/decisions.md`, "D322").
    fn input_chunk(&self) -> u64 {
        INPUT_CHUNK.min(self.compressed_size)
    }
}

impl Codec for ZstdCodec {
    fn name(&self) -> &'static str {
        ZSTD
    }

    fn index(&self) -> CompressionIndex {
        CompressionIndex::Zstd(self.layout.clone())
    }

    fn plaintext_size(&self) -> u64 {
        self.layout.uncompressed_size()
    }

    fn compressed_size(&self) -> u64 {
        self.compressed_size
    }

    fn pallet_count(&self) -> usize {
        self.layout.pallet_count()
    }

    /// The pallets from the last one beginning at or before `range.start` to
    /// the last one beginning before `range.end` — so an empty pallet at a
    /// frame boundary is never where a read begins.
    fn pallets_in(&self, range: Range<u64>) -> Range<usize> {
        let pallets = self.layout.pallet_count();
        if range.is_empty() || range.start >= self.plaintext_size() {
            return pallets..pallets;
        }
        let checkpoints = &self.layout.index.checkpoints()[..pallets];
        let first = checkpoints.partition_point(|c| c.plaintext <= range.start).saturating_sub(1);
        let end = checkpoints.partition_point(|c| c.plaintext < range.end);
        first..end.max(first)
    }

    fn plaintext(&self, pallet: usize) -> Option<Range<u64>> {
        self.task(pallet).ok().map(|task| task.plaintext_range())
    }

    /// From the pallet's checkpoint to the next, or the file's end: what a fetch
    /// must hold for its decode to reach every check its frames carry.
    fn compressed(&self, pallet: usize) -> Option<Range<u64>> {
        self.task(pallet).ok().map(|task| task.compressed_range())
    }

    fn parcels(&self) -> &Parcels {
        &self.parcels
    }

    /// The decode and the compressed input chunk it pulls through over a
    /// source that lends nothing.
    fn pulling_footprint(&self) -> u64 {
        self.lending_footprint() + self.input_chunk()
    }

    /// The decode alone: a lending source is fed from where it holds its
    /// bytes, so no input chunk is built.
    fn lending_footprint(&self) -> u64 {
        self.decoder_bytes
    }

    fn decode(&self, pallet: usize, source: &dyn Positioned, out: &mut [u8]) -> Result<()> {
        let mut read = self.read(pallet)?;
        let mut filled = 0usize;
        while filled < out.len() {
            let got = read.produce(source, &mut out[filled..])?;
            if got == 0 {
                return Err(short_read());
            }
            filled += got;
        }
        read.drain(source)
    }

    fn begin(&self, pallet: usize, _source: &dyn Positioned) -> Result<Box<dyn PalletRead>> {
        Ok(Box::new(self.read(pallet)?))
    }
}

/// One `pgdt_zstd_seek::PalletRead`, fed from a [`Positioned`] read: out of the
/// bytes a fetched window lends, or through a chunk pulled from a file.
///
/// **Fed no further than the pallet's own compressed extent**, so the decode's
/// refusal of a pallet running on past where its index says it ends is about
/// the file, never about bytes the feed over-supplied.
struct ZstdRead {
    read: pgdt_zstd_seek::PalletRead,
    /// The pallet's compressed extent.
    compressed: Range<u64>,
    /// The pulled chunk, built on the first pull and only over a source that
    /// lends nothing.
    input: Vec<u8>,
    /// The compressed offset of `input`'s first byte.
    input_at: u64,
    /// How many of `input`'s bytes the last pull filled.
    input_len: usize,
}

impl ZstdRead {
    /// One decoder call into `out`, fed the pallet's bytes from where the decode
    /// has got to, answering how much plaintext it produced — possibly none,
    /// where the call read a header or gathered a block arriving in pieces.
    /// Fed nothing only once the pallet's bytes, or those the source holds,
    /// are all taken, where what is left is plaintext a block decoded earlier.
    fn step(&mut self, source: &dyn Positioned, out: &mut [u8]) -> Result<usize> {
        let at = self.read.compressed_position();
        // No further than the source holds: a parcel's window ends at its
        // parcel's, where the decode stops (`docs/design/decisions.md`, "D323").
        let end =
            source.held_end().map_or(self.compressed.end, |held| held.min(self.compressed.end));
        let want = end.saturating_sub(at);
        let want = usize::try_from(want).map_err(|_| short_read())?;
        let Self { read, compressed, input, input_at, input_len } = self;
        let fed: &[u8] = if want == 0 {
            &[]
        } else if let Some(lent) = source.slice_at(at, want) {
            lent
        } else {
            let held = at >= *input_at && at < *input_at + *input_len as u64;
            if !held {
                if input.is_empty() {
                    let pallet = compressed.end - compressed.start;
                    input.resize(usize::try_from(INPUT_CHUNK.min(pallet)).unwrap_or(0), 0);
                }
                let n = input.len().min(want);
                *input_len = source.read_at(at, &mut input[..n])?;
                *input_at = at;
                if *input_len == 0 {
                    return Err(short_read());
                }
            }
            &input[(at - *input_at) as usize..*input_len]
        };
        Ok(read.read(fed, out).map_err(zstd_error)?.produced)
    }

    /// Decoder calls until one produces plaintext or the pallet ends: the
    /// [`PalletRead::read`] contract, zero meaning the end.
    fn produce(&mut self, source: &dyn Positioned, out: &mut [u8]) -> Result<usize> {
        while !self.read.is_finished() {
            let produced = self.step(source, out)?;
            if produced > 0 {
                return Ok(produced);
            }
        }
        Ok(0)
    }

    /// Decode the rest of the pallet, discarding it, until its checks have been
    /// compared.
    fn drain(&mut self, source: &dyn Positioned) -> Result<()> {
        let mut skip = [0u8; SKIP_CHUNK];
        while !self.read.is_finished() {
            self.step(source, &mut skip)?;
        }
        Ok(())
    }
}

impl Steps for ZstdRead {
    fn parcel(&self) -> usize {
        self.read.parcel()
    }

    fn finished(&self) -> bool {
        self.read.is_finished()
    }

    fn step(&mut self, source: &dyn Positioned, out: &mut [u8]) -> Result<usize> {
        ZstdRead::step(self, source, out)
    }
}

impl PalletRead for ZstdRead {
    fn position(&self) -> u64 {
        self.read.position()
    }

    fn is_finished(&self) -> bool {
        self.read.is_finished()
    }

    fn compressed_position(&self) -> Option<u64> {
        Some(self.read.compressed_position())
    }

    fn parcel(&self) -> usize {
        self.read.parcel()
    }

    fn read_parcel(&mut self, source: &dyn Positioned, nth: usize, out: &mut [u8]) -> Result<()> {
        read_parcel(self, source, nth, out)
    }

    fn skip_parcel(&mut self, source: &dyn Positioned) -> Result<()> {
        skip_parcel(self, source)
    }

    fn advance_to(&mut self, source: &dyn Positioned, to: u64) -> Result<()> {
        let mut skip = [0u8; SKIP_CHUNK];
        while self.read.position() < to {
            let n = usize::try_from(to - self.read.position()).unwrap_or(SKIP_CHUNK);
            if self.produce(source, &mut skip[..n.min(SKIP_CHUNK)])? == 0 {
                return Err(short_read());
            }
        }
        Ok(())
    }

    fn read(&mut self, source: &dyn Positioned, out: &mut [u8]) -> Result<usize> {
        self.produce(source, out)
    }

    /// Every zstd pallet is checked once it is decoded to its end — a pass's
    /// by its CRC-32, a seek table's by its frames' entries — so leaving one
    /// always decodes its rest.
    fn complete(mut self: Box<Self>, source: &dyn Positioned) -> Result<()> {
        self.drain(source)
    }
}

#[cfg(test)]
mod tests;
