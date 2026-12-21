//! A cache read back from its files: which holds its map, the head inside the
//! cache's file or the journal beside it, that map decoded, and each way the
//! two can fail to be one cache.

use std::fs::File;
use std::io::{BufReader, ErrorKind, Read as _};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::Arc;

use pgdt_core::{Error, Result, Unpaired, Unusable};
use pgdt_io::WindowFile;
use pgdt_model::calendar_end;

use super::journal::{Found, Replayed, Rest, decoded};
use super::layout::{CRC_LEN, HeadAt, Header, Trailer, Upon, Version, head_path, read_prefix};
use super::{CacheFile, CacheStatus, Checksummed, OPEN_CACHE, READ_CACHE, windows};

/// What was asked of a cache's files, or why they are no cache this build uses.
type Usable<T> = std::result::Result<T, Unusable>;

/// What is at a cache's path, as far as its files' openings and ends and its
/// journal's CRC-32s say: what a run compares with what it read before it
/// writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::cache) enum Sight {
    /// No cache: no file, or one no save has finished into.
    Nothing,
    /// A cache, its map being this save's, and where in its journal that ends
    /// and the CRC-32 there, where it is not inside its file.
    Cache(Version, Option<(u64, u32)>),
    Unusable(Unusable),
}

/// Where the map of one cache is.
pub(super) struct Heads {
    inside: Option<Trailer>,
    /// The journal beside the cache's file, where it comes to a later map than
    /// the head inside.
    beside: Option<Found>,
}

impl Heads {
    /// The version of the cache's map.
    fn version(&self) -> Version {
        let beside = self.beside.as_ref().and_then(Found::version);
        beside.or(self.inside.map(|trailer| trailer.version)).expect("one map")
    }
}

/// Where the map of the cache at `path` is, whose file is `file`: `Ok(None)`
/// where no save has finished.
///
/// **A pair that does not match is no cache** ([`Unusable::Unpaired`]): a file
/// whose journal is gone, a journal not naming this cache, or one beside no
/// cache at all.
///
/// **A file pgdt did not write where a journal goes is answered ahead of all
/// else** ([`Unusable::NotAHead`]): whatever else is wrong a run may be told to
/// replace, the journal with it.
///
/// The journal is looked for first: a last save writes the head inside and
/// then removes it, so a look meeting neither met no such save between.
///
/// **A cache's file another build's or damaged, a journal beside it, is
/// answered as the file alone**, its header read before the pair is compared:
/// the next run names the journal, two refusals where one would do.
fn find(file: &File, path: &Path) -> Result<Usable<Option<Heads>>> {
    let beside = match beside(path)? {
        Ok(beside) => beside,
        Err(why) => return Ok(Err(why)),
    };
    let read = |cause| Error::file(READ_CACHE, path, cause);
    let found = file.metadata().map_err(read)?;
    // A regular file alone: a device reads as empty too, and is no place for
    // a save to write one.
    if found.is_file() && found.len() == 0 {
        return no_cache(beside, path);
    }
    let header = match Header::read(file).map_err(read)? {
        Ok(header) => header,
        Err(why) => return Ok(Err(why)),
    };
    let inside = Trailer::read(file, found.len()).map_err(read)?;
    let inside = inside.filter(|trailer| trailer.version.id == header.id);
    let journal = match beside {
        None => None,
        Some(Beside { file, version: Some(version) }) if version.id == header.id => {
            Some(whole(file, version, path)?)
        }
        Some(_) => {
            return Ok(Err(Unusable::Unpaired(match inside {
                Some(_) => Unpaired::StrayMap,
                None => Unpaired::AnothersMap,
            })));
        }
    };
    Ok(match (inside, journal) {
        (None, None) => Err(match header.head {
            HeadAt::Beside => Unusable::Unpaired(Unpaired::NoMap),
            HeadAt::Inside => Unusable::Unreadable,
        }),
        (None, Some(journal)) => match (journal.base(), journal.version()) {
            // The head its frames go over is in neither file.
            ((1.., None), _) => Err(Unusable::Unreadable),
            (_, Some(_)) => Ok(Some(Heads { inside, beside: Some(journal) })),
            // A kill leaves no more than a save cut short.
            (_, None) if journal.rest == Rest::Damaged || header.head == HeadAt::Inside => {
                Err(Unusable::Unreadable)
            }
            (_, None) => Ok(None),
        },
        (Some(held), journal) => {
            let later = |journal: &Found| {
                journal.version().is_some_and(|version| version.save > held.version.save)
            };
            match journal.filter(later) {
                Some(journal) if matches!(journal.base(), (over @ 1.., None) if over != held.version.save) => {
                    Err(Unusable::Unreadable)
                }
                beside => Ok(Some(Heads { inside, beside })),
            }
        }
    })
}

