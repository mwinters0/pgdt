//! The cache's files — what they encode ([`CacheFile`]), the bytes they are
//! laid out in ([`layout`]), the journal an unfinished one's map is appended
//! to ([`journal`]), the reading of them every load goes through ([`read`]),
//! the store every save goes through ([`write`]) and a gzip, lz4 or zstd
//! cache's windows as a load hands them out ([`windows`]) — and what a read of
//! them finds ([`CacheStatus`], [`LoadedCache`]), with the shape of the
//! container under its offsets ([`CompressionShape`]) and the rest it persists
//! ([`CacheEnvelope`]). Those are the cache's API; the format is not, reached
//! through `internal` for the tests that write a cache by hand.

use std::io::{Read, Write};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::identity::{OriginMatch, SourceIdentity, WeakIdentity};
use pgdt_core::{EntryName, Unusable};
use pgdt_io::{CompressionIndex, Extent, OpenedDump, WindowPlace};
use pgdt_model::{ArchiveFormat, DumpIndex};

mod journal;
mod layout;
mod read;
mod windows;
mod write;

pub(super) use self::journal::Written;
#[cfg(any(test, feature = "test-support"))]
pub use self::layout::CACHE_MAGIC;
pub use self::read::read_cache_file;
pub(super) use self::read::{Kept, ReadCache, Sight, read_cache, read_cache_at, sight};
pub(super) use self::write::{CacheStore, names, step};
#[cfg(test)]
pub(super) use self::write::{Left, steps_of};
#[cfg(any(test, feature = "test-support"))]
pub use self::write::{check_saves, write_cache_file};

/// What [`Error::File`](pgdt_core::Error::File) says was being done to a cache
/// that failed to open.
pub(super) const OPEN_CACHE: &str = "open the cache at";
/// What it says was being done to a cache a read of failed.
pub(super) const READ_CACHE: &str = "read the cache at";
/// What it says was being done to a cache a write to failed.
pub(super) const WRITE_CACHE: &str = "write the cache at";

/// What produced the indexed blocks' byte offsets. Plain-format offsets are
/// raw file positions; an archive's count in the entry holding the block
/// ([`pgdt_model::BlockAddress::entry`]), so the two must never be silently
/// conflated. Read off the index as it is saved
/// ([`pgdt_model::DumpIndex::archive`]).
///
/// A source compressed whole is indexed by its plaintext's offsets — byte for
/// byte what a scan of the same content uncompressed produces — so this says
/// what that plaintext is, and the compression is the [`CompressionIndex`]
/// beside it (`docs/design/decisions.md`, "D21", "D316").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContainerKind {
    Plain,
    /// A `--format=custom` archive.
    Custom,
    /// A `--format=directory` archive.
    Directory,
    /// A `--format=tar` archive.
    Tar,
}

impl ContainerKind {
    /// What `index` maps.
    pub fn of(index: &DumpIndex) -> Self {
        match index.archive.as_ref().map(|archive| archive.format) {
            None => Self::Plain,
            Some(ArchiveFormat::Custom) => Self::Custom,
            Some(ArchiveFormat::Directory) => Self::Directory,
            Some(ArchiveFormat::Tar) => Self::Tar,
        }
    }
}

/// What a cache holds. [`CacheFileRef`] is what a finished one's head encodes,
/// the same fields in this order, so the two change together; an unfinished
/// one's journal writes them apart (`docs/design/decisions.md`, "D318").
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheFile {
    pub container_kind: ContainerKind,
    /// The index of every compressed stream whose plaintext this cache's
    /// offsets count in, the file's own among them where it is compressed
    /// whole ([`CacheFile::compression`]), none for a source that needs none
    /// (`docs/design/decisions.md`, "D21"). A sibling of [`ContainerKind`],
    /// not a value of it: see that type's docs.
    ///
    /// Saved from [`OpenedDump::compression_indexes`], which a compressed
    /// source answers from the index it has built — at open, or a first
    /// pass's as far as it has read — so persisting a cache never rebuilds
    /// it; read back before any source exists ([`CacheMode::open`](super::CacheMode::open)),
    /// which spares every later command that build.
    pub streams: Vec<StreamIndex>,
    pub identity: SourceIdentity,
    /// The addressable (decompressed, for a compressed source) length —
    /// [`ByteRangeSource::extent`](pgdt_io::ByteRangeSource::extent) as
    /// observed at save time, open where the source's end had not been read
    /// yet. Its own field, not an alias of `identity`'s stored size
    /// (`docs/design/decisions.md`, "D21"), and what
    /// [`LoadedCache::extent`] hands out for the coverage arithmetic.
    pub extent: Extent,
    /// The last day of the calendar the index's unrepresentable counts were
    /// taken under ([`pgdt_model::calendar_end`]): a build whose calendar
    /// ends elsewhere refuses a cache holding one
    /// ([`Unusable::CalendarChanged`]; `docs/design/decisions.md`, "D96").
    pub calendar_end: i32,
    pub index: DumpIndex,
}

