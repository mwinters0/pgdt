//! What a compressed file's codec answers the two arms: the `Codec` trait over
//! its pallets, the forward-only `PalletRead` handle, the `Positioned` read a
//! decode pulls its compressed bytes through and the local dump it reads, the
//! short read every arm and codec reports a read past the plaintext as, and
//! the input chunk a decode pulls, which every codec placing checkpoints
//! shares.

use std::ops::Range;
use std::path::{Path, PathBuf};

use pgdt_core::{Error, Result};

use super::CompressionIndex;
use crate::source::local::{OPEN_DUMP, READ_DUMP, dump_failure};

/// How many compressed bytes a decode over a source that lends nothing pulls
/// at a time, capped by its pallet's compressed extent and charged as capped by
/// the file's — and what a first pass's decode pulling its file reads a
/// refill of, a fetched one's being its download piece's rest (`KD152`):
/// `pgdt_xz_seek`'s own input chunk, so a gzip, lz4 or zstd reader is charged the
/// input term an `.xz` one is, under the resident bounds read off `.xz`
/// (`docs/design/decisions.md`, "D113").
pub(super) const INPUT_CHUNK: u64 = 1 << 20;

/// What a pallet decode reads its compressed bytes through: a file pulled from,
/// or a window of bytes already fetched, in the file's own coordinates.
///
/// **Fill-or-end**: a [`Positioned::read_at`] shorter than its buffer means
/// the file ended there and nothing else, and [`Positioned::slice_at`] lends a
/// range only where it holds every byte of it, declining being always
/// correct. A codec's adapter turns this into what its crate reads through —
/// `pgdt_xz_seek`'s source trait, or the bytes a `pgdt_gzip_seek` decode is fed — so the
/// arms name no codec's crate.
pub(crate) trait Positioned: Send + Sync {
    /// Fill `buf` with the bytes at `offset`, answering how many were written.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize>;
    /// The whole compressed file's length.
    fn size(&self) -> std::io::Result<u64>;
    /// The `len` bytes at `offset`, borrowed, where every one is held.
    fn slice_at(&self, _offset: u64, _len: usize) -> Option<&[u8]> {
        None
    }
    /// Where the bytes this source holds end, past which a decode is fed
    /// nothing: a fetched window's end, `None` for a file, which holds itself
    /// to its end. A decode reading one parcel's window stops at that
    /// parcel's end without being handed the rest of its pallet
    /// (`docs/design/decisions.md`, "D323").
    fn held_end(&self) -> Option<u64> {
        None
    }
}

/// A local compressed dump: the file, read positionally and never seeked, and
/// the path it was opened at, which every failure of it names.
///
/// **A read failing names the path inside its `io::Error`**, an
/// [`Error::File`] as the payload ([`Error::into_io`]), so [`Positioned`]
/// stays `io::Result` and no decode path changes: through `pgdt_xz_seek`'s error,
/// which wraps the read's, the payload's message names the file, and where no
/// codec wrapped it — gzip's, the adapter reading and feeding the bytes —
/// `From<io::Error>` hands back the [`Error::File`] itself.
/// *Rejected:* a path-carrying error type in the trait — `pgdt_xz_seek`'s source
/// trait answers `io::Result`, so its reads would carry ours as a payload all
/// the same.
pub(crate) struct DumpFile {
    file: std::fs::File,
    path: PathBuf,
}

impl DumpFile {
    /// The dump at `path`, opened for reading.
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path).map_err(dump_failure(OPEN_DUMP, path))?;
        Ok(Self { file, path: path.to_path_buf() })
    }

    /// The file at `path` opened for writing alone, so every read of it fails
    /// and a `stat` answers its length: a failing read on any filesystem.
    #[cfg(test)]
    pub(crate) fn unreadable(path: &Path) -> Self {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        Self { file, path: path.to_path_buf() }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// A `stat` of the file.
    pub(crate) fn metadata(&self) -> Result<std::fs::Metadata> {
        self.file.metadata().map_err(dump_failure(READ_DUMP, &self.path))
    }

    /// The file's modification time.
    pub(crate) fn modified(&self) -> Result<std::time::SystemTime> {
        self.metadata()?.modified().map_err(dump_failure(READ_DUMP, &self.path))
    }

    /// `cause`, met reading the file, as the `io::Error` naming it.
    fn failed(&self, cause: std::io::Error) -> std::io::Error {
        Error::file(READ_DUMP, &self.path, cause).into_io()
    }
}

