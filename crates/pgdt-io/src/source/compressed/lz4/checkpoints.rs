//! What the compression index names of lz4: its checkpoints as this crate
//! hands them out, and the magics recognition reads — a leaf, so the index
//! can name the layout without reaching the codec that decodes it.

use std::ops::Range;
use std::sync::Arc;

use super::super::WindowProvider;
use super::super::budget::WindowSpend;

/// Whether `leading` opens with an lz4 frame's magic or a legacy frame's.
pub(crate) fn is_lz4(leading: &[u8]) -> bool {
    matches!(magic(leading), Some(pgdt_lz4_seek::Magic::Frame | pgdt_lz4_seek::Magic::Legacy))
}

/// How long the skippable frame `head` opens with is, its magic and length
/// included — what a reader skips to reach the frame behind it — or `None`
/// where `head` opens with no skippable frame's magic and length. zstd skips
/// the same range of magics, so the bytes behind say whose file it is.
pub(crate) fn skippable_len(head: &[u8]) -> Option<u64> {
    if magic(head)? != pgdt_lz4_seek::Magic::Skippable {
        return None;
    }
    let len = u32::from_le_bytes(head.get(4..8)?.try_into().expect("four"));
    Some(8 + u64::from(len))
}

fn magic(bytes: &[u8]) -> Option<pgdt_lz4_seek::Magic> {
    pgdt_lz4_seek::Magic::of(bytes.get(..4)?.try_into().expect("four"))
}

/// Where an lz4 file's pallets sit — its checkpoints, each a frame's start or a
/// block's header, the span from one to the next a pallet — and where each
/// checkpoint's window is read from: [`CompressionIndex::Lz4`]'s layout.
///
/// **Opaque**: `pgdt_lz4_seek`, whose index this wraps, is a leaf crate
/// kept extractable (`docs/design/roadmap.md`, "A leaf crate stays
/// extractable"), so its types are not part of this crate's API. What an embedder reads is the
/// file's shape, through the methods below; what it persists is the
/// checkpoints whole, under the `serde` feature.
///
/// **A pallet is a run of parcels**, each with its parcel start, its offsets and
/// its CRC-32, which a pallet decode compares as it passes the parcel's end: a
/// pallet's first at its checkpoint, and one at each place a first pass's budget
/// kept no window of.
///
/// **No window is held**: each checkpoint's offsets, window length and what its
/// frame states, each parcel start's offsets and CRC-32, the spacing, frame count and
/// end, and the largest frame's descriptor, the last what a pallet decode is
/// charged (`docs/design/decisions.md`, "D285"). A pallet decode inside a frame
/// of linked blocks needs the plaintext before its checkpoint, which is read
/// through the [`WindowProvider`] riding beside the checkpoints as that decode
/// begins, so the index stays the size of its offsets. The provider is neither
/// persisted nor compared: two indexes are equal where they describe the same
/// checkpoints, whoever keeps the windows.
///
/// [`CompressionIndex::Lz4`]: super::super::CompressionIndex::Lz4
#[derive(Clone)]
pub struct Lz4Index {
    pub(crate) index: pgdt_lz4_seek::Index,
    pub(crate) windows: Option<Arc<dyn WindowProvider>>,
    /// What a first pass's windows took of the budget it placed its
    /// checkpoints within; `None` where no pass placed them.
    pub(crate) spend: Option<WindowSpend>,
}

impl Lz4Index {
    /// The same checkpoints, their windows read through `windows`: what a
    /// caller holding them attaches before handing a persisted index back.
    pub fn with_windows(self, windows: Arc<dyn WindowProvider>) -> Self {
        Self { windows: Some(windows), ..self }
    }

    /// Whether a window provider rides beside the checkpoints.
    pub fn has_windows(&self) -> bool {
        self.windows.is_some()
    }

    /// Whether the checkpoints reach the file's end: an index a pass stopped
    /// short of it describes a prefix.
    pub fn is_complete(&self) -> bool {
        self.index.is_complete()
    }

    /// Whether the file has seek structure (`docs/design/decisions.md`,
    /// "D19"): no pallet wider than twice the spacing, which only a budget's
    /// leaving checkpoints out makes one ("D319"), every block's header being a
    /// place a decode begins.
    pub fn is_seekable(&self) -> bool {
        let passed_over = self.spend.is_some_and(|spend| spend.passed_over > 0);
        !passed_over || self.largest_pallet() <= self.spacing().saturating_mul(2)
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

    /// How many frames the file holds, as far as the index reaches: every
    /// one once complete, and before, each whose magic lies before its last
    /// checkpoint — a pallet of whole small frames holding many. Skippable
    /// frames are not counted.
    pub fn frame_count(&self) -> u64 {
        self.index.frame_count()
    }

    /// The plaintext spacing the checkpoints were placed at.
    pub fn spacing(&self) -> u64 {
        self.index.spacing().get()
    }

    /// Each pallet's plaintext range, in file order: adjacent, and together the
    /// whole of [`Lz4Index::uncompressed_size`] once the index is complete.
    pub fn pallet_ranges(&self) -> impl ExactSizeIterator<Item = Range<u64>> + '_ {
        (0..self.pallet_count()).map(|pallet| self.task(pallet).plaintext_range())
    }

