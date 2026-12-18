//! What the compression index names of zstd: its checkpoints as this crate
//! hands them out, the magic recognition reads, and the first frame's header
//! a fresh pass derives its spacing from — a leaf, so the index can name the
//! layout without reaching the codec that decodes it.

use std::ops::Range;
use std::sync::Arc;

use super::super::WindowProvider;
use super::super::budget::WindowSpend;
use super::super::spacing::CHECKPOINT_SPACING;

/// The longest zstd frame header, which a probe reads behind a file's
/// leading skippable frames.
pub(crate) const ZSTD_HEADER_MAX: usize = pgdt_zstd_seek::HEADER_MAX;

/// Whether `leading` opens with a zstd frame's magic.
pub(crate) fn is_zstd(leading: &[u8]) -> bool {
    matches!(magic(leading), Some(pgdt_zstd_seek::Magic::Frame))
}

/// The bytes an origin's probe read that a zstd file's first frame header
/// is among: `leading`, the file's first bytes, and where those open with a
/// skippable frame, `behind`, the bytes behind the skippable frames, at
/// compressed offset `behind_at`.
#[derive(Clone, Copy)]
pub(crate) struct FrameHead<'a> {
    pub(crate) leading: &'a [u8],
    pub(crate) behind: &'a [u8],
    pub(crate) behind_at: u64,
}

fn magic(bytes: &[u8]) -> Option<pgdt_zstd_seek::Magic> {
    pgdt_zstd_seek::Magic::of(bytes.get(..4)?.try_into().expect("four"))
}

/// Where a zstd file's pallets sit — its checkpoints, each a frame's start or a
/// block's header, the span from one to the next a pallet — and where each
/// checkpoint's window is read from: [`CompressionIndex::Zstd`]'s layout.
///
/// **Opaque**: `pgdt_zstd_seek`, whose index this wraps, is a leaf crate
/// kept extractable (`docs/design/roadmap.md`, "A leaf crate stays
/// extractable"), so its types are not part of this crate's API. What an embedder reads is the
/// file's shape, through the methods below; what it persists is the
/// checkpoints whole, under the `serde` feature.
///
/// **A pallet is a run of parcels**, each with its parcel start, its offsets and
/// its CRC-32, which a pallet decode compares as it passes the parcel's end: a
/// pallet's first at its checkpoint, one at each place a first pass's budget
/// kept no window of, and one at each multiple of the shipped spacing between
/// checkpoints a wide window spaces further apart (`docs/design/decisions.md`,
/// "D286").
///
/// **No window is held**: each checkpoint's offsets, what its frame states and
/// the lengths of what it carries, each parcel start's offsets and CRC-32, the spacing, frame
/// count and end, and the largest window any frame declares, the last what a
/// pallet decode is charged (`docs/design/decisions.md`, "D287"). A pallet decode
/// at a block boundary needs the entropy and the plaintext its frame carries
/// there, which are read through the [`WindowProvider`] riding beside the
/// checkpoints as that decode begins, so the index stays the size of its
/// offsets (`docs/design/decisions.md`, "D286"). The provider is neither
/// persisted nor compared: two indexes are equal where they describe the same
/// checkpoints, whoever keeps the windows.
///
/// [`CompressionIndex::Zstd`]: super::super::CompressionIndex::Zstd
#[derive(Clone)]
pub struct ZstdIndex {
    pub(crate) index: pgdt_zstd_seek::Index,
    pub(crate) windows: Option<Arc<dyn WindowProvider>>,
    /// What a first pass's windows took of the budget it placed its
    /// checkpoints within; `None` where no pass placed them.
    pub(crate) spend: Option<WindowSpend>,
}

impl ZstdIndex {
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
    /// "D19"): no pallet wider than twice the spacing a gzip file's checkpoints
    /// are placed at (D113). A file whose first frame declares a window past a
    /// twelfth of it spaces its checkpoints wider (D286), past twice it from
    /// about a sixth, and a writer's run of blocks
    /// carrying no sequences after an RLE table resumes nowhere inside it, so a pallet is read
    /// correctly either way, by decoding from its start.
    pub fn is_seekable(&self) -> bool {
        self.largest_pallet() <= CHECKPOINT_SPACING.get().saturating_mul(2)
    }

    /// Whether the index was read from the file's seek table, each pallet whole
    /// frames the table lists (`docs/design/decisions.md`, "D290"), rather
    /// than placed by a first pass: a pallet wider than twice the spacing then
    /// holds a frame wider than one, and never wants the seekable format.
    pub fn is_from_seek_table(&self) -> bool {
        self.index
            .checkpoints()
            .iter()
            .any(|c| matches!(c.start, pgdt_zstd_seek::Start::Seekable { .. }))
    }