/// Positioned reads on the file, looping past a short `pread` that is not the
/// file's end — what makes the fill-or-end contract true of a file. It holds
/// nothing, so it lends nothing.
#[cfg(unix)]
impl Positioned for DumpFile {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::os::unix::fs::FileExt;
        let mut done = 0;
        while done < buf.len() {
            match FileExt::read_at(&self.file, &mut buf[done..], offset + done as u64) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(self.failed(e)),
            }
        }
        Ok(done)
    }

    fn size(&self) -> std::io::Result<u64> {
        self.file.metadata().map(|m| m.len()).map_err(|e| self.failed(e))
    }
}

/// One compressed file's pallets, as both arms read them: an `.xz` file's
/// blocks or the spans between a gzip, lz4 or zstd file's checkpoints,
/// numbered in file order, and the parcels they hold ([`Parcels`]).
///
/// **What the arms need and nothing else** — each pallet's plaintext and
/// compressed ranges, its parcels, what a decoder holds, a pallet decoded whole
/// out of a positioned source, and a forward-only handle over one — so
/// the local arm and the fetched arm are each written once, and a codec is an
/// implementation of this rather than a third and fourth source
/// (`docs/design/decisions.md`, "D15").
///
/// **Object-safe, held as `Arc<dyn Codec>`**: the codec is chosen at run time,
/// by the file's first bytes or the index a cache hands back
/// (`docs/design/decisions.md`, "D15").
pub(crate) trait Codec: Send + Sync {
    /// The format's name, as a message and the codec error say it.
    fn name(&self) -> &'static str;
    /// What a cache persists to open this file again without rebuilding it
    /// (`docs/design/decisions.md`, "D18").
    fn index(&self) -> CompressionIndex;
    /// The file's whole plaintext length.
    fn plaintext_size(&self) -> u64;
    /// The compressed file's length, as the index describes it.
    fn compressed_size(&self) -> u64;
    /// How many pallets the file holds.
    fn pallet_count(&self) -> usize;
    /// The pallets whose plaintext overlaps `range`, as an index range.
    fn pallets_in(&self, range: Range<u64>) -> Range<usize>;
    /// Pallet `pallet`'s plaintext range, `None` past the last.
    fn plaintext(&self, pallet: usize) -> Option<Range<u64>>;
    /// Pallet `pallet`'s whole compressed extent — what a fetch must hold for a
    /// decode of it to reach its check — `None` past the last.
    fn compressed(&self, pallet: usize) -> Option<Range<u64>>;
    /// The file's parcels: what either arm decodes into a slot, a pallet's one
    /// at a time (`docs/design/decisions.md`, "D322", "D323").
    fn parcels(&self) -> &Parcels;
    /// What one decode retains besides its output over a source that lends
    /// nothing, so that the decoder builds its own input buffer.
    fn pulling_footprint(&self) -> u64;
    /// What one decode retains besides its output over a source that lends,
    /// so that no input buffer is built.
    fn lending_footprint(&self) -> u64;
    /// Decode pallet `pallet` whole into `out`, exactly its plaintext long,
    /// comparing its check before returning.
    fn decode(&self, pallet: usize, source: &dyn Positioned, out: &mut [u8]) -> Result<()>;
    /// A forward-only handle at the start of pallet `pallet`.
    fn begin(&self, pallet: usize, source: &dyn Positioned) -> Result<Box<dyn PalletRead>>;
}

/// A forward-only decode of one pallet, handed the source on every call rather
/// than holding it, which is what lets the fetched arm keep its window beside
/// the handle, or hand it a parcel's window a call, and the local arm its file
/// in the source.
pub(crate) trait PalletRead: Send {
    /// The plaintext offset the next byte read comes from.
    fn position(&self) -> u64;
    /// The compressed offset of the next byte the decode takes, where its
    /// codec says: what a fetch for the parcel it stands at begins at. `None`
    /// for `.xz`, whose block is one parcel, read out of its whole window.
    fn compressed_position(&self) -> Option<u64>;
    /// Whether the pallet has been read to its end.
    fn is_finished(&self) -> bool;
    /// Which of the pallet's parcels the decode is in, counted from its
    /// first, a parcel being left once it is checked; once finished, how many
    /// it holds.
    fn parcel(&self) -> usize;
    /// Decode parcel `nth` of the pallet into `out`, exactly its plaintext
    /// long, the parcels between here and it decoded, checked and discarded,
    /// returning once parcel `nth` is checked: what either arm's slot is
    /// filled by (`docs/design/decisions.md`, "D321", "D322"). A decode
    /// already past that parcel is the short read.
    fn read_parcel(&mut self, source: &dyn Positioned, nth: usize, out: &mut [u8]) -> Result<()>;
    /// Decode the parcel the decode is in to its end, checked and discarded:
    /// how the fetched arm passes the parcels before the one it wants, a
    /// window each.
    fn skip_parcel(&mut self, source: &dyn Positioned) -> Result<()>;
    /// Decode forward to plaintext offset `to`, discarding what lies before it.
    fn advance_to(&mut self, source: &dyn Positioned, to: u64) -> Result<()>;
    /// What the decoder produced into `out`, as soon as it produced any, zero
    /// at the pallet's end.
    fn read(&mut self, source: &dyn Positioned, out: &mut [u8]) -> Result<usize>;
    /// Leave the pallet, comparing its check — decoding its remainder where it
    /// carries one.
    fn complete(self: Box<Self>, source: &dyn Positioned) -> Result<()>;
}

