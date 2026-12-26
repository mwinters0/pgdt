//! A source opened through its cache ([`CacheMode::open`]): the cache read
//! once, the source opened on what it settles, the watch taken, and the cache
//! judged against the live source — and what that hands back ([`Opened`],
//! [`Held`]). A source already in hand is opened the same way, short of the
//! step that builds it ([`CacheMode::open_source`]).

use std::path::{Path, PathBuf};

use super::file::{CacheFile, CacheStatus, LoadedCache};
use super::identity::SourceWatch;
use super::mode::CacheMode;
use super::store::{against_source, as_loaded, drop_attributed, settled_by};
use super::writer::CacheWriter;
use crate::archive;
use crate::block_source::announce_entry_charge;
use pgdt_core::{ArchiveRefusal, Error, Result, Unusable};
use pgdt_io::{KnownCompression, OpenedDump, Origin, OwnedSource, Recognized, WindowStore};
use pgdt_model::DumpIndex;

/// A source opened through its cache: the source, the watch its run keeps on
/// it, what the cache held, and the writer its saves go through — every step of
/// the open protocol taken, in its order, by [`CacheMode::open`] or
/// [`CacheMode::open_source`]. The mapping pass and `crate::preamble_only`
/// take one whole, so the cache they build forward from is the one the open
/// decoded and judged, and the cache they save to is the one it read.
///
/// **Only an open builds one**: its fields are readable, but it is
/// `#[non_exhaustive]`, so no crate above assembles one from the parts of
/// different opens, and a destructuring names `..`.
#[non_exhaustive]
pub struct Opened {
    /// The source, ready to read: built, where [`CacheMode::open`] loaded a
    /// cache, from the compression layer it settled, so an `.xz` file whose
    /// seek table the cache holds is not walked again
    /// (`docs/design/decisions.md`, "D18"); opened claiming nothing where it
    /// did not, and built by the caller under [`CacheMode::open_source`].
    /// **Paired with what the dump's readers hold**, which every plain and
    /// archive source of it is built over, an archive's entries' as its
    /// blocks are read ([`block_source`](crate::internal::block_source);
    /// `docs/design/decisions.md`, "D327"), and every run registers with.
    pub source: OwnedSource,
    /// The baseline every later check of the source compares against, taken
    /// before the cache was judged against it.
    pub watch: SourceWatch,
    /// What the cache held.
    pub cache: Held,
    /// **The whole map the source itself states**, where it is an archive and
    /// the cache handed over no map: built at the open from its table of
    /// contents, every block listed and none read
    /// (`docs/design/decisions.md`, "D303"), as a cache saved now would be
    /// loaded. `None` for a plain dump, whose map only a scan builds, and for
    /// an archive under a compression of the whole file, whose map that scan
    /// meets (`docs/design/decisions.md`, "D316").
    pub contents: Option<LoadedCache>,
    /// What a pass saves through: the path the open read, and who may write
    /// there. Made before the cache was read, so a cache another run wrote
    /// since is never saved over.
    pub writer: CacheWriter,
}

/// What an open found at the mode's path, short of a refusal.
///
/// **An unusable cache is no outcome here**: it is the open's refusal, the
/// one a scan entry point makes (`CacheMode::refusal`), unless the mode may
/// replace it, which is [`Held::Replacing`].
// One value a run, moved once or twice and never stored in bulk, so boxing
// the loaded cache would buy an allocation and save nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    /// A cache this build reads, judged on its identity: complete or not
    /// ([`LoadedCache::is_complete`]), carrying the advisory diagnostics its
    /// weak signals earned.
    Loaded(LoadedCache),
    /// Nothing at the path, or what no save has finished into, which every scan
    /// starts cold on unasked.
    Missing,
    /// The mode is disabled: no path was consulted, and whatever sits where
    /// the cache would otherwise be is untouched. A statement about the
    /// caller (`docs/design/decisions.md`, "D22").
    Disabled,
    /// A cache this mode cannot use and may replace, and why: a scan starts
    /// cold over it and writes over it at its first window or save. Nothing the
    /// cache recorded reaches the source but the files of a directory archive it
    /// maps, named to [`CacheMode::open_source`]'s before the cache is judged:
    /// [`CacheMode::open`] opens it claiming nothing.
    Replacing(Unusable),
}

