//! The compression index: what a compressed source files with its dump
//! ([`OpenedDump::compression_index`]), what a caller hands back to skip
//! rebuilding it ([`KnownCompression::Compressed`]), and what a cache persists
//! between the two (`docs/design/decisions.md`, "D18"), whole or a tail at a
//! time (`IndexTail`) — one vocabulary, a
//! variant per codec layout; and the formats recognition tells apart by their
//! first bytes.
//!
//! [`OpenedDump::compression_index`]: crate::OpenedDump::compression_index
//! [`KnownCompression::Compressed`]: crate::KnownCompression::Compressed

use std::sync::Arc;

use super::WindowProvider;
use super::budget::WindowSpend;
use super::deflate::{BGZF_HEADER_LEN, GZIP_MAGIC, GzipIndex};
use super::lz4::{Lz4Index, is_lz4, skippable_len};
use super::xz::{SeekTable, XZ_MAGIC};
use super::zstd::{ZSTD_HEADER_MAX, ZstdIndex, is_zstd};
#[cfg(feature = "serde")]
use super::{deflate, lz4, zstd};

/// Where a compressed file's pallets sit, in its codec's own layout.
///
/// **An enum from its first variant**, so a match that assumes one codec fails
/// to compile where another is added rather than going on assuming it. What an
/// embedder reads without matching is the file's shape, through the methods
/// below; what it persists is the value whole, under the `serde` feature,
/// tagged by its variant.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum CompressionIndex {
    /// An `.xz` file's streams and blocks, as a walk of its stream footers
    /// found them.
    Xz(SeekTable),
    /// A gzip file's checkpoints, and where each one's window is read from.
    Gzip(GzipIndex),
    /// An lz4 file's checkpoints, and where each one's window is read from.
    Lz4(Lz4Index),
    /// A zstd file's checkpoints, and where each one's window is read from.
    Zstd(ZstdIndex),
}

/// What left a compressed file few places a read can start at
/// ([`CompressionIndex::few_places`]), which is whose remedy it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FewPlaces {
    /// Its writer: the file has to be written again.
    Writer,
    /// The budget its first pass kept its places within
    /// ([`CheckpointBudget`](crate::CheckpointBudget)), which left out
    /// `left_out`: a cache made within a larger one has more.
    Budget { left_out: u64 },
}