/// What a codec's own forward decode answers that [`read_parcel`] is
/// written over: one decoder call, and where the decode stands.
pub(super) trait Steps {
    /// Which of the pallet's parcels the decode is in ([`PalletRead::parcel`]).
    fn parcel(&self) -> usize;
    /// Whether the pallet is decoded to its end and checked.
    fn finished(&self) -> bool;
    /// One decoder call into `out`, answering the plaintext it produced —
    /// none where it read framing or checked a parcel, and none past the end
    /// of the parcel it is in, which an empty `out` may reach.
    fn step(&mut self, source: &dyn Positioned, out: &mut [u8]) -> Result<usize>;
}

/// How many plaintext bytes a parcel read throws away per decoder call while
/// passing the parcels before the one it wants: on the stack, as the
/// adapters' skip is.
const PASSING_CHUNK: usize = 4096;

/// [`PalletRead::read_parcel`] for a decode that stops at each parcel's end
/// (`docs/design/decisions.md`, "D321"): decoder calls until the decode is in
/// parcel `nth`, then into `out` until that parcel is checked and left, which
/// must have filled it.
pub(super) fn read_parcel(
    read: &mut impl Steps,
    source: &dyn Positioned,
    nth: usize,
    out: &mut [u8],
) -> Result<()> {
    while read.parcel() < nth {
        skip_parcel(read, source)?;
    }
    if read.parcel() != nth || read.finished() {
        return Err(short_read());
    }
    let mut filled = 0usize;
    while read.parcel() == nth && !read.finished() {
        filled += read.step(source, &mut out[filled..])?;
    }
    if filled != out.len() {
        return Err(short_read());
    }
    Ok(())
}

/// [`PalletRead::skip_parcel`] for a decode that stops at each parcel's end:
/// decoder calls into a buffer on the stack until the parcel it is in is
/// checked and left.
pub(super) fn skip_parcel(read: &mut impl Steps, source: &dyn Positioned) -> Result<()> {
    if read.finished() {
        return Err(short_read());
    }
    let (nth, mut passing) = (read.parcel(), [0u8; PASSING_CHUNK]);
    while read.parcel() == nth && !read.finished() {
        read.step(source, &mut passing)?;
    }
    Ok(())
}

/// Where a parcel starts, as [`Parcels`] reads it off an index: its plaintext
/// offset, the first compressed byte a decode standing at its start may still
/// take, and where the parcel before it ends in the compressed file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ParcelMark {
    pub(super) plaintext: u64,
    /// lz4's and zstd's offset, where a decode rests (D321), a pallet's first
    /// its compressed start; the byte holding a gzip start's bit, less what a
    /// decode stopped by its plaintext may still have to read before it
    /// ([`deflate`](super::deflate)'s `STOP_LAG`).
    pub(super) opens: u64,
    /// The byte past the last one the parcel before it takes: lz4's and
    /// zstd's offset, a gzip start's bit rounded up.
    pub(super) closes: u64,
}

impl ParcelMark {
    /// A mark where a decode rests exactly, as lz4's and zstd's do, a
    /// pallet's first at its compressed start; gzip's are lagged, a pallet's
    /// first too.
    pub(super) fn at(plaintext: u64, offset: u64) -> Self {
        Self { plaintext, opens: offset, closes: offset }
    }
}

/// A file's parcels, numbered in file order across its pallets: each one's
/// plaintext and compressed extent, the pallet holding it, the largest and the
/// widest — read off a complete index once, as the codec is built, an `.xz`
/// file's blocks each a pallet of one parcel.
///
/// **A table beside the index rather than a walk of it per read**: a parcel's
/// pallet is found by its number, which a plaintext offset cannot give where
/// a parcel or a pallet is empty (`docs/design/decisions.md`, "D321"). It
/// grows with the file, billed by no charge, as the index it is read off is
/// (`KD26`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Parcels {
    /// Each parcel's plaintext start, in file order, then the last one's end.
    bounds: Vec<u64>,
    /// Each parcel's compressed extent: from its mark's `opens` to the next
    /// mark's `closes` in its pallet, or the pallet's compressed end.
    compressed: Vec<Range<u64>>,
    /// Each pallet's first parcel, then how many parcels there are.
    firsts: Vec<usize>,
    largest: u64,
    widest: u64,
}

