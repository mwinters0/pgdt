//! One writer to a cache at a time ([`CacheWriter`]): the kernel's lock on the
//! cache's file, asked for before the cache is read by a run that exists to
//! write it and at its first save by any other, kept from save to save, and
//! what a run does where another's holds it (`docs/design/decisions.md`,
//! "D317").

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Seek};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::file::{CacheFile, CacheStatus, OPEN_CACHE, Saved, read_cache, read_cache_file};
use super::identity::SourceWatch;
use super::mode::CacheMode;
use super::store::save;
use pgdt_core::{Error, OtherWriter, Result};
use pgdt_io::ByteRangeSource;
use pgdt_model::DumpIndex;

/// What [`Error::File`] says was being done to a cache that could not be made.
const CREATE_CACHE: &str = "create the cache at";

/// **What a run saves its map through**, handed back by the open that read the
/// cache ([`Opened::writer`](super::Opened::writer)), and the one place a cache
/// is written from.
///
/// **One writes at a time** (`docs/design/decisions.md`, "D317"): the kernel's
/// lock on the cache's file, held from when this writer is let write until it
/// is dropped, a kill releasing it. A second open of one cache in one process
/// is met as another process's is. A mode asking for it at its open
/// ([`CacheMode::with_claim_at_open`]) is refused there; a pass that exists to
/// write the cache asks by [`CacheWriter::require`] before it reads; and any
/// other run asks at its first [`save`](CacheWriter::save), one that saves
/// nothing never asking.
#[derive(Debug)]
pub struct CacheWriter {
    /// `None` where the cache is disabled.
    path: Option<PathBuf>,
    claim: Mutex<Claim>,
}

/// Where a writer stands with the cache's lock.
#[derive(Debug)]
enum Claim {
    /// Not asked for yet: the file the open found at the path, if any, which
    /// it read.
    Unasked(Option<File>),
    /// This writer's.
    Held(Lock),
    /// The filesystem takes none, so the cache is written without one.
    Unlocked,
    /// Another run's when this one first saved, so this one saves nothing.
    Forgone(OtherWriter),
}

/// A lock on the file `path` names, released as it drops.
#[derive(Debug)]
struct Lock {
    path: PathBuf,
    /// **What the lock is on is what the open read** ([`CacheWriter::read`]):
    /// SMB keeps every other open file from reading a locked one (RT37), this
    /// run's own included.
    ///
    /// deficiency: KD248 — another run's is kept from it too, so on a share
    /// not mounted `nobrl` a cache being written opens in no other command:
    /// its read answers `EACCES`, and the command says it cannot read the
    /// cache. Read in the kernel's source, no share being at hand to observe
    /// it on. Either remedy wants one: taking no lock there, which the
    /// filesystem's type decides, or a lock on a file beside the cache, which
    /// leaves a second (`docs/design/decisions.md`, "D317"). **(c) unowned**;
    /// promoted by a user keeping caches on such a share.
    file: File,
    /// The file is empty and was made to be locked, so it goes with the lock
    /// unless a save has replaced it.
    made: bool,
}

impl Drop for Lock {
    fn drop(&mut self) {
        if self.made {
            // Under the lock still, so no other writer has put a cache here.
            // Best-effort: an empty file left is read as no cache.
            let _ = std::fs::remove_file(&self.path);
        }
        // Stated rather than left to the file's closing: a source reading the
        // cache's windows holds it open as long as it lives. Where this fails,
        // the last close releases it.
        let _ = self.file.unlock();
    }
}

/// What asking for a cache's lock found.
#[derive(Debug)]
enum Asked {
    /// The lock, and whether it is on the file this run read.
    Locked(Lock, bool),
    Taken,
    /// The filesystem takes no lock, and what it answered.
    Refused(std::io::Error),
}

impl CacheWriter {
    /// The writer of an open under `mode`, made **before the cache is read**,
    /// which is read through it ([`CacheWriter::read`]): holding the lock where
    /// the mode claims it at its open, the refusal where another run holds it.
    ///
    /// A cache that cannot be opened or made is no refusal here, the read of it
    /// or of the source saying why better: it is asked for again before
    /// anything is written.
    pub(super) fn opening(mode: &CacheMode) -> Result<CacheWriter> {
        let CacheMode::Enabled { path, claim_at_open, .. } = mode else {
            return Ok(CacheWriter { path: None, claim: Mutex::new(Claim::Unasked(None)) });
        };
        let claim = match claim_at_open.then(|| ask(path, None, File::try_lock)) {
            None => Claim::Unasked(existing(path).ok()),
            Some(Err(_)) => Claim::Unasked(None),
            Some(Ok(Asked::Locked(lock, _))) => Claim::Held(lock),
            Some(Ok(Asked::Taken)) => return Err(written_elsewhere(path, OtherWriter::Writing)),
            Some(Ok(Asked::Refused(cause))) => unlocked(path, &cause),
        };
        Ok(CacheWriter { path: Some(path.clone()), claim: Mutex::new(claim) })
    }