impl CompressionIndex {
    /// The codec's name, as a message says it.
    pub fn codec(&self) -> &'static str {
        self.format().name()
    }

    /// What leaves the file few places a read can start at, or `None` where it
    /// has enough (`docs/design/decisions.md`, "D19"). An `.xz` file has few at
    /// one block, its writer's doing. A gzip, lz4 or zstd file may where a
    /// pallet is wider than twice the spacing its parcels end at:
    ///
    /// - **its writer's** where no budget could have kept them all closer: its
    ///   checkpoints are owed further apart than that line, by a zstd frame's
    ///   window ("D286"), or a parcel of it is wider, no decode resuming inside
    ///   one, whatever a budget left out besides;
    /// - **its pass's budget's** where it left out at least as many of the
    ///   places the spacing owed as it kept ("D319"): one left out of many
    ///   widens a pallet past the line and costs the reads inside it alone.
    ///
    /// `None` of an incomplete index, which says nothing yet of how wide its
    /// last pallet is. A file with few is read correctly, a read inside a pallet
    /// decoding from that pallet's start.
    pub fn few_places(&self) -> Option<FewPlaces> {
        let (parcel, checkpoint) = match self {
            Self::Xz(table) => return (!table.is_seekable()).then_some(FewPlaces::Writer),
            Self::Gzip(index) => (index.spacing(), index.spacing()),
            Self::Lz4(index) => (index.spacing(), index.spacing()),
            Self::Zstd(index) => (index.parcel_spacing(), index.spacing()),
        };
        let line = parcel.saturating_mul(2);
        if !self.is_complete() || self.largest_pallet() <= line {
            return None;
        }
        if checkpoint > line || self.largest_parcel() > line {
            return Some(FewPlaces::Writer);
        }
        let left_out = self.window_spend().map_or(0, |spend| spend.passed_over);
        // Every pallet's start but the file's, which no budget judges.
        let kept = self.pallet_count().saturating_sub(1) as u64;
        (left_out > 0 && left_out >= kept).then_some(FewPlaces::Budget { left_out })
    }

    /// Whether the file has places enough to start a read at
    /// ([`CompressionIndex::few_places`]).
    pub fn is_seekable(&self) -> bool {
        self.few_places().is_none()
    }

    /// Whether the index reaches the file's end: an `.xz` table always does,
    /// and a gzip, lz4 or zstd index a first pass stopped short of it describes a
    /// prefix.
    pub fn is_complete(&self) -> bool {
        match self {
            Self::Xz(_) => true,
            Self::Gzip(index) => index.is_complete(),
            Self::Lz4(index) => index.is_complete(),
            Self::Zstd(index) => index.is_complete(),
        }
    }

    /// How many pallets — an `.xz` file's blocks, the spans between a gzip or
    /// lz4 or zstd file's checkpoints — the file holds.
    pub fn pallet_count(&self) -> usize {
        match self {
            Self::Xz(table) => table.block_count(),
            Self::Gzip(index) => index.pallet_count(),
            Self::Lz4(index) => index.pallet_count(),
            Self::Zstd(index) => index.pallet_count(),
        }
    }

    /// How many parcels the pallets hold, each with its own start: a pallet one,
    /// and one more for each place inside it a first pass kept no window of, or
    /// placed between a zstd file's wider-spaced checkpoints — so as many as
    /// pallets where neither left a place out, and an `.xz` file's blocks, each
    /// a pallet of one parcel (`docs/design/decisions.md`, "D286", "D320").
    pub fn parcel_count(&self) -> usize {
        match self {
            Self::Xz(table) => table.block_count(),
            Self::Gzip(index) => index.parcel_count(),
            Self::Lz4(index) => index.parcel_count(),
            Self::Zstd(index) => index.parcel_count(),
        }
    }

    /// The largest pallet's plaintext length, which is what a reader must hold
    /// to decode any pallet whole; zero for a file with none.
    pub fn largest_pallet(&self) -> u64 {
        match self {
            Self::Xz(table) => table.max_block_uncompressed(),
            Self::Gzip(index) => index.largest_pallet(),
            Self::Lz4(index) => index.largest_pallet(),
            Self::Zstd(index) => index.largest_pallet(),
        }
    }

    /// The largest parcel's plaintext length, which is what a reader decodes
    /// into a slot, a pallet's parcels one at a time
    /// (`docs/design/decisions.md`, "D322"): an `.xz` file's largest block,
    /// each a pallet of one parcel; zero for a file with none.
    pub fn largest_parcel(&self) -> u64 {
        match self {
            Self::Xz(table) => table.max_block_uncompressed(),
            Self::Gzip(index) => index.largest_parcel(),
            Self::Lz4(index) => index.largest_parcel(),
            Self::Zstd(index) => index.largest_parcel(),
        }
    }

    /// The file's whole plaintext length — as far as the last checkpoint for
    /// a gzip, lz4 or zstd index that stops short of the file's end.
    pub fn uncompressed_size(&self) -> u64 {
        match self {
            Self::Xz(table) => table.uncompressed_size(),
            Self::Gzip(index) => index.uncompressed_size(),
            Self::Lz4(index) => index.uncompressed_size(),
            Self::Zstd(index) => index.uncompressed_size(),
        }
    }

    /// How many checkpoints carry a window a cache keeps beside the index —
    /// a gzip, lz4 or zstd index's every checkpoint, an incomplete one's last
    /// included — or `None` for an index whose pallets need none, an `.xz`
    /// table's (`docs/design/decisions.md`, "D114").
    pub fn window_count(&self) -> Option<usize> {
        match self {
            Self::Xz(_) => None,
            Self::Gzip(index) => Some(index.checkpoint_count()),
            Self::Lz4(index) => Some(index.checkpoint_count()),
            Self::Zstd(index) => Some(index.checkpoint_count()),
        }
    }

    /// What the windows took of the budget a first pass placed the checkpoints
    /// within, `None` where none did: an `.xz` table, a BGZF file's walk or a
    /// zstd file's seek table (`docs/design/decisions.md`, "D319").
    pub fn window_spend(&self) -> Option<WindowSpend> {
        match self {
            Self::Xz(_) => None,
            Self::Gzip(index) => index.window_spend(),
            Self::Lz4(index) => index.window_spend(),
            Self::Zstd(index) => index.window_spend(),
        }
    }

    /// The length of checkpoint `checkpoint`'s window, `None` past
    /// [`CompressionIndex::window_count`].
    pub fn window_len(&self, checkpoint: usize) -> Option<usize> {
        match self {
            Self::Xz(_) => None,
            Self::Gzip(index) => index.window_len(checkpoint),
            Self::Lz4(index) => index.window_len(checkpoint),
            Self::Zstd(index) => index.window_len(checkpoint),
        }
    }

    /// Fill `out`, [`CompressionIndex::window_len`] long, with checkpoint
    /// `checkpoint`'s window, read through the provider riding beside the
    /// checkpoints.
    ///
    /// # Errors
    ///
    /// The provider's, and [`std::io::ErrorKind::InvalidInput`] for an index
    /// with no windows, a checkpoint it does not hold, an `out` of another
    /// length, or a window with no provider to read it through.
    pub fn read_window(&self, checkpoint: usize, out: &mut [u8]) -> std::io::Result<()> {
        match self {
            Self::Xz(_) => Err(no_window()),
            Self::Gzip(index) => index.read_window(checkpoint, out),
            Self::Lz4(index) => index.read_window(checkpoint, out),
            Self::Zstd(index) => index.read_window(checkpoint, out),
        }
    }

    /// Checkpoint `checkpoint`'s window in its stored form, compressed alone,
    /// or no bytes for an empty one: what a cache saving the index writes out,
    /// and a [`WindowProvider`] it attaches on a load answers, whatever the
    /// codec.
    ///
    /// # Errors
    ///
    /// As [`CompressionIndex::read_window`]'s.
    pub fn stored_window(&self, checkpoint: usize) -> std::io::Result<Vec<u8>> {
        match self {
            Self::Xz(_) => Err(no_window()),
            Self::Gzip(index) => index.stored_window(checkpoint),
            Self::Lz4(index) => index.stored_window(checkpoint),
            Self::Zstd(index) => index.stored_window(checkpoint),
        }
    }

    /// What the index's windows are read through, where its pallets need any
    /// and it carries one.
    pub fn window_provider(&self) -> Option<&Arc<dyn WindowProvider>> {
        match self {
            Self::Xz(_) => None,
            Self::Gzip(index) => index.windows.as_ref(),
            Self::Lz4(index) => index.windows.as_ref(),
            Self::Zstd(index) => index.windows.as_ref(),
        }
    }

    /// The same index, its windows read through `windows` where its pallets
    /// need any: what a caller holding them attaches before handing a
    /// persisted index back.
    pub fn with_windows(self, windows: Arc<dyn WindowProvider>) -> Self {
        match self {
            Self::Xz(table) => Self::Xz(table),
            Self::Gzip(index) => Self::Gzip(index.with_windows(windows)),
            Self::Lz4(index) => Self::Lz4(index.with_windows(windows)),
            Self::Zstd(index) => Self::Zstd(index.with_windows(windows)),
        }
    }

    /// Which format the index is a layout of.
    fn format(&self) -> Format {
        match self {
            Self::Xz(_) => Format::Xz,
            Self::Gzip(_) => Format::Gzip,
            Self::Lz4(_) => Format::Lz4,
            Self::Zstd(_) => Format::Zstd,
        }
    }

    /// Whether the index can be of a file of `format`: a zlib stream's is of
    /// an archive's entry, and of no file recognition reads.
    pub(crate) fn describes(&self, format: Format) -> bool {
        self.format() == format && !matches!(self, Self::Gzip(index) if index.is_zlib())
    }
}