impl Parcels {
    /// The parcels of `pallets`, each its plaintext range, its compressed end
    /// and its parcels' marks, its own first among them.
    pub(super) fn of<S>(pallets: impl Iterator<Item = (Range<u64>, u64, S)>) -> Self
    where
        S: IntoIterator<Item = ParcelMark>,
    {
        let (mut bounds, mut compressed, mut firsts, mut end) =
            (Vec::new(), Vec::new(), vec![0], 0);
        for (pallet, compressed_end, marks) in pallets {
            let marks: Vec<ParcelMark> = marks.into_iter().collect();
            for (i, mark) in marks.iter().enumerate() {
                bounds.push(mark.plaintext);
                let to = marks.get(i + 1).map_or(compressed_end, |next| next.closes);
                compressed.push(mark.opens..to.max(mark.opens));
            }
            firsts.push(bounds.len());
            end = pallet.end;
        }
        bounds.push(end);
        let largest = bounds.windows(2).map(|w| w[1].saturating_sub(w[0])).max().unwrap_or(0);
        let widest = compressed.iter().map(|c| c.end - c.start).max().unwrap_or(0);
        Self { bounds, compressed, firsts, largest, widest }
    }

    /// How many parcels the file holds.
    pub(super) fn count(&self) -> usize {
        self.bounds.len() - 1
    }

    /// The largest parcel's plaintext length: the slot either arm decodes
    /// into, zero for a file with none.
    pub(super) fn largest(&self) -> u64 {
        self.largest
    }

    /// The widest parcel's compressed extent: the widest window the fetched
    /// arm's parcel path fetches.
    pub(super) fn widest_compressed(&self) -> u64 {
        self.widest
    }

    /// Parcel `parcel`'s plaintext range, `None` past the last.
    pub(super) fn plaintext(&self, parcel: usize) -> Option<Range<u64>> {
        Some(*self.bounds.get(parcel)?..*self.bounds.get(parcel + 1)?)
    }

    /// Parcel `parcel`'s compressed extent, `None` past the last: what a
    /// fetch must hold for a decode standing at its start to check it.
    pub(super) fn compressed(&self, parcel: usize) -> Option<Range<u64>> {
        self.compressed.get(parcel).cloned()
    }

    /// The parcels whose plaintext overlaps `range`, from the last beginning
    /// at or before its start — so an empty parcel is never where a read
    /// begins — to the last beginning before its end.
    pub(super) fn within(&self, range: Range<u64>) -> Range<usize> {
        let count = self.count();
        let end = self.bounds[count];
        if range.is_empty() || range.start >= end {
            return count..count;
        }
        let starts = &self.bounds[..count];
        let first = starts.partition_point(|s| *s <= range.start).saturating_sub(1);
        let last = starts.partition_point(|s| *s < range.end);
        first..last.max(first)
    }

    /// Where the parcels strictly inside `range` start, ascending: where a
    /// read that is to stay in one parcel ends.
    pub(super) fn starts_inside(&self, range: &Range<u64>) -> &[u64] {
        let starts = &self.bounds[..self.count()];
        let from = starts.partition_point(|s| *s <= range.start);
        let to = starts.partition_point(|s| *s < range.end);
        &starts[from..to.max(from)]
    }

    /// The pallet parcel `parcel` lies in, and which of its parcels it is.
    pub(super) fn place(&self, parcel: usize) -> (usize, usize) {
        let pallet = self.firsts.partition_point(|first| *first <= parcel) - 1;
        (pallet, parcel - self.firsts[pallet])
    }

    /// How many parcels pallet `pallet` holds.
    pub(super) fn in_pallet(&self, pallet: usize) -> usize {
        self.of_pallet(pallet).len()
    }

    /// Pallet `pallet`'s parcels, by their numbers in the file; none past the
    /// last pallet.
    pub(super) fn of_pallet(&self, pallet: usize) -> Range<usize> {
        match (self.firsts.get(pallet), self.firsts.get(pallet + 1)) {
            (Some(first), Some(next)) => *first..*next,
            _ => 0..0,
        }
    }
}

/// The error a read past the end of the plaintext is — of the kind a short
/// `read_exact_at` raises on the plain source, `UnexpectedEof`, in words of
/// its own.
pub(crate) fn short_read() -> Error {
    Error::Io(std::io::Error::new(
        std::io::ErrorKind::UnexpectedEof,
        "compressed stream ended before the requested range",
    ))
}

#[cfg(test)]
mod tests;