    /// The path this writer saves to, or `None` where the cache is disabled.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// What the cache at `path`, this writer's, holds
    /// ([`read_cache_file`]): read through the file the lock is on, or will be
    /// asked for on, so a cache is never saved over by a run that read another.
    pub(super) fn read(&self, path: &Path) -> Result<std::result::Result<CacheFile, CacheStatus>> {
        let opening = |cause| Error::file(OPEN_CACHE, path, cause);
        let claim = self.claim.lock().expect("no holder panics");
        let (Claim::Unasked(Some(file)) | Claim::Held(Lock { file, .. })) = &*claim else {
            return read_cache_file(path);
        };
        let mut file = file.try_clone().map_err(opening)?;
        file.rewind().map_err(opening)?;
        read_cache(file, path)
    }

    /// **Hold the cache, or refuse** ([`Error::CacheWrittenElsewhere`]): what a
    /// pass whose purpose is the cache asks before it reads the dump. One
    /// written since this run's open read it is refused too, the map this run
    /// would build forward from being older than what it would replace. Nothing
    /// is asked where the cache is disabled, or the lock already held.
    pub fn require(&self) -> Result<()> {
        let Some(path) = self.path() else { return Ok(()) };
        self.ask_once(path)?.map_or(Ok(()), |other| Err(written_elsewhere(path, other)))
    }

    /// Persist `index`. A disabled cache is a no-op — nothing is written, by
    /// design — and a caller whose operation exists to populate the cache
    /// rejects a disabled mode up front with [`CacheMode::require_enabled`]
    /// instead of relying on this. `watch` is what an enabled save checks
    /// before it writes.
    ///
    /// **Where another run writes the cache, or wrote it since this one's open
    /// read it, nothing is saved**, then or by any later save of this run, and
    /// one warning says so: what the run answers rests on no save.
    pub async fn save(
        &self,
        watch: &SourceWatch,
        source: &dyn ByteRangeSource,
        index: &DumpIndex,
    ) -> Result<()> {
        // **No check where the cache is disabled**: nothing is written, so
        // there is no save for one to ride, and this run's checks are the ones
        // its readers make as they end ([`SourceWatch`]).
        let Some(path) = self.path() else { return Ok(()) };
        // **The check precedes the write**, so a run whose source moved
        // underneath it (`docs/design/decisions.md`, "D21") writes no partial
        // map and no statistics, and leaves whatever is already at `path`
        // exactly as it is (`docs/design/decisions.md`, "D20").
        watch.check(source).await?;
        if let Some(other) = self.ask_once(path)? {
            self.forgo(path, other);
            return Ok(());
        }
        let saved = save(path, source, index).await?;
        self.keep(path, saved);
        Ok(())
    }

    /// Ask for the lock unless it has been asked for, and answer the other
    /// writer in this one's way, if any.
    fn ask_once(&self, path: &Path) -> Result<Option<OtherWriter>> {
        let mut claim = self.claim.lock().expect("no holder panics");
        let found = match &mut *claim {
            Claim::Unasked(found) => found.take(),
            Claim::Held(_) | Claim::Unlocked => return Ok(None),
            Claim::Forgone(other) => return Ok(Some(*other)),
        };
        match ask(path, found, File::try_lock)? {
            // An empty file is nobody's map, whoever made it.
            Asked::Locked(lock, false) if !is_empty(&lock.file) => {
                return Ok(Some(OtherWriter::Wrote));
            }
            Asked::Locked(lock, _) => *claim = Claim::Held(lock),
            Asked::Taken => return Ok(Some(OtherWriter::Writing)),
            Asked::Refused(cause) => *claim = unlocked(path, &cause),
        }
        Ok(None)
    }