impl Held {
    /// **The map a pass over what was opened builds forward from**: the
    /// cache's, or the one the source's `contents` state, or none — over a
    /// cache the mode may replace as over a missing one, the first write
    /// going over it (`docs/design/decisions.md`, "D20").
    pub fn into_map(self, contents: Option<LoadedCache>) -> DumpIndex {
        match self {
            Self::Loaded(loaded) => loaded.index,
            Self::Disabled | Self::Missing | Self::Replacing(_) => {
                contents.map(|contents| contents.index).unwrap_or_default()
            }
        }
    }
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Opened")
            .field("watch", &self.watch)
            .field("cache", &self.cache)
            .field("contents", &self.contents)
            .field("writer", &self.writer)
            .finish_non_exhaustive()
    }
}

impl CacheMode {
    /// Open `origin` through the cache this mode names, **decoding the cache
    /// once**.
    ///
    /// The steps, in their order, the cache's lock taken ahead of them where
    /// the mode claims it ([`CacheMode::with_claim_at_open`]), which refuses:
    ///
    /// 1. **What the cache settles before a source exists**: its compression
    ///    layer, or its refusal — a cache this build cannot read, or one whose
    ///    stored size the origin's probe contradicts — so an `.xz` file never
    ///    walks its stream footers to reach a refusal the cache alone settles.
    /// 2. **The source, opened on that layer**, a contradiction between the
    ///    two refused as [`Unusable::CompressionContradicted`]
    ///    (`docs/design/decisions.md`, "D18"), and a window the cache holds
    ///    damaged, read as the open resumes a first pass on it, as
    ///    [`Unusable::Unreadable`] (`docs/design/decisions.md`, "D114").
    /// 3. **The watch** ([`SourceWatch::open`]), taken before the cache is
    ///    believed, so a source that changes from here on is caught. A source
    ///    nothing can check during a run opens all the same, and is refused
    ///    where a read of it begins ([`SourceWatch::require_checkable`]).
    /// 4. **The cache judged against the live source**: the stored size and
    ///    the compression layer again, which refuse, then the weak signals,
    ///    which refuse only where the mode binds them and otherwise warn
    ///    (`docs/design/decisions.md`, "D21").
    ///
    /// 5. **An archive's map**, read off its table of contents where the cache
    ///    handed over none ([`Opened::contents`]), one not read refused
    ///    ([`Error::ArchiveRefused`]; `docs/design/decisions.md`, "D303").
    ///
    /// **Every refusal is the one every open makes**: an unusable cache's is
    /// `CacheMode::refusal`'s and a bound weak signal's `CacheMode::judged`'s,
    /// and a mode that may replace the cache
    /// opens the source claiming nothing and answers [`Held::Replacing`]
    /// instead (`docs/design/decisions.md`, "D20").
    ///
    /// **A first pass the open builds keeps its windows** in the enabled
    /// cache's own file, or where this run may not write that, in one with no
    /// name in its directory, or else the OS temp directory
    /// (`docs/design/decisions.md`, "D115").
    ///
    /// **A directory archive's files are its source's once something names
    /// them**: the cache's map ahead of the watch, or with no cache its table of
    /// contents, the watch taken over `toc.dat` then widened to them
    /// (`docs/design/decisions.md`, "D310").
    pub async fn open(&self, origin: &Origin) -> Result<Opened> {
        self.open_origin(origin).await.map_err(|error| match error {
            Error::ArchiveRefused(ArchiveRefusal::ContentsAlone { .. }) => {
                let directory = origin.local_path().and_then(Path::parent).map(|parent| {
                    let here = parent.as_os_str().is_empty();
                    if here { PathBuf::from(".") } else { parent.to_path_buf() }
                });
                Error::ArchiveRefused(ArchiveRefusal::ContentsAlone { directory })
            }
            error => error,
        })
    }

