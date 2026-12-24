//! What the compression index names of gzip: its checkpoints as this crate
//! hands them out, the provider a pallet decode reads its window through, and
//! the magic and the BGZF header recognition reads — a leaf, so the index can
//! name the layout without reaching the codec that decodes it.

use std::ops::Range;
use std::sync::Arc;

pub(crate) use pgdt_gzip_seek::{BGZF_HEADER_LEN, GZIP_MAGIC};

use super::super::WindowProvider;
use super::super::budget::WindowSpend;

/// Where a gzip file's, or a zlib stream's, pallets sit — its checkpoints, each
/// a place a decode can begin, the span from one to the next a pallet — and
/// where each checkpoint's window is read from: [`CompressionIndex::Gzip`]'s layout.
///
/// **Opaque**: `pgdt_gzip_seek`, whose index this wraps, is a leaf crate kept
/// extractable (`docs/design/decisions.md`, "D127"), so its types are not
/// part of this crate's API. What an embedder reads is the file's shape,
/// through the methods below; what it persists is the checkpoints whole,
/// under the `serde` feature.
///
/// **A pallet is a run of parcels**, each with its parcel start, its offsets and
/// its CRC-32, which a pallet decode compares as it passes the parcel's end: a
/// pallet's first at its checkpoint, and one at each place a first pass's budget
/// kept no window of.
///
/// **No window is held**: each checkpoint's offsets, bit, kind and window
/// length, each parcel start's offsets and checks — its CRC-32, and in a zlib
/// stream its Adler-32 (`docs/design/decisions.md`, "D305") — and the framing,
/// the spacing, the member count and the end. A pallet
/// decode inside a member needs the plaintext before its checkpoint, which is
/// read through the [`WindowProvider`] riding beside the checkpoints as that
/// decode begins, so the index stays the size of its offsets. The provider is
/// neither persisted nor compared: two indexes are equal where they describe
/// the same checkpoints, whoever keeps the windows.
///
/// [`CompressionIndex::Gzip`]: super::super::CompressionIndex::Gzip
#[derive(Clone)]
pub struct GzipIndex {
    pub(crate) index: pgdt_gzip_seek::Index,
    pub(crate) windows: Option<Arc<dyn WindowProvider>>,
    /// What a first pass's windows took of the budget it placed its
    /// checkpoints within; `None` where no pass placed them.
    pub(crate) spend: Option<WindowSpend>,
}

impl GzipIndex {
    /// The same checkpoints, their windows read through `windows`: what a
    /// caller holding them attaches before handing a persisted index back.
    pub fn with_windows(self, windows: Arc<dyn WindowProvider>) -> Self {
        Self { windows: Some(windows), ..self }
    }

    /// Whether a window provider rides beside the checkpoints.
    pub fn has_windows(&self) -> bool {
        self.windows.is_some()
    }

    /// Whether this is a zlib stream's, an archive entry's, rather than a gzip
    /// file's.
    pub(crate) fn is_zlib(&self) -> bool {
        self.index.framing() == pgdt_gzip_seek::Framing::Zlib
    }

    /// Whether the checkpoints reach the file's end: an index a pass stopped
    /// short of it describes a prefix.
    pub fn is_complete(&self) -> bool {
        self.index.is_complete()
    }

    /// How many pallets can be decoded: every checkpoint's, but the last's while
    /// the index is incomplete.
    pub fn pallet_count(&self) -> usize {
        self.index.pallet_count()
    }

    /// How many parcels the decodable pallets hold: one for each parcel start,
    /// a pallet's first and each place inside it its pass kept no window of.
    pub fn parcel_count(&self) -> usize {
        self.index.parcel_starts().len()
    }

    /// How many members the file holds, as far as the index reaches: every
    /// one once complete, and before, each beginning at or before its last
    /// checkpoint — a pallet of whole BGZF members holding many.
    pub fn member_count(&self) -> usize {
        usize::try_from(self.index.member_count()).unwrap_or(usize::MAX)
    }

    /// The plaintext spacing the checkpoints were placed at.
    pub fn spacing(&self) -> u64 {
        self.index.spacing().get()
    }