impl CacheFile {
    /// The index of the file's own compression, where it is compressed whole.
    pub fn compression(&self) -> Option<&CompressionIndex> {
        self.streams.iter().find(|stream| stream.entry.is_none()).map(|stream| &stream.index)
    }
}

/// One compressed stream's index, and where in the cache's file its windows
/// are.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamIndex {
    /// The archive's entry whose data the stream is, as a
    /// [`Position`](pgdt_core::Position) names one, or `None` for the file.
    pub entry: Option<Arc<EntryName>>,
    pub index: CompressionIndex,
    /// Each checkpoint's window, in checkpoint order; none for an index whose
    /// pallets need none. A save states them, and a load hands them to the
    /// provider `index` then carries, leaving none here.
    pub windows: Vec<WindowPlace>,
}

impl StreamIndex {
    /// Every index `dump` answers, in its order, their windows not yet placed:
    /// but a custom archive's entry's whose places `index`, `dump`'s map, was
    /// never told, its read refused past the end of its stream, by which alone a
    /// load reads one (`docs/design/decisions.md`, "D334").
    pub fn of_dump(dump: &OpenedDump, index: &DumpIndex) -> Vec<StreamIndex> {
        let entries = index.archive.as_deref().map(|archive| &archive.entries[..]);
        let placed = |(entry, _): &(Option<Arc<EntryName>>, CompressionIndex)| {
            let own = entry.as_ref().and_then(|name| entries?.get(name.place as usize));
            own.is_none_or(|entry| entry.file.is_some() || !entry.places.is_empty())
        };
        let stream = |(entry, index)| StreamIndex { entry, index, windows: Vec::new() };
        dump.compression_indexes().into_iter().filter(placed).map(stream).collect()
    }

    /// The file's own alone, where it is compressed whole by `index`.
    #[cfg(test)]
    pub fn of_file(index: Option<CompressionIndex>) -> Vec<StreamIndex> {
        let stream = |index| StreamIndex { entry: None, index, windows: Vec::new() };
        index.into_iter().map(stream).collect()
    }
}

/// The shape of the container a cache's offsets sit under, read off the
/// persisted [`CompressionIndex`], each codec's terms mapped onto one shape:
/// an `.xz` file's streams and blocks, a gzip file's members and an lz4 or
/// zstd file's frames, the pallets between its checkpoints and their parcels.
///
/// Four numbers, each answering a question the user is otherwise sent to
/// `xz --list` for. `largest_pallet` is what a
/// memory budget is compared against four times over where its pallets are one
/// parcel each, one reader's beside the further ones the pool keeps, plus the
/// chunk buffer and the decoder's own working memory — a reader holding its
/// largest parcel where a pallet holds several
/// (`pgdt_io::CompressionIndex::largest_parcel`) — so where each pallet is one parcel and
/// not a small one it is most of the
/// read-buffer budget `--memory` has to leave when a query says the parcel path was declined, and
/// that query's own note states the whole of it
/// (`pgdt_query::PlanNoteKind::CompressedParcelPathDeclined`); `pallets` is how much
/// seeking the file offers at all, and `parcels` how many checks a pallet's
/// decode makes as it passes, as many as `pallets` but where a first pass's
/// budget kept a checkpoint's window out or a zstd frame's window spaces its
/// checkpoints wider than its parcels; `streams` is what explains a slow first
/// command, a concatenated file costing one seek per stream to walk
/// (`docs/design/decisions.md`, "D18").
///
/// **Derived, not stored** — a projection of the compression index the cache
/// file already holds, computed on load like the diagnostics beside it. It is a
/// property of the *file*, which is why a cache answers it with no dump
/// present, unlike a budget decline, which depends on the run and reaches a
/// caller as `pgdt_query::PlanNoteKind::CompressedParcelPathDeclined`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CompressionShape {
    /// The container: `"xz"`, `"gzip"`, `"lz4"` or `"zstd"`. A word rather
    /// than an enum, being a name to print.
    pub container: &'static str,
    pub streams: usize,
    pub pallets: usize,
    pub parcels: usize,
    pub largest_pallet: u64,
}

impl CompressionShape {
    pub(super) fn of(index: &CompressionIndex) -> Self {
        let streams = match index {
            CompressionIndex::Xz(table) => table.stream_count(),
            CompressionIndex::Gzip(checkpoints) => checkpoints.member_count(),
            CompressionIndex::Lz4(checkpoints) => {
                usize::try_from(checkpoints.frame_count()).unwrap_or(usize::MAX)
            }
            CompressionIndex::Zstd(checkpoints) => {
                usize::try_from(checkpoints.frame_count()).unwrap_or(usize::MAX)
            }
        };
        Self {
            container: index.codec(),
            streams,
            pallets: index.pallet_count(),
            parcels: index.parcel_count(),
            largest_pallet: index.largest_pallet(),
        }
    }
}