    /// [`CacheMode::open`], but for naming the directory a `toc.dat` given alone
    /// lies in.
    async fn open_origin(&self, origin: &Origin) -> Result<Opened> {
        let writer = CacheWriter::opening(self)?;
        let windows = self.windows(&writer);
        let claimed = match self.path() {
            None => Claimed::Nothing(Held::Disabled),
            Some(_) => match writer.read()? {
                Ok(file) => match settled_by(&file, origin).await {
                    Ok(known) => Claimed::File(file, known),
                    Err(why) => {
                        drop_attributed(file.index);
                        Claimed::Nothing(self.replacing(why, &writer)?)
                    }
                },
                Err(CacheStatus::Unusable(why)) => Claimed::Nothing(self.replacing(why, &writer)?),
                Err(_) => Claimed::Nothing(Held::Missing),
            },
        };
        let (source, cache) = match claimed {
            Claimed::File(file, known) => {
                let why = match pgdt_io::open(origin, known, &windows).await {
                    Ok(Recognized::Source(source)) => {
                        return self.settle(origin, &windows, source, file, writer).await;
                    }
                    Ok(Recognized::Mismatch) => Unusable::CompressionContradicted,
                    // Read as the open resumes a first pass on it, so the
                    // open's own refusal, which a mode may replace.
                    Err(Error::CacheWindowDamaged { .. }) => Unusable::Unreadable,
                    Err(e) => return Err(e),
                };
                drop_attributed(file.index);
                let held = self.replacing(why, &writer)?;
                (open_claiming_nothing(origin, &windows).await?, held)
            }
            Claimed::Nothing(held) => (open_claiming_nothing(origin, &windows).await?, held),
        };
        let watch = SourceWatch::open(source.dump(), self.strict_identity()).await?;
        self.opened(source, watch, cache, writer).await
    }

    /// Steps 3 and 4 of [`CacheMode::open`]: the watch over `source`, built on
    /// the layer `file` settled, then `file` judged against it, `origin` opened
    /// again claiming nothing, a first pass keeping its windows in `windows`, where
    /// it is unusable.
    async fn settle(
        &self,
        origin: &Origin,
        windows: &WindowStore,
        source: OwnedSource,
        file: CacheFile,
        writer: CacheWriter,
    ) -> Result<Opened> {
        lay_files(source.dump(), &file.index);
        let watch = SourceWatch::open(source.dump(), self.strict_identity()).await?;
        match against_source(file, source.dump()).await? {
            CacheStatus::Loaded(loaded) => {
                self.opened(source, watch, Held::Loaded(self.judged(loaded)?), writer).await
            }
            // The file moved between the probe and the open, so the source
            // was built on a claim about another file — or the probe failed
            // and it was built on none, the cache being another file's:
            // opened again on none.
            CacheStatus::Unusable(why) => {
                let cache = self.replacing(why, &writer)?;
                let source = open_claiming_nothing(origin, windows).await?;
                let watch = SourceWatch::open(source.dump(), self.strict_identity()).await?;
                self.opened(source, watch, cache, writer).await
            }
            CacheStatus::Missing => unreachable!("a decoded file is never missing"),
        }
    }

    /// Open `source`, **already in hand**, through the cache this mode
    /// names: [`CacheMode::open`] short of building the source, for a caller
    /// that built its own — a wrapper over another, or one opened before the
    /// cache was chosen.
    ///
    /// The watch is taken first, then the cache decoded once and judged
    /// against the source — its stored size and compression layer, which
    /// refuse, then the weak signals — each refusal word for word
    /// [`CacheMode::open`]'s. **Nothing the cache records reaches `source`**,
    /// which was built before it was read, but an archive's: its entries' indexes and
    /// places, what a reader of them is charged, and the files a directory's map
    /// names. A caller holding an `.xz` file
    /// whose seek table a cache holds opens it from its [`Origin`] instead,
    /// so the stream footers are not walked again
    /// (`docs/design/decisions.md`, "D18"). **`source` comes paired with the
    /// owner of what its readers hold** ([`OwnedSource`]): an archive's
    /// entries are built over it and every run registers with it.
    /// *Rejected:* `open_source` making one, a caller's file and its entries
    /// then reading into two.
    pub async fn open_source(&self, source: OwnedSource) -> Result<Opened> {
        let writer = CacheWriter::opening(self)?;
        source.dump().keep_windows(self.windows(&writer));
        let mut watch = SourceWatch::open(source.dump(), self.strict_identity()).await?;
        let cache = match self.path() {
            None => Held::Disabled,
            Some(_) => match writer.read()? {
                Ok(file) => {
                    lay_files(source.dump(), &file.index);
                    watch.widen(source.dump()).await?;
                    match against_source(file, source.dump()).await? {
                        CacheStatus::Loaded(loaded) => Held::Loaded(self.judged(loaded)?),
                        CacheStatus::Unusable(why) => self.replacing(why, &writer)?,
                        CacheStatus::Missing => unreachable!("a decoded file is never missing"),
                    }
                }
                Err(CacheStatus::Unusable(why)) => self.replacing(why, &writer)?,
                Err(_) => Held::Missing,
            },
        };
        self.opened(source, watch, cache, writer).await
    }