/// What a path no cache is at holds, `beside` being the journal there: one no
/// save finished into holds nothing, as a run killed before its first save
/// leaves it.
fn no_cache<T>(beside: Option<Beside>, path: &Path) -> Result<Usable<Option<T>>> {
    let holds = match beside {
        None => false,
        Some(Beside { version: None, .. }) => true,
        Some(Beside { file, version: Some(version) }) => {
            let journal = whole(file, version, path)?;
            journal.version().is_some() || journal.rest == Rest::Damaged
        }
    };
    Ok(match holds {
        true => Err(Unusable::Unpaired(Unpaired::NoCache)),
        false => Ok(None),
    })
}

/// What is whole of the journal `file`, beside the cache at `path`.
fn whole(file: File, version: Version, path: &Path) -> Result<Found> {
    Found::whole(file, version).map_err(|cause| Error::file(READ_CACHE, head_path(path), cause))
}

/// A journal, its frames not read.
struct Beside {
    file: File,
    /// What its frames go over, or `None` where it names no cache of this
    /// build's ([`read_prefix`]).
    version: Option<Version>,
}

/// The journal beside the cache at `path`, if any, or the refusal of a file
/// there that is none. **An empty file is none**, as one at the cache's path is
/// no cache: it holds nothing to lose.
fn beside(path: &Path) -> Result<Usable<Option<Beside>>> {
    let at = head_path(path);
    let file = match File::open(&at) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Ok(None)),
        Err(e) => return Err(Error::file(OPEN_CACHE, &at, e)),
    };
    let read = |cause| Error::file(READ_CACHE, &at, cause);
    let found = file.metadata().map_err(read)?;
    if found.is_file() && found.len() == 0 {
        return Ok(Ok(None));
    }
    Ok(read_prefix(&file).map_err(read)?.map(|version| Some(Beside { file, version })))
}

/// What is at `path` now, whose file is `file`.
pub(in crate::cache) fn sight(file: &File, path: &Path) -> Result<Sight> {
    sight_of(&find(file, path)?, path)
}

fn sight_of(found: &Usable<Option<Heads>>, path: &Path) -> Result<Sight> {
    Ok(match found {
        Ok(None) => Sight::Nothing,
        Ok(Some(heads)) => {
            let ends = heads.beside.as_ref().map(Found::end).transpose();
            let failed = |cause| Error::file(READ_CACHE, head_path(path), cause);
            Sight::Cache(heads.version(), ends.map_err(failed)?)
        }
        Err(why) => Sight::Unusable(why.clone()),
    })
}

/// What a read of a cache found.
pub(in crate::cache) struct ReadCache {
    pub sight: Sight,
    /// The cache, and what a run writes on from it by; or an outcome that needs
    /// no live source to reach, those comparing against one being the store's
    /// (`crate::cache::store`).
    pub cache: std::result::Result<(CacheFile, Kept), CacheStatus>,
}

/// **Where a cache was read to**: what a run building forward from its map
/// writes on from ([`CacheStore::over`](super::CacheStore::over)).
#[derive(Debug)]
pub(in crate::cache) struct Kept {
    /// The cache's file, which its windows are read out of.
    pub windows: Arc<WindowFile>,
    /// The map's version.
    pub(super) version: Version,
    /// The save of the head inside its file, where there is one.
    pub(super) inside: Option<u64>,
    /// The journal, where the map is its.
    pub(super) journal: Option<KeptJournal>,
}

