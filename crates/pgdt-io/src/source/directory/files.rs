//! **The files of a directory archive**, each found as `pg_restore` finds it
//! (`docs/design/postgres-invariants.md`, I118) and described, and what its map
//! says of them, told from above (`docs/design/decisions.md`, "D309").

use std::io::{BufRead, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use pgdt_core::{ArchiveRefusal, Error, Result};

use crate::source::compressed::EntryCodec;

/// The file a directory archive's table of contents is in, and every other's
/// name is.
pub const CONTENTS_FILE: &str = "toc.dat";

/// The suffixes a file may be found under, in the order `pg_restore` tries
/// them, and how one so named is compressed (I118).
const SUFFIXES: [(&str, Option<EntryCodec>); 4] = [
    ("", None),
    (".gz", Some(EntryCodec::Gzip)),
    (".lz4", Some(EntryCodec::Lz4)),
    (".zst", Some(EntryCodec::Zstd)),
];

/// What [`Error::File`] says was being done to a file whose `stat` failed.
const LOOK_FOR: &str = "look for the archive's file at";

/// One file of a directory archive, as a look for it found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundFile {
    /// The name it is under, the one looked for or that with a suffix.
    pub name: String,
    /// How that suffix says it is compressed, a gzip one being a member of its
    /// own and no zlib stream (I116).
    pub codec: Option<EntryCodec>,
    pub stored_size: u64,
    pub modified: SystemTime,
}

/// The directory an archive's files lie in, and what its map says of those past
/// `toc.dat` once the table of contents is read above this crate
/// ([`Self::lay`]).
#[derive(Debug)]
pub struct DirectoryFiles {
    path: Arc<Path>,
    laid: Mutex<Laid>,
}

/// What a [`DirectoryFiles`] was told.
#[derive(Debug, Default)]
struct Laid {
    /// How many bytes the files take end to end, `None` before it is told.
    extent: Option<u64>,
    /// The names looked for of the files its identity holds.
    watched: Vec<String>,
}

impl DirectoryFiles {
    /// The directory at `path`, nothing in it looked for.
    pub(super) fn in_directory(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into().into(), laid: Mutex::default() }
    }

    /// `toc.dat`'s path, refused where there is none or a compressed one.
    pub(super) fn contents(&self) -> Result<PathBuf> {
        let found = look_for(&self.path, CONTENTS_FILE)?;
        let found = found.ok_or(Error::ArchiveRefused(ArchiveRefusal::NoContents))?;
        match found.codec {
            None => Ok(self.path.join(found.name)),
            Some(_) => Err(Error::ArchiveRefused(ArchiveRefusal::ContentsCompressed(found.name))),
        }
    }

    /// **The file each of `names` is in**, as `pg_restore` finds it: under the
    /// name itself, else that with `.gz`, `.lz4` or `.zst` after it, the first
    /// there is, or `None`. One not a regular file is refused
    /// ([`ArchiveRefusal::NotRegular`]). A `stat` a name tried, all on one
    /// blocking thread.
    pub async fn find(&self, names: Vec<String>) -> Result<Vec<Option<FoundFile>>> {
        let path = Arc::clone(&self.path);
        tokio::task::spawn_blocking(move || {
            names.iter().map(|name| look_for(&path, name)).collect()
        })
        .await
        .map_err(Error::join)?
    }

    /// **Told how the map lays the archive's files**: `extent` bytes end to
    /// end, and `watched` the names to look for of those holding a table's
    /// rows, whose change is the source's ([`Self::identified`]).
    pub fn lay(&self, watched: Vec<String>, extent: u64) {
        *self.laid() = Laid { extent: Some(extent), watched };
    }

    /// **Every file the archive's identity holds, as it is now**: `toc.dat` and
    /// each watched ([`Self::lay`]), by the name looked for, each found again.
    pub async fn identified(&self) -> Result<Vec<(String, Option<FoundFile>)>> {
        let mut names = vec![CONTENTS_FILE.to_owned()];
        names.extend_from_slice(&self.laid().watched);
        let found = self.find(names.clone()).await?;
        Ok(names.into_iter().zip(found).collect())
    }

    /// How many bytes the files take end to end, once told.
    pub(super) fn extent(&self) -> Option<u64> {
        self.laid().extent
    }

    /// The directory the files are in.
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// **The first large object the listing `listing` names whose file is not
    /// there**, of the entry `dump_id`, or `None` where each is: each line
    /// `<oid> <name>`, as `pg_restore` reads one (I117), the file found as
    /// [`Self::find`] finds one and none opened. A line not so, or naming a
    /// path, is refused. Read a line at a time on one blocking thread, a
    /// `stat` a name tried.
    pub async fn object_missing(&self, listing: String, dump_id: u32) -> Result<Option<String>> {
        let path = Arc::clone(&self.path);
        tokio::task::spawn_blocking(move || object_missing(&path, &listing, dump_id))
            .await
            .map_err(Error::join)?
    }

    fn laid(&self) -> MutexGuard<'_, Laid> {
        self.laid.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What [`Error::File`] says was being done to a listing that did not read.
