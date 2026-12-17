//! A cache read back from its files: which head is its map, inside the
//! cache's file or beside it, that head decoded, and each way the two can fail
//! to be one cache.

use std::fs::File;
use std::io::{BufReader, ErrorKind, Read as _};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::Arc;

use bincode::error::DecodeError;

use pgdt_core::{Error, Result, Unpaired, Unusable};
use pgdt_io::WindowFile;
use pgdt_model::calendar_end;

use super::layout::{
    CRC_LEN, HeadAt, Header, PREFIX_LEN, Trailer, Version, head_path, read_prefix,
};
use super::{CacheFile, CacheStatus, Checksummed, OPEN_CACHE, READ_CACHE, windows};

/// What was asked of a cache's files, or why they are no cache this build uses.
type Usable<T> = std::result::Result<T, Unusable>;

/// What is at a cache's path, as far as its files' openings and ends say: what
/// a run compares with what it read before it writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::cache) enum Sight {
    /// No cache: no file, or one no save has finished into.
    Nothing,
    /// A cache, its map being this head's.
    Cache(Version),
    Unusable(Unusable),
}

/// The heads of one cache.
pub(super) struct Heads {
    pub inside: Option<Trailer>,
    /// The head beside the cache's file, and its version's.
    pub beside: Option<(File, Version)>,
}

impl Heads {
    /// The version of the later head, the cache's map.
    pub(super) fn version(&self) -> Version {
        let inside = self.inside.map(|trailer| trailer.version);
        let beside = self.beside.as_ref().map(|&(_, version)| version);
        inside.into_iter().chain(beside).max_by_key(|version| version.save).expect("one head")
    }
}

/// The heads of the cache at `path`, whose file is `file`: `Ok(None)` where no
/// save has finished.
///
/// **A pair that does not match is no cache** ([`Unusable::Unpaired`]): a file
/// whose head was beside it and is gone, a head not naming this cache, or one
/// beside no cache at all.
///
/// **A file pgdt did not write where a head goes is answered ahead of all
/// else** ([`Unusable::NotAHead`]): whatever else is wrong a run may be told to
/// replace, the head's file with it.
///
/// The head beside is looked for first: a last save writes the one inside and
/// then removes it, so a look meeting neither met no such save between.
pub(super) fn find(file: &File, path: &Path) -> Result<Usable<Option<Heads>>> {
    let beside = match beside(path)? {
        Ok(beside) => beside,
        Err(why) => return Ok(Err(why)),
    };
    let read = |cause| Error::file(READ_CACHE, path, cause);
    let found = file.metadata().map_err(read)?;
    // A regular file alone: a device reads as empty too, and is no place for
    // a save to write one.
    if found.is_file() && found.len() == 0 {
        return Ok(no_cache(beside.is_some()));
    }
    let header = match Header::read(file).map_err(read)? {
        Ok(header) => header,
        Err(why) => return Ok(Err(why)),
    };
    let inside = Trailer::read(file, found.len()).map_err(read)?;
    let inside = inside.filter(|trailer| trailer.version.id == header.id);
    let stray = beside.is_some();
    let beside = beside
        .and_then(|Beside { file, version }| Some((file, version?)))
        .filter(|(_, version)| version.id == header.id);
    if stray && beside.is_none() {
        return Ok(match (&inside, header.head) {
            (Some(_), _) => Err(Unusable::Unpaired(Unpaired::StrayMap)),
            (None, HeadAt::Nowhere) => no_cache(true),
            (None, _) => Err(Unusable::Unpaired(Unpaired::AnothersMap)),
        });
    }
    Ok(match (&inside, &beside, header.head) {
        (None, None, HeadAt::Nowhere) => Ok(None),
        (None, None, HeadAt::Beside) => Err(Unusable::Unpaired(Unpaired::NoMap)),
        (None, None, HeadAt::Inside) => Err(Unusable::Unreadable),
        _ => Ok(Some(Heads { inside, beside })),
    })
}

/// What a path no cache is at holds, a head being beside it or not.
fn no_cache<T>(beside: bool) -> Usable<Option<T>> {
    match beside {
        true => Err(Unusable::Unpaired(Unpaired::NoCache)),
        false => Ok(None),
    }
}

/// A head in a file of its own.
struct Beside {
    file: File,
    /// `None` where it names no cache of this build's ([`read_prefix`]).
    version: Option<Version>,
}

/// The head in a file of its own beside the cache at `path`, if any, or the
/// refusal of a file there that is none. **An empty file is no head**, as one at
/// the cache's path is no cache: a power cut can leave a head so, and it holds
/// nothing to lose.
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
    Ok(sight_of(&find(file, path)?))
}