    /// The largest pallet's plaintext length, which is what a reader must hold
    /// to decode any pallet whole; zero for a file with none.
    pub fn largest_pallet(&self) -> u64 {
        self.pallet_ranges().map(|pallet| pallet.end - pallet.start).max().unwrap_or(0)
    }

    /// The largest parcel's plaintext length, which is what a local reader
    /// decodes into a slot (`docs/design/decisions.md`, "D322"); zero for a
    /// file with none.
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
            pgdt_lz4_seek::Size::Exact(len) | pgdt_lz4_seek::Size::Open { at_least: len } => len,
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
    /// pallet it begins reads: zero between frames and in a frame whose blocks
    /// are independent, its frame's history before it, up to 64 KiB,
    /// otherwise.
    pub fn window_len(&self, checkpoint: usize) -> Option<usize> {
        self.index.checkpoints().get(checkpoint).map(pgdt_lz4_seek::Checkpoint::window_len)
    }

    /// Fill `out`, [`Lz4Index::window_len`] long, with checkpoint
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
                invalid("an lz4 checkpoint's window has no provider to be read through")
            }),
        }
    }

    /// Pallet `pallet`, which the caller has counted.
    pub(crate) fn task(&self, pallet: usize) -> pgdt_lz4_seek::PalletTask {
        self.index.pallet(pallet).expect("a counted pallet")
    }
}

impl PartialEq for Lz4Index {
    /// The checkpoints alone: a provider is where the windows are read from,
    /// not what they are, and what they took follows from which were kept.
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}

impl Eq for Lz4Index {}

impl std::fmt::Debug for Lz4Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lz4Index")
            .field("index", &self.index)
            .field("windows", &self.windows.as_ref().map(|_| "attached"))
            .field("spend", &self.spend)
            .finish()
    }
}

/// The persisted form: the parts `pgdt_lz4_seek::Index::from_parts` takes
/// back, which validates their structure, so a cache damaged there is refused
/// as undecodable rather than handed out as an index; a damaged CRC-32 is
/// refused by its pallet's decode.
#[cfg(feature = "serde")]
pub(in crate::source::compressed) use persisted::Parts;

#[cfg(feature = "serde")]
mod persisted {
    use std::num::NonZeroU64;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{Lz4Index, WindowSpend};

    #[derive(Serialize, Deserialize)]
    pub(in crate::source::compressed) struct Parts {
        pub(in crate::source::compressed::lz4) spacing: NonZeroU64,
        pub(in crate::source::compressed::lz4) checkpoints: Vec<Point>,
        pub(in crate::source::compressed::lz4) parcel_starts: Vec<ParcelStart>,
        pub(in crate::source::compressed::lz4) frames: u64,
        pub(in crate::source::compressed::lz4) largest: Option<Stated>,
        pub(in crate::source::compressed::lz4) end: Option<End>,
        pub(in crate::source::compressed::lz4) spend: Option<WindowSpend>,
    }

    /// A checkpoint: `block`, at a data block's header, what its frame
    /// states and its window's length, `None` between frames.
    #[derive(Serialize, Deserialize)]
    pub(in crate::source::compressed::lz4) struct Point {
        pub(in crate::source::compressed::lz4) plaintext: u64,
        pub(in crate::source::compressed::lz4) offset: u64,
        pub(in crate::source::compressed::lz4) block: Option<Block>,
    }

    /// A parcel start: where a parcel begins, at a checkpoint or a place inside
    /// a pallet no window was kept of, and its CRC-32.
    #[derive(Serialize, Deserialize)]
    pub(in crate::source::compressed::lz4) struct ParcelStart {
        plaintext: u64,
        offset: u64,
        crc: u32,
    }

    /// What a block's checkpoint carries of its frame: what its header
    /// states, where the frame's plaintext began, and the window's length.
    #[derive(Serialize, Deserialize)]
    pub(in crate::source::compressed::lz4) struct Block {
        pub(in crate::source::compressed::lz4) stated: Stated,
        pub(in crate::source::compressed::lz4) frame_plaintext: u64,
        pub(in crate::source::compressed::lz4) window: u32,
    }

    /// A frame's descriptor, field for field.
    #[derive(Serialize, Deserialize)]
    pub(in crate::source::compressed::lz4) struct Stated {
        legacy: bool,
        linked: bool,
        block_checksums: bool,
        content_checksum: bool,
        block_max: u32,
        content_size: Option<u64>,
    }