    /// Where a first pass over the dump opened under this mode, or an entry of
    /// it, keeps its windows, and the share of it they may take.
    fn windows(&self, writer: &CacheWriter) -> WindowStore {
        writer.windows(self.windows_dir()).budgeted(self.checkpoint_budget().unwrap_or_default())
    }

    /// Where a file's first pass, opened under this mode, makes a file of its
    /// own for windows the cache's takes none of: the enabled cache's
    /// directory, or the OS temp directory where the cache is disabled
    /// (`docs/design/decisions.md`, "D115").
    fn windows_dir(&self) -> PathBuf {
        match self.path().map(Path::parent) {
            Some(Some(dir)) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
            Some(_) => PathBuf::from("."),
            None => std::env::temp_dir(),
        }
    }

    /// What an open hands back, under this mode: the last step of each, an
    /// archive's table of contents read where `cache` holds no map, its damage
    /// put down to the source's having changed where it did, its source
    /// told what decoding its entries holds ([`announce_entry_charge`]), and a
    /// budget stated that its checkpoints are not placed within said.
    async fn opened(
        &self,
        source: OwnedSource,
        mut watch: SourceWatch,
        cache: Held,
        writer: CacheWriter,
    ) -> Result<Opened> {
        self.warn_of_another_budget(source.dump());
        let contents = match &cache {
            Held::Loaded(_) => None,
            Held::Missing | Held::Disabled | Held::Replacing(_) => {
                let read = archive::open(&source).await;
                match watch.attribute(source.dump(), read).await? {
                    Some(index) => {
                        watch.widen(source.dump()).await?;
                        Some(as_loaded(&source, index).await?)
                    }
                    None => None,
                }
            }
        };
        let map = match (&cache, &contents) {
            (Held::Loaded(held), _) | (_, Some(held)) => Some(&held.index),
            _ => None,
        };
        if let Some(map) = map {
            announce_entry_charge(&source, map).await;
        }
        Ok(Opened { source, watch, cache, contents, writer })
    }

    /// Say where this mode states a share the checkpoints `dump` holds were not
    /// placed within, a first pass having begun an index at another: the index
    /// is used as it is, and the file's own gone on with (`docs/design/decisions.md`,
    /// "D319").
    fn warn_of_another_budget(&self, dump: &OpenedDump) {
        let Some(stated) = self.checkpoint_budget() else { return };
        let another = dump.compression_indexes().into_iter().find_map(|(entry, index)| {
            let begun = index.window_spend()?.budget;
            (begun != stated).then_some((entry, begun))
        });
        match another {
            None => {}
            Some((None, begun)) => tracing::warn!(
                %begun,
                %stated,
                "the checkpoints the cache holds were placed within another budget than the one \
                 stated, and this run goes on within theirs: remove the cache to place them again",
            ),
            Some((Some(entry), begun)) => tracing::warn!(
                %entry,
                %begun,
                %stated,
                "the checkpoints the cache holds of an entry were placed within another budget \
                 than the one stated, and this run reads it by them: remove the cache to place \
                 them again",
            ),
        }
    }

    /// `why`'s refusal, or [`Held::Replacing`] where this mode may replace
    /// the cache, `writer` then beginning another over it.
    fn replacing(&self, why: Unusable, writer: &CacheWriter) -> Result<Held> {
        match self.refusal(&why) {
            Some(refusal) => Err(refusal),
            None => {
                writer.start_cold();
                Ok(Held::Replacing(why))
            }
        }
    }
}

/// Tell `dump`, where it is a directory archive, of the files a cache's
/// `index` maps.
fn lay_files(dump: &OpenedDump, index: &DumpIndex) {
    if let Some(directory) = dump.directory() {
        archive::lay(directory, index);
    }
}

/// What the cache settled before the source was opened.
enum Claimed {
    /// A decoded cache file, and the compression layer it settles.
    File(CacheFile, KnownCompression),
    /// No cache to believe, and what the open will say of it.
    Nothing(Held),
}

/// Open `origin` with nothing claimed about its compression layer, which
/// recognition then cannot be contradicted on, a first pass keeping its windows in
/// `windows`.
async fn open_claiming_nothing(origin: &Origin, windows: &WindowStore) -> Result<OwnedSource> {
    match pgdt_io::open(origin, KnownCompression::Unknown, windows).await? {
        Recognized::Source(source) => Ok(source),
        Recognized::Mismatch => unreachable!("`Unknown` claims nothing to contradict"),
    }
}

#[cfg(test)]
mod tests;
