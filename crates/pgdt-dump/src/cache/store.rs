//! A cache read against its source and written from it: where one sits by
//! default ([`colocated_path`]), what a decoded cache settles before any
//! source exists ([`settled_by`]), a decoded cache checked against a
//! live source ([`against_source`]), a load with no source ([`load_offline`]),
//! and what a save writes of one ([`head_of`], [`is_finished`]) — see the
//! parent module's docs for what each refuses and why. `load` and `save` are no
//! entry point of their own: a caller opens through
//! [`CacheMode::open`](super::CacheMode::open) and saves through its watched
//! [`save`](super::CacheWriter::save), and tests that write a cache by hand or
//! read back what a run saved reach them through `internal`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::file::{
    CacheEnvelope, CacheFile, CacheFileRef, CacheStatus, CompressionShape, ContainerKind,
    LoadedCache, StreamIndex, read_cache_file,
};
use super::identity::{OriginMatch, SourceIdentity, WeakIdentity};
use crate::map::derived_diagnostics;
use pgdt_core::internal::StatisticsScope;
use pgdt_core::{EntryName, Result, Unusable};
use pgdt_io::{
    CompressionIndex, EntryStored, Extent, KnownCompression, OpenedDump, Origin, OwnedSource,
};
use pgdt_model::{CACHE_FORMAT_VERSION, DataBlock, DumpIndex, SpanBody, calendar_end};

/// The default cache location when no explicit path is given:
/// `<dump-path>.pgdt`, **beside the dump, a directory too**: a path ending in a
/// separator is the name ahead of it, and one ending in no name, `.` or `..`, is
/// resolved to the directory's own.
pub fn colocated_path(dump_path: &Path) -> PathBuf {
    let resolved = match dump_path.file_name() {
        Some(_) => None,
        None => dump_path.canonicalize().ok(),
    };
    let dump_path = resolved.as_deref().unwrap_or(dump_path);
    let beside = |name: &OsStr| {
        let mut name = name.to_owned();
        name.push(".pgdt");
        name
    };
    match dump_path.file_name() {
        Some(name) => dump_path.with_file_name(beside(name)),
        None => PathBuf::from(beside(dump_path.as_os_str())),
    }
}

/// Load a cache from `path` and validate it against `dump`'s current
/// identity. See [`CacheStatus`] and the module docs for what "validate"
/// means. A hard I/O error reading `path` (anything but "not found") still
/// propagates; what the file *holds* is answered as a status. A test's
/// alone: a caller opens through [`CacheMode::open`](super::CacheMode::open).
#[cfg(any(test, feature = "test-support"))]
pub async fn load(path: &Path, dump: &OpenedDump) -> Result<CacheStatus> {
    match read_cache_file(path)? {
        Ok(file) => against_source(file, dump).await,
        Err(status) => Ok(status),
    }
}

/// A decoded cache file checked against `dump`'s current identity: the
/// stored size, or a directory archive's files, which refuse, then the weak
/// signals, which do not. A directory's source is told of them first, by the
/// cache's map ([`archive::lay`](crate::archive::lay)), which is the open's to do.
///
/// **The compression layer is compared as well as the size**: a source opened
/// without the cache's claim — an embedder's, or one opened claiming nothing
/// where the origin could not be probed ([`settled_by`]) — would otherwise be handed offsets
/// another file's seek table produced ([`Unusable::CompressionContradicted`];
/// `docs/design/decisions.md`, "D20"). **So is each entry's of an archive**,
/// against how many bytes its stream holds, and the dump is told them all, a
/// read of one entering at its rows ("D333").
pub(super) async fn against_source(file: CacheFile, dump: &OpenedDump) -> Result<CacheStatus> {
    let live = SourceIdentity::observe(dump).await?;
    if let Some(found) = file.identity.directory_change(&live) {
        return Ok(CacheStatus::Unusable(Unusable::DirectoryChanged { found }));
    }
    let (cached_stored_size, live_stored_size) = (file.identity.stored_size(), live.stored_size());
    if cached_stored_size != live_stored_size {
        return Ok(CacheStatus::Unusable(Unusable::SourceChanged {
            cached_stored_size,
            live_stored_size,
        }));
    }
    let weak = file.identity.weak_against(&live);
    let origin = file.identity.origin_against(&live);
    // Last, the dump keeping what it is told of a cache believed.
    let told = file.compression() == dump.compression_index().as_ref()
        && entry_indexes(&file, &live).is_some_and(|indexes| dump.load_entry_indexes(indexes));
    if !told {
        return Ok(CacheStatus::Unusable(Unusable::CompressionContradicted));
    }
    Ok(CacheStatus::Loaded(loaded_from_file(file, weak, origin)))
}