    /// The largest window any frame the index counts declares: what a pallet
    /// decode is charged, `None` where it counts no frame.
    pub fn largest_window(&self) -> Option<u64> {
        self.index.largest_window()
    }

    /// How many pallets can be decoded: every checkpoint's, but the last's while
    /// the index is incomplete.
    pub fn pallet_count(&self) -> usize {
        self.index.pallet_count()
    }

    /// How many parcels the decodable pallets hold: one for each parcel start,
    /// a pallet's first and each place inside it its pass placed no checkpoint
    /// at, or kept no window of.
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

    /// The plaintext spacing the checkpoints were placed at: the shipped one,
    /// or twelve of the first frame's windows where that is wider, the parcel
    /// starts between them at the shipped one (`docs/design/decisions.md`,
    /// "D286").
    pub fn spacing(&self) -> u64 {
        self.index.spacing().checkpoint.get()
    }

    /// Each pallet's plaintext range, in file order: adjacent, and together the
    /// whole of [`ZstdIndex::uncompressed_size`] once the index is complete.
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
            pgdt_zstd_seek::Size::Exact(len) | pgdt_zstd_seek::Size::Open { at_least: len } => len,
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
    /// pallet it begins reads: zero between frames in a pass's index, the
    /// table entries of the frames its pallet spans in a seek table's, and at a
    /// block boundary the frame's entropy and its plaintext before it, up to
    /// its window.
    pub fn window_len(&self, checkpoint: usize) -> Option<usize> {
        self.index.checkpoints().get(checkpoint).map(pgdt_zstd_seek::Checkpoint::window_len)
    }

    /// Fill `out`, [`ZstdIndex::window_len`] long, with checkpoint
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
                invalid("a zstd checkpoint's window has no provider to be read through")
            }),
        }
    }

    /// Pallet `pallet`, which the caller has counted.
    pub(crate) fn task(&self, pallet: usize) -> pgdt_zstd_seek::PalletTask {
        self.index.pallet(pallet).expect("a counted pallet")
    }
}

impl PartialEq for ZstdIndex {
    /// The checkpoints alone: a provider is where the windows are read from,
    /// not what they are, and what they took follows from which were kept.
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}

impl Eq for ZstdIndex {}

impl std::fmt::Debug for ZstdIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZstdIndex")
            .field("index", &self.index)
            .field("windows", &self.windows.as_ref().map(|_| "attached"))
            .field("spend", &self.spend)
            .finish()
    }
}

/// The persisted form: the parts `pgdt_zstd_seek::Index::from_parts` takes
/// back, which validates their structure, so a cache damaged there is refused
/// as undecodable rather than handed out as an index; a damaged CRC-32 is
/// refused by its pallet's decode, and a damaged window as it is read, its stored
/// form held to a CRC-32 of its own (`docs/design/decisions.md`, "D114").
#[cfg(feature = "serde")]
pub(in crate::source::compressed) use persisted::Parts;

#[cfg(feature = "serde")]
mod persisted {
    use std::num::NonZeroU64;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{WindowSpend, ZstdIndex};

    #[derive(Serialize, Deserialize)]
    pub(in crate::source::compressed) struct Parts {
        spacing: NonZeroU64,
        parcel_spacing: NonZeroU64,
        checkpoints: Vec<Point>,
        parcel_starts: Vec<ParcelStart>,
        frames: u64,
        largest: Option<u64>,
        end: Option<End>,
        spend: Option<WindowSpend>,
    }

    /// A checkpoint: `block`, at a block boundary, what its frame states and
    /// what it carries there, `None` between frames; `listed`, in an index
    /// read from a seek table, the entries its pallet spans.
    #[derive(Serialize, Deserialize)]
    struct Point {
        plaintext: u64,
        offset: u64,
        block: Option<Block>,
        listed: Option<Listed>,
    }

    /// A parcel start: where a parcel begins, at a checkpoint or a place inside
    /// a pallet, and its CRC-32, none in a seek table's index.
    #[derive(Serialize, Deserialize)]
    struct ParcelStart {
        plaintext: u64,
        offset: u64,
        crc: Option<u32>,
    }

    /// How many of a seek table's entries a pallet spans, and whether each
    /// carries its frame's checksum.
    #[derive(Serialize, Deserialize)]
    struct Listed {
        entries: u32,
        checksums: bool,
    }

    /// What a block boundary's checkpoint carries of its frame: what its
    /// header states, where the frame's plaintext began, and the lengths of
    /// the entropy and the history its window holds.
    #[derive(Serialize, Deserialize)]
    struct Block {
        stated: Stated,
        frame_plaintext: u64,
        entropy: u16,
        history: u32,
    }