    /// Each pallet's plaintext range, in file order: adjacent, and together the
    /// whole of [`GzipIndex::uncompressed_size`] once the index is complete.
    pub fn pallet_ranges(&self) -> impl ExactSizeIterator<Item = Range<u64>> + '_ {
        (0..self.pallet_count()).map(|pallet| self.task(pallet).plaintext_range())
    }

    /// The largest pallet's plaintext length, which is what a reader must hold
    /// to decode any pallet whole; zero for a file with none.
    pub fn largest_pallet(&self) -> u64 {
        self.pallet_ranges().map(|pallet| pallet.end - pallet.start).max().unwrap_or(0)
    }

    /// The largest parcel's plaintext length, which is what a reader decodes
    /// into a slot (`docs/design/decisions.md`, "D322"); zero for a file with
    /// none.
    pub fn largest_parcel(&self) -> u64 {
        (0..self.pallet_count())
            .map(|pallet| {
                let task = self.task(pallet);
                let (starts, end) = (task.parcel_starts(), task.plaintext_range().end);
                (0..starts.len())
                    .map(|k| {
                        starts.get(k + 1).map_or(end, |next| next.plaintext) - starts[k].plaintext
                    })
                    .max()
                    .unwrap_or(0)
            })
            .max()
            .unwrap_or(0)
    }

    /// The plaintext's length: the whole file's once complete, otherwise as
    /// far as the last checkpoint.
    pub fn uncompressed_size(&self) -> u64 {
        match self.index.size() {
            pgdt_gzip_seek::Size::Exact(len) | pgdt_gzip_seek::Size::Open { at_least: len } => len,
        }
    }

    /// The compressed file's length, once the index is complete: the length
    /// a source's stored size must match for this index to describe it.
    pub fn compressed_size(&self) -> Option<u64> {
        self.index.end().map(|end| end.compressed)
    }

    /// What the windows took of the budget a first pass placed the checkpoints
    /// within, `None` where none did.
    pub fn window_spend(&self) -> Option<WindowSpend> {
        self.spend
    }

    /// How many checkpoints the index holds: one a pallet, and an incomplete
    /// index's last besides, which a pass resumes from.
    pub fn checkpoint_count(&self) -> usize {
        self.index.checkpoints().len()
    }

    /// The length of checkpoint `checkpoint`'s window, which a decode of the
    /// pallet it begins reads: zero at a member start, its member's history
    /// before it, up to 32 KiB, otherwise.
    pub fn window_len(&self, checkpoint: usize) -> Option<usize> {
        self.index.checkpoints().get(checkpoint).map(pgdt_gzip_seek::Checkpoint::window_len)
    }

    /// Fill `out`, [`GzipIndex::window_len`] long, with checkpoint
    /// `checkpoint`'s window, read through the provider riding beside the
    /// checkpoints, or nothing read for an empty one.
    ///
    /// # Errors
    ///
    /// The provider's, and [`std::io::ErrorKind::InvalidInput`] for a
    /// checkpoint the index does not hold, an `out` of another length, or a
    /// window with no provider to read it through.
    pub fn read_window(&self, checkpoint: usize, out: &mut [u8]) -> std::io::Result<()> {
        let provider = self.window_provider(checkpoint)?;
        if self.window_len(checkpoint) != Some(out.len()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "a window is read whole, into a buffer of its length",
            ));
        }
        provider.map_or(Ok(()), |windows| windows.read_window(checkpoint, out))
    }

    /// Checkpoint `checkpoint`'s window in the form its provider keeps it,
    /// compressed alone — what a cache saving this index writes out, and hands
    /// back as a provider of its own — or no bytes for an empty one.
    ///
    /// # Errors
    ///
    /// The provider's, and [`std::io::ErrorKind::InvalidInput`] for a
    /// checkpoint the index does not hold or a window with no provider to
    /// read it through.
    pub fn stored_window(&self, checkpoint: usize) -> std::io::Result<Vec<u8>> {
        let provider = self.window_provider(checkpoint)?;
        provider.map_or(Ok(Vec::new()), |windows| windows.stored_window(checkpoint))
    }

    /// The provider checkpoint `checkpoint`'s window is read through, `None`
    /// for an empty window.
    fn window_provider(
        &self,
        checkpoint: usize,
    ) -> std::io::Result<Option<&Arc<dyn WindowProvider>>> {
        let invalid = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, why);
        match self.window_len(checkpoint) {
            None => Err(invalid("no such checkpoint")),
            Some(0) => Ok(None),
            Some(_) => self.windows.as_ref().map(Some).ok_or_else(|| {
                invalid("a gzip checkpoint's window has no provider to be read through")
            }),
        }
    }

    /// Pallet `pallet`, which the caller has counted.
    pub(crate) fn task(&self, pallet: usize) -> pgdt_gzip_seek::PalletTask {
        self.index.pallet(pallet).expect("a counted pallet")
    }
}