/// Everything a cache file persists beside its index, its compression indexes
/// and `extent`, as it was read or, for an archive with no cache, as one would
/// hold it, handed out on
/// [`LoadedCache`] so a reporting caller can export the file but an archive's
/// entries' indexes, which no caller is handed and `pgdt info --json --detail` leaves out (`docs/design/decisions.md`, "D67").
///
/// **Opaque to Rust, whole to serde**: the fields stay private, so no caller
/// matches on `SourceIdentity` or reads the index through this, and its
/// `Serialize` is the persisted types' own, variant tags included. Moved out
/// of the decoded file rather than copied, so carrying it costs nothing the
/// load did not already hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CacheEnvelope {
    pub(super) format_version: u32,
    pub(super) container_kind: ContainerKind,
    pub(super) identity: SourceIdentity,
    pub(super) calendar_end: i32,
}

/// What a read of a cache path found: nothing, something that cannot be
/// used and why, or a cache this build can read, checked against the live
/// source's identity where there is one — see the parent module's docs.
///
/// Each unusable outcome is named and stays named all the way to the caller:
/// an open refuses with it, or carries it across as
/// [`Held::Replacing`](super::Held::Replacing), rather than answering `None`
/// (`docs/design/decisions.md`, "D22").
// One value a run, moved once or twice and never stored in bulk, so boxing
// the loaded cache would buy an allocation and save nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheStatus {
    /// Nothing at this path, or what no save has finished into.
    Missing,
    /// Something is at this path that cannot be used, and why.
    Unusable(Unusable),
    /// A cache this build can read, mapping the whole file or a prefix of it
    /// ([`LoadedCache::is_complete`]).
    Loaded(LoadedCache),
}

/// A cache this build can read, and what its file records beside the index.
///
/// **Complete or not is the index's own coverage**, asked of
/// [`LoadedCache::is_complete`]: a short one is a real, not-yet-finished scan
/// (a preamble-only scan, or a query that stopped once its target settled),
/// not a defect (`docs/design/decisions.md`, "D22"). What "not enough" means is
/// the caller's: `pgdt info` states the coverage
/// (`docs/design/decisions.md`, "The CLI"), a scan resuming builds on the
/// partial index, and the DataFusion provider refuses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedCache {
    pub index: DumpIndex,
    /// What the source's current modification signal says against the one
    /// recorded at save time, which itself never makes the cache unusable
    /// (see the module docs); always agreeing where no source was compared.
    pub weak: WeakIdentity,
    /// What the source's origin says against the recorded one, as advisory
    /// as `weak`.
    pub origin: OriginMatch,
    /// `CacheFile::extent`: a reporting caller states coverage against
    /// it, and a cache-only caller has no live source to stat.
    pub extent: Extent,
    /// The container's shape where one sits under these offsets and `None` for
    /// a plain file — read off the persisted index, so a cache-only
    /// caller answers it with no dump present ([`CompressionShape`]).
    pub compression: Option<CompressionShape>,
    /// The index `compression` is the shape of, as the file persists it — its
    /// windows are not here, being its provider's to read. Apart from the envelope because
    /// it grows with the dump, so an export can leave it out.
    pub compression_index: Option<CompressionIndex>,
    /// The rest of what the file persists but an archive's entries' indexes, for a caller exporting it
    /// ([`CacheEnvelope`]).
    pub envelope: CacheEnvelope,
}

impl LoadedCache {
    /// Whether the map lists every block of the file
    /// ([`DumpIndex::is_whole`]): an archive's always, and a plain dump's where
    /// its `scanned_through` reaches the file's recorded extent, which a map of
    /// a source whose end was not known never does.
    pub fn is_complete(&self) -> bool {
        self.index.is_whole(self.extent.exact())
    }
}

/// What a save is handed: [`CacheFile`]'s fields in [`CacheFile`]'s order, the
/// index borrowed rather than cloned, so the bytes of a head are the ones an
/// owned `CacheFile` encodes to and [`read_cache_file`] decodes.
#[derive(Serialize)]
pub struct CacheFileRef<'a> {
    pub container_kind: ContainerKind,
    /// Their windows' places the store's to state, as it puts them in the file.
    pub streams: Vec<StreamIndex>,
    pub identity: SourceIdentity,
    pub extent: Extent,
    pub calendar_end: i32,
    pub index: &'a DumpIndex,
}

/// A reader or writer passing its bytes through to `inner` and taking their
/// CRC-32 as they pass: what a save encodes the [`CacheFile`] through, and a
/// load decodes it through, so the checksum is taken over exactly the
/// head's version and the encoding and neither side holds the encoding whole
/// (`docs/design/decisions.md`, "D20", "D78").
struct Checksummed<T> {
    inner: T,
    hasher: crc32fast::Hasher,
    passed: u64,
}

impl<T> Checksummed<T> {
    /// Over `ahead` first, which does not pass through.
    fn new(inner: T, ahead: &[u8]) -> Self {
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(ahead);
        Self { inner, hasher, passed: 0 }
    }

    /// How many bytes passed, and the CRC-32 of those ahead and them.
    fn finish(self) -> (u64, u32) {
        (self.passed, self.hasher.finalize())
    }
}

impl<R: Read> Read for Checksummed<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.hasher.update(&buf[..read]);
        self.passed += read as u64;
        Ok(read)
    }
}

impl<W: Write> Write for Checksummed<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.hasher.update(&buf[..written]);
        self.passed += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests;