    /// A frame's descriptor, field for field.
    #[derive(Serialize, Deserialize)]
    struct Stated {
        window: u64,
        content_size: Option<u64>,
        checksum: bool,
    }

    impl From<pgdt_zstd_seek::Descriptor> for Stated {
        fn from(d: pgdt_zstd_seek::Descriptor) -> Self {
            Stated { window: d.window, content_size: d.content_size, checksum: d.checksum }
        }
    }

    impl From<Stated> for pgdt_zstd_seek::Descriptor {
        fn from(s: Stated) -> Self {
            pgdt_zstd_seek::Descriptor {
                window: s.window,
                content_size: s.content_size,
                checksum: s.checksum,
            }
        }
    }

    #[derive(Serialize, Deserialize)]
    struct End {
        plaintext: u64,
        compressed: u64,
    }

    impl Parts {
        /// `index`'s checkpoints from `from` on, the parcel starts of their
        /// pallets, and what it states beside them.
        pub(in crate::source::compressed) fn of(
            ZstdIndex { index, spend, .. }: &ZstdIndex,
            from: usize,
        ) -> Parts {
            let checkpoints = index
                .checkpoints()
                .iter()
                .skip(from)
                .map(|c| {
                    let listed = match c.start {
                        pgdt_zstd_seek::Start::Seekable { entries, checksums } => {
                            Some(Listed { entries, checksums })
                        }
                        _ => None,
                    };
                    let block = match c.start {
                        pgdt_zstd_seek::Start::Frame | pgdt_zstd_seek::Start::Seekable { .. } => {
                            None
                        }
                        pgdt_zstd_seek::Start::Block {
                            descriptor,
                            frame_plaintext,
                            entropy,
                            history,
                        } => Some(Block {
                            stated: descriptor.into(),
                            frame_plaintext,
                            entropy,
                            history,
                        }),
                    };
                    Point { plaintext: c.plaintext, offset: c.offset, block, listed }
                })
                .collect();
            let after = index.checkpoints().get(from).map_or(u64::MAX, |c| c.offset);
            let parcel_starts = index
                .parcel_starts()
                .iter()
                .filter(|s| s.offset >= after)
                .map(|s| ParcelStart { plaintext: s.plaintext, offset: s.offset, crc: s.crc })
                .collect();
            let end = index.end().map(|e| End { plaintext: e.plaintext, compressed: e.compressed });
            Parts {
                spacing: index.spacing().checkpoint,
                parcel_spacing: index.spacing().parcel,
                checkpoints,
                parcel_starts,
                frames: index.frame_count(),
                largest: index.largest_window(),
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
        pub(in crate::source::compressed) fn index(self) -> Result<ZstdIndex, String> {
            let checkpoints = self
                .checkpoints
                .into_iter()
                .map(|p| {
                    let start = match (p.block, p.listed) {
                        (None, None) => pgdt_zstd_seek::Start::Frame,
                        (None, Some(l)) => pgdt_zstd_seek::Start::Seekable {
                            entries: l.entries,
                            checksums: l.checksums,
                        },
                        (Some(_), Some(_)) => {
                            return Err(String::from(
                                "a zstd checkpoint both inside a frame and a seek table's",
                            ));
                        }
                        (Some(b), None) => pgdt_zstd_seek::Start::Block {
                            descriptor: b.stated.into(),
                            frame_plaintext: b.frame_plaintext,
                            entropy: b.entropy,
                            history: b.history,
                        },
                    };
                    Ok(pgdt_zstd_seek::Checkpoint {
                        plaintext: p.plaintext,
                        offset: p.offset,
                        start,
                    })
                })
                .collect::<Result<_, String>>()?;
            let end = self
                .end
                .map(|e| pgdt_zstd_seek::End { plaintext: e.plaintext, compressed: e.compressed });
            let parcel_starts = self
                .parcel_starts
                .into_iter()
                .map(|s| pgdt_zstd_seek::ParcelStart {
                    plaintext: s.plaintext,
                    offset: s.offset,
                    crc: s.crc,
                })
                .collect();
            let spacing =
                pgdt_zstd_seek::Spacing { parcel: self.parcel_spacing, checkpoint: self.spacing };
            let index = pgdt_zstd_seek::Index::from_parts(
                spacing,
                checkpoints,
                parcel_starts,
                self.frames,
                self.largest,
                end,
            )
            .map_err(|e| e.to_string())?;
            Ok(ZstdIndex { index, windows: None, spend: self.spend })
        }
    }

    impl Serialize for ZstdIndex {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            Parts::of(self, 0).serialize(serializer)
        }
    }

    impl<'de> Deserialize<'de> for ZstdIndex {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            Parts::deserialize(deserializer)?.index().map_err(serde::de::Error::custom)
        }
    }
}