/// **An index's checkpoints from one on** ([`IndexTail::of`]): what a cache
/// appends of an index a first pass is still adding to, and puts together again
/// on a load (`docs/design/decisions.md`, "D318").
///
/// Opaque, its form the persisted one of each codec's index.
#[cfg(feature = "serde")]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct IndexTail(Tail);

#[cfg(feature = "serde")]
#[derive(serde::Serialize, serde::Deserialize)]
enum Tail {
    Xz(SeekTable),
    Gzip(deflate::Parts),
    Lz4(lz4::Parts),
    Zstd(zstd::Parts),
}

#[cfg(feature = "serde")]
impl IndexTail {
    /// `index`'s checkpoints from `from` on, with what it states beside them; an
    /// `.xz` table whole, whatever `from`.
    pub fn of(index: &CompressionIndex, from: usize) -> IndexTail {
        IndexTail(match index {
            CompressionIndex::Xz(table) => Tail::Xz(table.clone()),
            CompressionIndex::Gzip(index) => Tail::Gzip(deflate::Parts::of(index, from)),
            CompressionIndex::Lz4(index) => Tail::Lz4(lz4::Parts::of(index, from)),
            CompressionIndex::Zstd(index) => Tail::Zstd(zstd::Parts::of(index, from)),
        })
    }