impl PartialEq for GzipIndex {
    /// The checkpoints alone: a provider is where the windows are read from,
    /// not what they are, and what they took follows from which were kept.
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}

impl Eq for GzipIndex {}

impl std::fmt::Debug for GzipIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GzipIndex")
            .field("index", &self.index)
            .field("windows", &self.windows.as_ref().map(|_| "attached"))
            .field("spend", &self.spend)
            .finish()
    }
}

#[cfg(feature = "serde")]
pub(in crate::source::compressed) use persisted::Parts;
/// The persisted form: the parts `pgdt_gzip_seek::Index::from_parts` takes back,
/// which validates their structure, so a cache damaged there is refused as
/// undecodable rather than handed out as an index; a damaged CRC-32 is
/// refused by its pallet's decode.
/// The parts the cache persists, which the tests build damaged ones from.
#[cfg(all(test, feature = "serde"))]
pub(super) use persisted::{End, Framing, Point};

#[cfg(feature = "serde")]
mod persisted {
    use std::num::NonZeroU64;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{GzipIndex, WindowSpend};

    #[derive(Serialize, Deserialize)]
    pub(in crate::source::compressed) struct Parts {
        pub(in crate::source::compressed::deflate) framing: Framing,
        pub(in crate::source::compressed::deflate) spacing: NonZeroU64,
        pub(in crate::source::compressed::deflate) checkpoints: Vec<Point>,
        pub(in crate::source::compressed::deflate) parcel_starts: Vec<ParcelStart>,
        pub(in crate::source::compressed::deflate) members: u64,
        pub(in crate::source::compressed::deflate) end: Option<End>,
        pub(in crate::source::compressed::deflate) spend: Option<WindowSpend>,
    }