    /// Save nothing from here on, `other` being in the way, saying so once.
    fn forgo(&self, path: &Path, other: OtherWriter) {
        let mut claim = self.claim.lock().expect("no holder panics");
        if matches!(&*claim, Claim::Forgone(_)) {
            return;
        }
        *claim = Claim::Forgone(other);
        let cache = path.display();
        match other {
            OtherWriter::Writing => tracing::warn!(
                %cache,
                "another run is writing the cache, so this one saves nothing to it",
            ),
            OtherWriter::Wrote => tracing::warn!(
                %cache,
                "another run wrote the cache after this one read it, so this one saves nothing to it",
            ),
        }
    }

    /// Keep the lock over a save, which put a new file at `path`: the new
    /// one's, taken before it was put there, the old one's going with the old
    /// file only now, so no other writer finds `path` unlocked between.
    fn keep(&self, path: &Path, saved: Saved) {
        let mut claim = self.claim.lock().expect("no holder panics");
        let Claim::Held(replaced) = &mut *claim else { return };
        replaced.made = false;
        *claim = match saved.locked {
            Ok(()) => Claim::Held(Lock { path: path.to_path_buf(), file: saved.file, made: false }),
            Err(cause) => unlocked(path, &cause),
        };
    }
}

/// The refusal of a run that exists to write the cache at `path`.
fn written_elsewhere(path: &Path, other: OtherWriter) -> Error {
    Error::CacheWrittenElsewhere { path: path.to_path_buf(), other }
}

/// Go on without a lock over the cache at `path`, saying so, its filesystem
/// having answered `cause` to one: refusing would end every `parse` there.
fn unlocked(path: &Path, cause: &std::io::Error) -> Claim {
    tracing::warn!(
        cache = %path.display(),
        error = %cause,
        "the cache's filesystem takes no lock on it, so nothing stops two runs writing it at once: \
         run one at a time",
    );
    Claim::Unlocked
}

/// Ask for the lock on the file at `path` by `lock`, never waiting for it:
/// `found` where that is the file this run read, and an empty file made there
/// where there is none. A lock is a file's, so a cache not yet written is
/// claimed by one, which a read takes for no cache ([`read_cache_file`]).
///
/// **The lock is on the file the path names**: a writer's save puts a new file
/// there, so a lock granted on one replaced, or removed, since it was opened
/// is nobody's, and is asked for again.
fn ask(
    path: &Path,
    mut found: Option<File>,
    lock: impl Fn(&File) -> std::result::Result<(), TryLockError>,
) -> Result<Asked> {
    let opening = |cause| Error::file(OPEN_CACHE, path, cause);
    loop {
        let (as_found, (file, missing)) = match found.take() {
            Some(file) => (true, (file, false)),
            None => (false, opened(path)?),
        };
        match lock(&file) {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(Asked::Taken),
            Err(TryLockError::Error(cause)) => match cause.kind() {
                ErrorKind::Interrupted => {
                    found = as_found.then_some(file);
                    continue;
                }
                // What SMB answers of a lock another holds (RT37).
                ErrorKind::PermissionDenied => return Ok(Asked::Taken),
                _ => return Ok(Asked::Refused(cause)),
            },
        }
        let locked = file.metadata().map_err(opening)?;
        match std::fs::metadata(path) {
            Ok(named) if (named.dev(), named.ino()) == (locked.dev(), locked.ino()) => {
                let made = missing && locked.len() == 0;
                let lock = Lock { path: path.to_path_buf(), file, made };
                return Ok(Asked::Locked(lock, as_found));
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(opening(e)),
        }
    }
}

/// The file at `path` open to be locked, and whether there was none, one being
/// made.
fn opened(path: &Path) -> Result<(File, bool)> {
    match existing(path) {
        Ok(file) => Ok((file, false)),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let mut making = OpenOptions::new();
            let made = making.read(true).write(true).create(true).truncate(false).open(path);
            made.map(|file| (file, true)).map_err(|cause| Error::file(CREATE_CACHE, path, cause))
        }
        Err(cause) => Err(Error::file(OPEN_CACHE, path, cause)),
    }
}

/// The file at `path` open to be read and locked: for writing where it may be,
/// which NFS asks of an exclusive lock (RT37), though nothing is written
/// through it, and otherwise for reading alone, a save replacing a file it may
/// not write.
fn existing(path: &Path) -> std::io::Result<File> {
    match OpenOptions::new().read(true).write(true).open(path) {
        Err(e)
            if matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem) =>
        {
            File::open(path)
        }
        file => file,
    }
}

/// Whether `file` holds nothing, as one made to be locked does.
fn is_empty(file: &File) -> bool {
    file.metadata().is_ok_and(|file| file.len() == 0)
}

#[cfg(test)]
mod tests;