#[derive(Debug)]
pub(super) struct KeptJournal {
    /// The save whose head its frames go over, or 0, and whether it holds that.
    pub base: (u64, bool),
    /// Where the map's last save ends, and the CRC-32 there.
    pub end: (u64, u32),
}

/// Read and check the cache at `path`, shared by every read of one that holds
/// no file open on it: [`read_cache`].
pub fn read_cache_file(path: &Path) -> Result<std::result::Result<CacheFile, CacheStatus>> {
    Ok(read_cache_at(path)?.cache.map(|(file, _)| file))
}

/// [`read_cache_file`], and what is at the path.
pub(in crate::cache) fn read_cache_at(path: &Path) -> Result<ReadCache> {
    match File::open(path) {
        Ok(file) => read_cache(&file, path),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let found = match beside(path)? {
                Ok(beside) => no_cache(beside, path)?,
                Err(why) => Err(why),
            };
            let sight = sight_of(&found, path)?;
            let status = found.err().map_or(CacheStatus::Missing, CacheStatus::Unusable);
            Ok(ReadCache { sight, cache: Err(status) })
        }
        Err(e) => Err(Error::file(OPEN_CACHE, path, e)),
    }
}

/// The cache at `path`, whose file is `file`.
///
/// **The header is read before anything is decoded**, so another build's cache
/// is told from foreign bytes whatever its shape; the map is decoded through
/// a buffered reader, never read whole first (`docs/design/decisions.md`,
/// "D78"). A file ending before its magic ends is not a pgdt cache; one whose
/// map does not decode, or is not the bytes its CRC-32s were taken over, is
/// [`Unusable::Unreadable`], checked before the calendar is
/// (`docs/design/decisions.md`, "D20"), but for a journal's latest saves, which
/// those before them stand without (`docs/design/decisions.md`, "D318"); an I/O
/// failure reading it is still an error. **A file no save has finished into is
/// no cache yet**: one made to be locked
/// ([`CacheWriter`](crate::cache::CacheWriter)), or left by a run killed before
/// its first save, whatever windows it placed.
///
/// **A cache found damaged is looked at again until two looks agree**: no read
/// takes the writer's lock, and one finishing meanwhile writes its head over
/// where an earlier one lay.
pub(in crate::cache) fn read_cache(file: &File, path: &Path) -> Result<ReadCache> {
    let mut before = None;
    loop {
        let found = find(file, path)?;
        let sight = sight_of(&found, path)?;
        let cache = match found {
            Ok(None) => Err(CacheStatus::Missing),
            Err(why) => Err(CacheStatus::Unusable(why)),
            Ok(Some(heads)) => decode(file, path, heads)?.map_err(CacheStatus::Unusable),
        };
        let moving = matches!(
            cache,
            Err(CacheStatus::Unusable(Unusable::Unreadable | Unusable::Unpaired(_)))
        );
        if !moving || before.as_ref() == Some(&sight) {
            return Ok(ReadCache { sight, cache });
        }
        before = Some(sight);
    }
}