fn sight_of(found: &Usable<Option<Heads>>) -> Sight {
    match found {
        Ok(None) => Sight::Nothing,
        Ok(Some(heads)) => Sight::Cache(heads.version()),
        Err(why) => Sight::Unusable(why.clone()),
    }
}

/// What a read of a cache found.
pub(in crate::cache) struct ReadCache {
    pub sight: Sight,
    /// The cache, and its file, which its windows are read out of; or an
    /// outcome that needs no live source to reach, those comparing against one
    /// being the store's (`crate::cache::store`).
    pub cache: std::result::Result<(CacheFile, Arc<WindowFile>), CacheStatus>,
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
            let found = beside(path)?.and_then(|beside| no_cache(beside.is_some()));
            let sight = sight_of(&found);
            let status = found.err().map_or(CacheStatus::Missing, CacheStatus::Unusable);
            Ok(ReadCache { sight, cache: Err(status) })
        }
        Err(e) => Err(Error::file(OPEN_CACHE, path, e)),
    }
}

/// The cache at `path`, whose file is `file`.
///
/// **The header is read before anything is decoded**, so another build's cache
/// is told from foreign bytes whatever its shape; the head is decoded through
/// a buffered reader, never read whole first (`docs/design/decisions.md`,
/// "D78"). A file ending before its magic ends is not a pgdt cache; one whose
/// head does not decode, or is not the bytes its CRC-32 was taken over, is
/// [`Unusable::Unreadable`], checked before the calendar is
/// (`docs/design/decisions.md`, "D20"); an I/O failure reading it is still an
/// error. **A file no save has finished into is no cache yet**: one made to be
/// locked ([`CacheWriter`](crate::cache::CacheWriter)), or left by a run killed
/// before its first save, whatever windows it placed.
///
/// **A cache found damaged is looked at again until two looks agree**: no read
/// takes the writer's lock, and one finishing meanwhile writes its head over
/// where an earlier one lay.
pub(in crate::cache) fn read_cache(file: &File, path: &Path) -> Result<ReadCache> {
    let mut before = None;
    loop {
        let found = find(file, path)?;
        let sight = sight_of(&found);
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

/// The later of `heads` decoded, its streams' windows attached to `file`.
fn decode(file: &File, path: &Path, heads: Heads) -> Result<Usable<(CacheFile, Arc<WindowFile>)>> {
    let version = heads.version();
    let read = |cause| Error::file(READ_CACHE, path, cause);
    let file_len = file.metadata().map_err(read)?.len();
    let decoded = match (heads.inside, heads.beside) {
        (Some(trailer), _) if trailer.version == version => {
            decode_head(file, (trailer.at, trailer.len), version).map_err(read)?
        }
        (_, Some((beside, _))) => {
            let failed = |cause| Error::file(READ_CACHE, head_path(path), cause);
            let len = beside.metadata().map_err(failed)?.len().saturating_sub(PREFIX_LEN);
            decode_head(&beside, (PREFIX_LEN, len), version).map_err(failed)?
        }
        _ => unreachable!("the version is one head's"),
    };
    let Some(cache) = decoded else { return Ok(Err(Unusable::Unreadable)) };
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
    let kept = file.try_clone().map_err(|e| Error::file(OPEN_CACHE, path, e))?;
    let kept = WindowFile::of_cache(kept, path.to_path_buf(), windows::end_of(&cache.streams));
    let streams = cache.streams.into_iter().map(|stream| windows::attach(stream, &kept)).collect();
    Ok(Ok((CacheFile { streams, ..cache }, kept)))
}

/// The head `len` bytes long at `at` in `file`, whose version is `version`:
/// `None` where it does not decode whole, or its CRC-32 disagrees.
fn decode_head(
    file: &File,
    (at, len): (u64, u64),
    version: Version,
) -> std::io::Result<Option<CacheFile>> {
    let Some(encoded) = len.checked_sub(CRC_LEN) else { return Ok(None) };
    let reader = BufReader::new(From { file, at }.take(encoded));
    let mut hashed = Checksummed::new(reader, &version.bytes());
    let decoded = bincode::serde::decode_from_std_read::<CacheFile, _, _>(
        &mut hashed,
        bincode::config::standard(),
    );
    let cache = match decoded {
        Ok(cache) => cache,
        Err(DecodeError::Io { inner, .. }) if inner.kind() != ErrorKind::UnexpectedEof => {
            return Err(inner);
        }
        Err(_) => return Ok(None),
    };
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

/// `file` read from `at` on, its cursor left alone: the descriptor is shared
/// with whatever else holds the file open.
struct From<'a> {
    file: &'a File,
    at: u64,
}

impl std::io::Read for From<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.file.read_at(buf, self.at)?;
        self.at += read as u64;
        Ok(read)
    }
}