    /// What surrounds the deflate data: a gzip file's members, or zlib's one
    /// stream.
    #[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    pub(in crate::source::compressed::deflate) enum Framing {
        Gzip,
        Zlib,
    }

    /// A checkpoint: `window` is its length inside a member, `None` at a
    /// member's start; `symbol`, inside a static block before a symbol,
    /// whether that block is its member's final one, `None` at a block's or
    /// a member's start.
    #[derive(Serialize, Deserialize)]
    pub(in crate::source::compressed::deflate) struct Point {
        pub(in crate::source::compressed::deflate) plaintext: u64,
        pub(in crate::source::compressed::deflate) bit: u64,
        pub(in crate::source::compressed::deflate) window: Option<u16>,
        pub(in crate::source::compressed::deflate) symbol: Option<bool>,
    }

    /// A parcel start: where a parcel begins, at a checkpoint or a place inside
    /// a pallet no window was kept of, and its checks, none in a pallet of whole
    /// BGZF members.
    #[derive(Serialize, Deserialize)]
    pub(in crate::source::compressed::deflate) struct ParcelStart {
        pub(in crate::source::compressed::deflate) plaintext: u64,
        pub(in crate::source::compressed::deflate) bit: u64,
        pub(in crate::source::compressed::deflate) check: Option<Check>,
    }

    /// A parcel's checks: its CRC-32, and in a zlib stream its Adler-32.
    #[derive(Serialize, Deserialize)]
    pub(in crate::source::compressed::deflate) struct Check {
        pub(in crate::source::compressed::deflate) crc: u32,
        pub(in crate::source::compressed::deflate) adler: Option<u32>,
    }

    #[derive(Serialize, Deserialize)]
    pub(in crate::source::compressed::deflate) struct End {
        pub(in crate::source::compressed::deflate) plaintext: u64,
        pub(in crate::source::compressed::deflate) compressed: u64,
    }

    impl Parts {
        /// `index`'s checkpoints from `from` on, the parcel starts of their
        /// pallets, and what it states beside them.
        pub(in crate::source::compressed) fn of(
            GzipIndex { index, spend, .. }: &GzipIndex,
            from: usize,
        ) -> Parts {
            let checkpoints = index
                .checkpoints()
                .iter()
                .skip(from)
                .map(|c| {
                    let (window, symbol) = match c.start {
                        pgdt_gzip_seek::Start::Member => (None, None),
                        pgdt_gzip_seek::Start::Block { window } => (Some(window), None),
                        pgdt_gzip_seek::Start::Symbol { window, last } => {
                            (Some(window), Some(last))
                        }
                    };
                    Point { plaintext: c.plaintext, bit: c.bit, window, symbol }
                })
                .collect();
            let after = index.checkpoints().get(from).map_or(u64::MAX, |c| c.bit);
            let parcel_starts = index
                .parcel_starts()
                .iter()
                .filter(|s| s.bit >= after)
                .map(|s| ParcelStart {
                    plaintext: s.plaintext,
                    bit: s.bit,
                    check: s.check.map(|c| Check { crc: c.crc, adler: c.adler }),
                })
                .collect();
            let end = index.end().map(|e| End { plaintext: e.plaintext, compressed: e.compressed });
            let framing = match index.framing() {
                pgdt_gzip_seek::Framing::Gzip => Framing::Gzip,
                pgdt_gzip_seek::Framing::Zlib => Framing::Zlib,
            };
            Parts {
                framing,
                spacing: index.spacing(),
                checkpoints,
                parcel_starts,
                members: index.member_count(),
                end,
                spend: *spend,
            }
        }

        /// `later`, parts of the same index once it had grown, whose first
        /// checkpoint is this one's at `from`: each from there on is `later`'s,
        /// and so is what it states beside them. `false` where `from` is past
        /// these, or the two are of different framings.
        pub(in crate::source::compressed) fn extend(&mut self, from: usize, later: Parts) -> bool {
            if from > self.checkpoints.len() || self.framing != later.framing {
                return false;
            }
            let after = self.checkpoints.get(from).map_or(u64::MAX, |c| c.bit);
            let mut parcel_starts = std::mem::take(&mut self.parcel_starts);
            parcel_starts.retain(|s| s.bit < after);
            parcel_starts.extend(later.parcel_starts);
            let mut checkpoints = std::mem::take(&mut self.checkpoints);
            checkpoints.truncate(from);
            checkpoints.extend(later.checkpoints);
            *self = Parts { checkpoints, parcel_starts, ..later };
            true
        }

        /// The index these are every part of, or why they are none's.
        pub(in crate::source::compressed) fn index(self) -> Result<GzipIndex, String> {
            let checkpoints = self
                .checkpoints
                .into_iter()
                .map(|p| {
                    let start = match (p.window, p.symbol) {
                        (None, None) => pgdt_gzip_seek::Start::Member,
                        (Some(window), None) => pgdt_gzip_seek::Start::Block { window },
                        (Some(window), Some(last)) => {
                            pgdt_gzip_seek::Start::Symbol { window, last }
                        }
                        (None, Some(_)) => {
                            return Err(String::from(
                                "a gzip checkpoint at a member's start inside a static block",
                            ));
                        }
                    };
                    Ok(pgdt_gzip_seek::Checkpoint { plaintext: p.plaintext, bit: p.bit, start })
                })
                .collect::<Result<_, String>>()?;
            let end = self
                .end
                .map(|e| pgdt_gzip_seek::End { plaintext: e.plaintext, compressed: e.compressed });
            let parcel_starts = self
                .parcel_starts
                .into_iter()
                .map(|s| pgdt_gzip_seek::ParcelStart {
                    plaintext: s.plaintext,
                    bit: s.bit,
                    check: s.check.map(|c| pgdt_gzip_seek::Check { crc: c.crc, adler: c.adler }),
                })
                .collect();
            let framing = match self.framing {
                Framing::Gzip => pgdt_gzip_seek::Framing::Gzip,
                Framing::Zlib => pgdt_gzip_seek::Framing::Zlib,
            };
            let index = pgdt_gzip_seek::Index::from_parts(
                framing,
                self.spacing,
                checkpoints,
                parcel_starts,
                self.members,
                end,
            )
            .map_err(|e| e.to_string())?;
            Ok(GzipIndex { index, windows: None, spend: self.spend })
        }
    }

    impl Serialize for GzipIndex {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            Parts::of(self, 0).serialize(serializer)
        }
    }

    impl<'de> Deserialize<'de> for GzipIndex {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            Parts::deserialize(deserializer)?.index().map_err(serde::de::Error::custom)
        }
    }
}