    /// How many leading checkpoints `one` and `later`, the same index once it
    /// had grown, state alike, each with the parcel starts of the pallet it
    /// begins: every one `one` held but its last, whose pallet had not closed.
    /// None of an `.xz` table's, which never grows.
    pub fn shared(one: &CompressionIndex, later: &CompressionIndex) -> usize {
        match (one, later) {
            (CompressionIndex::Gzip(one), CompressionIndex::Gzip(later)) => alike(
                (one.index.checkpoints(), one.index.parcel_starts()),
                (later.index.checkpoints(), later.index.parcel_starts()),
                |c| c.bit,
                |s| s.bit,
            ),
            (CompressionIndex::Lz4(one), CompressionIndex::Lz4(later)) => alike(
                (one.index.checkpoints(), one.index.parcel_starts()),
                (later.index.checkpoints(), later.index.parcel_starts()),
                |c| c.offset,
                |s| s.offset,
            ),
            (CompressionIndex::Zstd(one), CompressionIndex::Zstd(later)) => alike(
                (one.index.checkpoints(), one.index.parcel_starts()),
                (later.index.checkpoints(), later.index.parcel_starts()),
                |c| c.offset,
                |s| s.offset,
            ),
            _ => 0,
        }
    }

    /// Put `later`, whose first checkpoint is this one's at `from`, over this:
    /// each checkpoint from there on, and what the index states beside them,
    /// `later`'s. `false` where the two are not one index's, or `from` is past
    /// what this holds.
    pub fn extend(&mut self, from: usize, later: IndexTail) -> bool {
        match (&mut self.0, later.0) {
            (Tail::Xz(table), Tail::Xz(later)) => {
                *table = later;
                true
            }
            (Tail::Gzip(held), Tail::Gzip(later)) => held.extend(from, later),
            (Tail::Lz4(held), Tail::Lz4(later)) => held.extend(from, later),
            (Tail::Zstd(held), Tail::Zstd(later)) => held.extend(from, later),
            _ => false,
        }
    }

    /// The index this is every checkpoint of, with no window provider, or `None`
    /// where it is no index's: damaged, or a tail with nothing ahead of it.
    pub fn into_index(self) -> Option<CompressionIndex> {
        Some(match self.0 {
            Tail::Xz(table) => CompressionIndex::Xz(table),
            Tail::Gzip(parts) => CompressionIndex::Gzip(parts.index().ok()?),
            Tail::Lz4(parts) => CompressionIndex::Lz4(parts.index().ok()?),
            Tail::Zstd(parts) => CompressionIndex::Zstd(parts.index().ok()?),
        })
    }
}

/// How many leading checkpoints two indexes state alike, each with the parcel
/// starts of the pallet it begins, its first at it, each placed by `at` and
/// `start_at`.
#[cfg(feature = "serde")]
fn alike<C: PartialEq, S: PartialEq>(
    one: (&[C], &[S]),
    later: (&[C], &[S]),
    at: impl Fn(&C) -> u64,
    start_at: impl Fn(&S) -> u64,
) -> usize {
    let pallet = |checkpoints: &[C], parcel_starts: &[S], i: usize| {
        let from = parcel_starts.partition_point(|s| start_at(s) < at(&checkpoints[i]));
        let to = checkpoints.get(i + 1).map_or(parcel_starts.len(), |next| {
            parcel_starts.partition_point(|s| start_at(s) < at(next))
        });
        from..to
    };
    let same = |i: usize| {
        let (a, b) = (pallet(one.0, one.1, i), pallet(later.0, later.1, i));
        one.0[i] == later.0[i] && one.1[a] == later.1[b]
    };
    (0..one.0.len().min(later.0.len())).take_while(|&i| same(i)).count()
}

/// A window asked of an `.xz` table.
fn no_window() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, "an `.xz` table's pallets need no window")
}

/// A compressed container this build reads, as its first bytes name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Xz,
    Gzip,
    Lz4,
    Zstd,
}