/// The index `file` holds of each entry of an archive, beside what its stream
/// is stored in, in the source `live` identifies: a directory's its own file, a
/// custom archive's the places `file`'s map holds of its chunks, none of an entry
/// it has yet to walk to. `None` where one is of an entry the map does not hold
/// under that name, or one whose own file `live` states no size of.
fn entry_indexes(
    file: &CacheFile,
    live: &SourceIdentity,
) -> Option<Vec<(Arc<EntryName>, EntryStored, CompressionIndex)>> {
    let stored = live.stored_files();
    let of = |stream: &StreamIndex| {
        let name = Arc::clone(stream.entry.as_ref()?);
        let entries = &file.index.archive.as_ref()?.entries;
        let entry = entries.get(name.place as usize).filter(|entry| entry.name == name)?;
        let stored = match &entry.file {
            Some(own) => EntryStored::File(*stored.get(&*own.stated)?),
            None => EntryStored::Chunks(Arc::clone(&entry.places)),
        };
        Some((name, stored, stream.index.clone()))
    };
    file.streams.iter().filter(|stream| stream.entry.is_some()).map(of).collect()
}

/// What a decoded cache file settles about `origin` before any source exists:
/// the compression layer recognition is handed, or the reason the file is
/// another one's — its stored size against [`pgdt_io::Origin::probe`]'s, the
/// same rule the live comparison applies ([`against_source`]). An origin that
/// cannot be probed settles [`KnownCompression::Unknown`], that failure being
/// left to the open that follows, which is where it has a sentence to say. A
/// directory's probe fails, so another's cache is refused once its `toc.dat`
/// is open, decoded whole where it is compressed.
pub(super) async fn settled_by(
    file: &CacheFile,
    origin: &Origin,
) -> std::result::Result<KnownCompression, Unusable> {
    let Ok(live) = origin.probe().await else {
        return Ok(KnownCompression::Unknown);
    };
    let stored_size = file.identity.stored_size();
    if stored_size != live.stored_size() {
        return Err(Unusable::SourceChanged {
            cached_stored_size: stored_size,
            live_stored_size: live.stored_size(),
        });
    }
    Ok(match file.compression() {
        Some(index) => KnownCompression::Compressed(index.clone()),
        None => KnownCompression::Plain,
    })
}

/// Drop each block's statistics — the `Arc` sharing them included — inside a
/// statistics scope, as their decode was attributed, its record copied ahead of
/// the scope where another holds it. `index`'s own
/// allocations are *not* freed in the scope: it is a parameter, so it outlives
/// the guard and is released once this returns, which is right, their decode
/// having been attributed to nobody.
pub(super) fn drop_attributed(mut index: DumpIndex) {
    for span in &mut index.spans {
        if let SpanBody::Data(DataBlock::Rows(block)) = &mut span.body {
            let record = Arc::make_mut(&mut block.record);
            let _attributed = StatisticsScope::enter();
            record.statistics = None;
        }
    }
}

/// Load a cache from `path` with no live source to check it against — the
/// cache-only counterpart to `load` (`docs/design/decisions.md`,
/// "The compressed source and the cache"). With no live source to compare
/// against, `weak` and `origin` are always the agreeing answer here;
/// "unverified, historical" is a
/// [`pgdt_model::DiagnosticKind::CacheOffline`] pushed by
/// [`OfflineCache::load`](super::OfflineCache::load) instead.
pub async fn load_offline(path: &Path) -> Result<CacheStatus> {
    match read_cache_file(path)? {
        Ok(file) => {
            let loaded = loaded_from_file(file, WeakIdentity::Agrees, OriginMatch::Agrees);
            Ok(CacheStatus::Loaded(loaded))
        }
        Err(status) => Ok(status),
    }
}