    impl From<pgdt_lz4_seek::Descriptor> for Stated {
        fn from(d: pgdt_lz4_seek::Descriptor) -> Self {
            Stated {
                legacy: d.legacy,
                linked: d.linked,
                block_checksums: d.block_checksums,
                content_checksum: d.content_checksum,
                block_max: d.block_max,
                content_size: d.content_size,
            }
        }
    }

    impl From<Stated> for pgdt_lz4_seek::Descriptor {
        fn from(s: Stated) -> Self {
            pgdt_lz4_seek::Descriptor {
                legacy: s.legacy,
                linked: s.linked,
                block_checksums: s.block_checksums,
                content_checksum: s.content_checksum,
                block_max: s.block_max,
                content_size: s.content_size,
            }
        }
    }

    #[derive(Serialize, Deserialize)]
    pub(in crate::source::compressed::lz4) struct End {
        plaintext: u64,
        compressed: u64,
    }

    impl Parts {
        /// `index`'s checkpoints from `from` on, the parcel starts of their
        /// pallets, and what it states beside them.
        pub(in crate::source::compressed) fn of(
            Lz4Index { index, spend, .. }: &Lz4Index,
            from: usize,
        ) -> Parts {
            let checkpoints = index
                .checkpoints()
                .iter()
                .skip(from)
                .map(|c| {
                    let block = match c.start {
                        pgdt_lz4_seek::Start::Frame => None,
                        pgdt_lz4_seek::Start::Block { descriptor, frame_plaintext, window } => {
                            Some(Block { stated: descriptor.into(), frame_plaintext, window })
                        }
                    };
                    Point { plaintext: c.plaintext, offset: c.offset, block }
                })
                .collect();
            let after = index.checkpoints().get(from).map_or(u64::MAX, |c| c.offset);
            let parcel_starts = index
                .parcel_starts()
                .iter()
                .filter(|s| s.offset >= after)
                .map(|s| ParcelStart {
                    plaintext: s.plaintext,
                    offset: s.offset,
                    crc: s.crc.expect("an index's parcel start carries its CRC-32"),
                })
                .collect();
            let end = index.end().map(|e| End { plaintext: e.plaintext, compressed: e.compressed });
            Parts {
                spacing: index.spacing(),
                checkpoints,
                parcel_starts,
                frames: index.frame_count(),
                largest: index.largest_descriptor().map(Stated::from),
                end,
                spend: *spend,
            }
        }

        /// `later`, parts of the same index once it had grown, whose first
        /// checkpoint is this one's at `from`: each from there on is `later`'s,
        /// and so is what it states beside them. `false` where `from` is past
        /// these.
        pub(in crate::source::compressed) fn extend(&mut self, from: usize, later: Parts) -> bool {
            if from > self.checkpoints.len() {
                return false;
            }
            let after = self.checkpoints.get(from).map_or(u64::MAX, |c| c.offset);
            let mut parcel_starts = std::mem::take(&mut self.parcel_starts);
            parcel_starts.retain(|s| s.offset < after);
            parcel_starts.extend(later.parcel_starts);
            let mut checkpoints = std::mem::take(&mut self.checkpoints);
            checkpoints.truncate(from);
            checkpoints.extend(later.checkpoints);
            *self = Parts { checkpoints, parcel_starts, ..later };
            true
        }

        /// The index these are every part of, or why they are none's.
        pub(in crate::source::compressed) fn index(self) -> Result<Lz4Index, String> {
            let checkpoints = self
                .checkpoints
                .into_iter()
                .map(|p| {
                    let start = match p.block {
                        None => pgdt_lz4_seek::Start::Frame,
                        Some(b) => pgdt_lz4_seek::Start::Block {
                            descriptor: b.stated.into(),
                            frame_plaintext: b.frame_plaintext,
                            window: b.window,
                        },
                    };
                    pgdt_lz4_seek::Checkpoint { plaintext: p.plaintext, offset: p.offset, start }
                })
                .collect();
            let end = self
                .end
                .map(|e| pgdt_lz4_seek::End { plaintext: e.plaintext, compressed: e.compressed });
            let parcel_starts = self
                .parcel_starts
                .into_iter()
                .map(|s| pgdt_lz4_seek::ParcelStart {
                    plaintext: s.plaintext,
                    offset: s.offset,
                    crc: Some(s.crc),
                })
                .collect();
            let largest = self.largest.map(pgdt_lz4_seek::Descriptor::from);
            let index = pgdt_lz4_seek::Index::from_parts(
                self.spacing,
                checkpoints,
                parcel_starts,
                self.frames,
                largest,
                end,
            )
            .map_err(|e| e.to_string())?;
            Ok(Lz4Index { index, windows: None, spend: self.spend })
        }
    }

    impl Serialize for Lz4Index {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            Parts::of(self, 0).serialize(serializer)
        }
    }

    impl<'de> Deserialize<'de> for Lz4Index {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            Parts::deserialize(deserializer)?.index().map_err(serde::de::Error::custom)
        }
    }
}