impl Format {
    /// The format whose magic `leading` opens with — recognition by
    /// **content**, never by name (`docs/design/decisions.md`, "D14") — or,
    /// where `leading` opens with a skippable frame, lz4 or zstd where
    /// `behind` opens with its magic, `behind` being the bytes after a file's leading
    /// skippable frames ([`Skippable`]); `None` for a file with no
    /// compression layer this build reads.
    pub(crate) fn recognize(leading: &[u8], behind: &[u8]) -> Option<Self> {
        if leading.starts_with(&XZ_MAGIC) {
            Some(Self::Xz)
        } else if leading.starts_with(&GZIP_MAGIC) {
            Some(Self::Gzip)
        } else if is_lz4(leading) || (skippable_len(leading).is_some() && is_lz4(behind)) {
            Some(Self::Lz4)
        } else if is_zstd(leading) || (skippable_len(leading).is_some() && is_zstd(behind)) {
            Some(Self::Zstd)
        } else {
            None
        }
    }

    /// The format's name, as a message and the codec error say it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Xz => "xz",
            Self::Gzip => "gzip",
            Self::Lz4 => "lz4",
            Self::Zstd => "zstd",
        }
    }
}

/// How many skippable frames after a file's first a probe reads past, each
/// one more read of its head, before reading the file as plain: a writer
/// leads with one or two (`pzstd` one per frame), and a file of many has
/// stopped looking like a compressed one.
pub(crate) const SKIPPABLE_PROBES: usize = 4;

/// A walk past a file's leading skippable frames to the bytes behind them,
/// the reads made by its caller: each a frame's head, [`Skippable::HEAD`]
/// bytes at [`Skippable::next`], handed to [`Skippable::past`]. zstd and lz4
/// share the skippable range, so those bytes say whose file it is
/// (`docs/design/decisions.md`, "D14").
pub(crate) struct Skippable {
    /// Where the next frame begins.
    at: u64,
    /// How many heads have been read.
    probes: usize,
}

impl Skippable {
    /// How many bytes of a frame's head a probe reads: a skippable frame's
    /// magic and length, or the frame behind it — a zstd frame's whole
    /// header, which a fresh pass reads its window from.
    pub(crate) const HEAD: usize = if ZSTD_HEADER_MAX > 8 { ZSTD_HEADER_MAX } else { 8 };

    /// The walk past the skippable frame `leading` opens with, or `None`
    /// where it opens with none.
    pub(crate) fn after(leading: &[u8]) -> Option<Skippable> {
        skippable_len(leading).map(|len| Skippable { at: len, probes: 0 })
    }

    /// Where the next head is read, or `None` where the walk ends with
    /// nothing behind: past [`SKIPPABLE_PROBES`] reads, or at or past the
    /// file's end.
    pub(crate) fn next(&self, stored_size: u64) -> Option<u64> {
        (self.probes < SKIPPABLE_PROBES && self.at < stored_size).then_some(self.at)
    }

    /// `head`, read at [`Skippable::next`]: `true` where it is another
    /// skippable frame's, the walk moving past it, `false` where it is the
    /// bytes behind them.
    pub(crate) fn past(&mut self, head: &[u8]) -> bool {
        self.probes += 1;
        match skippable_len(head) {
            Some(len) => {
                self.at += len;
                true
            }
            None => false,
        }
    }

    /// The bytes behind the skippable frames `leading` opens with, in a file
    /// `stored_size` bytes long, and the offset they were read at, each head
    /// read through `read_at`, which answers how many bytes it filled: empty
    /// where it opens with none, or where the walk ends with nothing behind.
    pub(crate) fn read_behind<E>(
        leading: &[u8],
        stored_size: u64,
        mut read_at: impl FnMut(u64, &mut [u8]) -> Result<usize, E>,
    ) -> Result<(u64, Vec<u8>), E> {
        let Some(mut walk) = Skippable::after(leading) else {
            return Ok((0, Vec::new()));
        };
        let mut head = [0u8; Skippable::HEAD];
        while let Some(at) = walk.next(stored_size) {
            let read = read_at(at, &mut head)?;
            if !walk.past(&head[..read]) {
                return Ok((at, head[..read].to_vec()));
            }
        }
        Ok((0, Vec::new()))
    }
}

/// How many leading bytes recognition reads, which is how many an origin's
/// probe brings back: the longest magic [`Format::recognize`] compares, or
/// the first BGZF member's header, whose `BC` subfield says that a gzip
/// file's index is walked rather than built by a first pass — the longer.
pub(crate) const RECOGNITION_BYTES: usize = {
    let magic = if XZ_MAGIC.len() > GZIP_MAGIC.len() { XZ_MAGIC.len() } else { GZIP_MAGIC.len() };
    if BGZF_HEADER_LEN > magic { BGZF_HEADER_LEN } else { magic }
};

#[cfg(any(test, feature = "test-support"))]
pub(super) mod held;
#[cfg(test)]
mod tests;