/// The map of `heads` decoded, its streams' windows attached to `file`.
fn decode(file: &File, path: &Path, heads: Heads) -> Result<Usable<(CacheFile, Kept)>> {
    let Heads { inside, beside } = heads;
    let read = |cause| Error::file(READ_CACHE, path, cause);
    // Past the journal's reading, which names no window ahead of its append.
    let file_len = file.metadata().map_err(read)?.len();
    let in_file = |trailer: Trailer| {
        decode_head(file, (trailer.at, trailer.len), trailer.version).map_err(read)
    };
    let (cache, journal) = match beside {
        None => (in_file(inside.expect("one map"))?, None),
        Some(mut journal) => {
            let over = match journal.base() {
                (0, _) => Some(Replayed::default()),
                (save, held) => {
                    let failed = |cause| Error::file(READ_CACHE, head_path(path), cause);
                    let head = match (held, inside) {
                        (Some(at), _) => {
                            decode_head(journal.file(), at, journal.over()).map_err(failed)?
                        }
                        (None, Some(trailer)) if trailer.version.save == save => in_file(trailer)?,
                        (None, _) => None,
                    };
                    head.map(Replayed::over)
                }
            };
            let Some(over) = over else { return Ok(Err(Unusable::Unreadable)) };
            (replay(&mut journal, file_len, over, path)?, Some(journal))
        }
    };
    let Some(cache) = cache else { return Ok(Err(Unusable::Unreadable)) };
    // Counts taken under another calendar are not this build's, and a cache
    // holding none has nothing to be wrong about.
    if cache.calendar_end != calendar_end()
        && cache.index.blocks().any(|block| block.record.census.is_some())
    {
        return Ok(Err(Unusable::CalendarChanged {
            counted_under: cache.calendar_end,
            build: calendar_end(),
        }));
    }
    if !cache.streams.iter().all(|stream| windows::fits(stream, file_len)) {
        return Ok(Err(Unusable::Unreadable));
    }
    // The locked file's own where this run holds the lock: SMB keeps every
    // other open file from reading a locked one (RT37).
    let windows = file.try_clone().map_err(|e| Error::file(OPEN_CACHE, path, e))?;
    let end = windows::end_of(&cache.streams);
    let windows = WindowFile::of_cache(windows, path.to_path_buf(), end);
    let streams =
        cache.streams.into_iter().map(|stream| windows::attach(stream, &windows)).collect();
    let held = inside.map(|trailer| trailer.version);
    let version = journal.as_ref().and_then(Found::version).or(held).expect("one map");
    let journal = match journal {
        None => None,
        Some(journal) => {
            let end = journal.end().map_err(|e| Error::file(READ_CACHE, head_path(path), e))?;
            let (over, at) = journal.base();
            Some(KeptJournal { base: (over, at.is_some()), end })
        }
    };
    let kept = Kept { windows, version, inside: held.map(|held| held.save), journal };
    Ok(Ok((CacheFile { streams, ..cache }, kept)))
}

/// The cache `journal`'s saves come to over `over`, saying so where its end is
/// damaged: a kill leaves no more than a save cut short, which is said of by
/// nothing, the scan going on from the save before.
fn replay(
    journal: &mut Found,
    file_len: u64,
    over: Replayed,
    path: &Path,
) -> Result<Option<CacheFile>> {
    let failed = |cause| Error::file(READ_CACHE, head_path(path), cause);
    let Some(replayed) = journal.replay(file_len, over).map_err(failed)? else { return Ok(None) };
    let cache = replayed.cache();
    if cache.is_some() && journal.rest == Rest::Damaged {
        tracing::warn!(
            cache = %path.display(),
            "the last of what the unfinished cache held was lost or damaged, so it is used as it \
             was before",
        );
    }
    Ok(cache)
}

/// The head `len` bytes long at `at` in `file`, whose version is `version`:
/// `None` where it does not decode whole, or its CRC-32 disagrees.
fn decode_head(
    file: &File,
    (at, len): (u64, u64),
    version: Version,
) -> std::io::Result<Option<CacheFile>> {
    let Some(encoded) = len.checked_sub(CRC_LEN) else { return Ok(None) };
    let reader = BufReader::new(Upon { file, at }.take(encoded));
    let mut hashed = Checksummed::new(reader, &version.bytes());
    let Some(cache) = decoded::<CacheFile>(&mut hashed)? else { return Ok(None) };
    let (passed, computed) = hashed.finish();
    if passed != encoded {
        return Ok(None);
    }
    let mut stated = [0; CRC_LEN as usize];
    match file.read_exact_at(&mut stated, at + encoded) {
        Ok(()) => Ok((u32::from_le_bytes(stated) == computed).then_some(cache)),
        Err(e) if e.kind() == ErrorKind::UnexpectedEof => Ok(None),
        Err(e) => Err(e),
    }
}