const READ_LISTING: &str = "read the large objects' listing at";

/// [`DirectoryFiles::object_missing`], on the calling thread.
fn object_missing(directory: &Path, listing: &str, dump_id: u32) -> Result<Option<String>> {
    let path = directory.join(listing);
    let file = std::fs::File::open(&path).map_err(|e| Error::file(READ_LISTING, &path, e))?;
    let mut lines = std::io::BufReader::new(file);
    let (mut line, mut offset) = (Vec::new(), 0);
    loop {
        line.clear();
        let read =
            lines.read_until(b'\n', &mut line).map_err(|e| Error::file(READ_LISTING, &path, e))?;
        if read == 0 {
            return Ok(None);
        }
        let name = object_file(&line).ok_or_else(|| {
            let found = format!("the line {:?}", String::from_utf8_lossy(&line));
            Error::ArchiveRefused(ArchiveRefusal::EntryDamaged { dump_id, offset, found })
        })?;
        if name.contains('/') {
            let name = name.to_owned();
            return Err(Error::ArchiveRefused(ArchiveRefusal::FileName { dump_id, name }));
        }
        if look_for(directory, name)?.is_none() {
            return Ok(Some(name.to_owned()));
        }
        offset += read as u64;
    }
}

/// The file a listing's `line` names, `<oid> <name>` and its newline, or
/// `None` where it is not one.
fn object_file(line: &[u8]) -> Option<&str> {
    let line = std::str::from_utf8(line).ok()?;
    let (oid, name) = line.strip_suffix('\n').unwrap_or(line).split_once(' ')?;
    let valid = oid.parse::<u32>().is_ok() && !name.is_empty();
    valid.then_some(name).filter(|name| !name.contains(char::is_whitespace))
}

/// The file `name` is in within `directory`, tried under each of [`SUFFIXES`]
/// in turn. A symbolic link leading nowhere is passed over as a name not there
/// is, and one leading somewhere is refused, as `pg_restore` does.
fn look_for(directory: &Path, name: &str) -> Result<Option<FoundFile>> {
    for (suffix, codec) in SUFFIXES {
        let name = format!("{name}{suffix}");
        let path = directory.join(&name);
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(Error::file(LOOK_FOR, &path, e)),
        };
        if metadata.is_symlink() && !path.exists() {
            continue;
        }
        if !metadata.is_file() {
            return Err(Error::ArchiveRefused(ArchiveRefusal::NotRegular(name)));
        }
        let modified = metadata.modified().map_err(|e| Error::file(LOOK_FOR, &path, e))?;
        return Ok(Some(FoundFile { name, codec, stored_size: metadata.len(), modified }));
    }
    Ok(None)
}