/// Shared by every load once a `CacheFile` has passed its header and (when
/// live) stored-size and compression checks: the index with its unpersisted
/// diagnostics recomputed, complete or not by its own coverage of the file's
/// recorded addressable length ([`LoadedCache::is_complete`]). Reads [`CacheFile::extent`] rather than
/// re-deriving one from a live source: by this point the stored sizes are
/// known equal wherever a live source exists, and `load_offline` has none.
fn loaded_from_file(file: CacheFile, weak: WeakIdentity, origin: OriginMatch) -> LoadedCache {
    let extent = file.extent;
    let mut index = file.index;
    // `DumpIndex::diagnostics` is `#[serde(skip)]`, so a loaded index arrives
    // with none, and gets what every whole map carries from the persisted
    // map, extent and compression index (`pgdt_model::diagnostic`, "Not
    // persisted"). A map of a source whose end was not known tiles up to its
    // watermark and no further.
    let tiled_to = extent.exact().unwrap_or(index.scanned_through);
    let own = file.streams.into_iter().find(|stream| stream.entry.is_none());
    let compression_index = own.map(|stream| stream.index);
    index.diagnostics = derived_diagnostics(&index, tiled_to, compression_index.as_ref());
    // Derived for the same reason the diagnostics above are: a projection of
    // the index beside it.
    let compression = compression_index.as_ref().map(CompressionShape::of);
    let envelope = CacheEnvelope {
        // Only a file whose header states this build's version is decoded.
        format_version: CACHE_FORMAT_VERSION,
        container_kind: file.container_kind,
        identity: file.identity,
        calendar_end: file.calendar_end,
    };
    LoadedCache { index, weak, origin, extent, compression, compression_index, envelope }
}

/// `index`, a whole map of `source` no cache holds, as a cache of it saved now
/// would be loaded.
pub(super) async fn as_loaded(source: &OwnedSource, index: DumpIndex) -> Result<LoadedCache> {
    let file = CacheFile {
        container_kind: ContainerKind::of(&index),
        streams: StreamIndex::of_dump(source.dump(), &index),
        identity: SourceIdentity::observe(source.dump()).await?,
        extent: source.extent().await?,
        calendar_end: calendar_end(),
        index,
    };
    Ok(loaded_from_file(file, WeakIdentity::Agrees, OriginMatch::Agrees))
}

/// What a save of `index` writes: the map, and `source`'s current stored
/// size and modification signal, its addressable length and its compression
/// index for the next open to check.
///
/// **It writes nothing, and is not the run's save**: the in-flight identity check a
/// scan makes, and the cache's lock, ride
/// [`CacheWriter::save`](super::CacheWriter::save), which is
/// what every scan entry point calls ([`SourceWatch`](super::SourceWatch)).
/// The index is encoded straight into its file (`docs/design/decisions.md`,
/// "D78"), so no encoded copy of the cache is held in memory.
pub(super) async fn head_of<'a>(
    source: &OwnedSource,
    index: &'a DumpIndex,
) -> Result<CacheFileRef<'a>> {
    Ok(CacheFileRef {
        container_kind: ContainerKind::of(index),
        identity: SourceIdentity::observe(source.dump()).await?,
        extent: stated_extent(source.extent().await?, index),
        streams: StreamIndex::of_dump(source.dump(), index),
        calendar_end: calendar_end(),
        index,
    })
}

/// **The length a save of `index` states**, `extent` being what its source says
/// now: open, at what is mapped, where the source's end was met past the last
/// span of a map that knew none — a first pass meets it by decoding, ahead of
/// the scan by a few parcels — a map holding no span to the end it is stated
/// with being a broken one to whoever loads it. An archive's map says where it
/// ends itself (`docs/design/decisions.md`, "D315").
fn stated_extent(extent: Extent, index: &DumpIndex) -> Extent {
    let mapped = index.spans.last().map(|last| last.end);
    let unmapped = extent.exact().zip(mapped).is_some_and(|(end, mapped)| mapped < end);
    match unmapped && index.archive.is_none() {
        true => Extent::Open { at_least: index.scanned_through },
        false => extent,
    }
}

/// Whether `cache`'s map is a finished parse's: it lists every block of its
/// file, and each has been read — so an archive's, whose listing is whole from
/// its open, only once every entry has.
pub(super) fn is_finished(cache: &CacheFileRef<'_>) -> bool {
    cache.index.is_whole(cache.extent.exact()) && cache.index.unread().next().is_none()
}

/// Write a cache of `index` at `path`, in place of any there, as a run over
/// `source` would leave it: with no lock and no watch, so a test's alone.
#[cfg(any(test, feature = "test-support"))]
pub async fn save(path: &Path, source: &OwnedSource, index: &DumpIndex) -> Result<()> {
    let mut cache = head_of(source, index).await?;
    let finished = is_finished(&cache);
    super::file::write_cache_file(path, &mut cache, finished)
}
