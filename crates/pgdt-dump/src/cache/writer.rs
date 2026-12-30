//! One writer to a cache at a time ([`CacheWriter`]): the kernel's lock on the
//! cache's file, asked for before the cache is read by a run that exists to
//! write it, before the dump is by a scan of its preamble alone, and at its
//! first write by any other, held to the run's end, and what a run does where
//! another's holds it (`docs/design/decisions.md`,
//! "D317").

use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use super::file::{
    CacheFile, CacheStatus, CacheStore, Kept, OPEN_CACHE, ReadCache, Sight, WRITE_CACHE, Written,
    names, read_cache, read_cache_at, sight, step,
};
use super::identity::SourceWatch;
use super::mode::CacheMode;
use super::store::{head_of, is_finished};
use pgdt_core::{Error, OtherWriter, Result};
use pgdt_io::{KeptWindow, OwnedSource, PlacedWindow, WindowKeeper, WindowStore};
use pgdt_model::DumpIndex;

/// What [`Error::File`] says was being done to a cache that could not be made.
const CREATE_CACHE: &str = "create the cache at";

/// **What a run saves its map through**, handed back by the open that read the
/// cache ([`Opened::writer`](super::Opened::writer)), and the one place a cache
/// is written from: its maps by this, and by a first pass reading the dump
/// meanwhile the windows it places (`CacheWriter::windows`).
///
/// **One writes at a time** (`docs/design/decisions.md`, "D317"): the kernel's
/// lock on the cache's file, held from when this writer is let write until it
/// is dropped, a kill releasing it. A second open of one cache in one process
/// is met as another process's is. A mode asking for it at its open
/// ([`CacheMode::with_claim_at_open`]) is refused there; a pass that exists to
/// write the cache asks by [`CacheWriter::require`] before it reads; and any
/// other run asks at its first window or [`save`](CacheWriter::save), one that
/// writes neither never asking.
#[derive(Debug)]
pub struct CacheWriter {
    /// `None` where the cache is disabled.
    shared: Option<Arc<Shared>>,
}

/// What a writer and the first pass keeping its windows in the cache hold
/// together, each having it alone while it writes.
#[derive(Debug)]
struct Shared {
    path: PathBuf,
    state: Mutex<State>,
}

#[derive(Debug)]
struct State {
    claim: Claim,
    /// What was at the path when the open read it.
    seen: Sight,
    /// Where the map this run builds forward from was read to, and what that
    /// is, or `None` where it builds from no cache's.
    base: Option<(Kept, Written)>,
}

/// Where a writer stands with the cache's lock.
#[derive(Debug)]
enum Claim {
    /// Not asked for yet: the file the open found at the path, if any, which
    /// it read.
    Unasked(Option<Found>),
    /// This writer's, or the filesystem takes none.
    Held(Hold),
    /// Another run's, met at a write: it holds the lock, or wrote the cache since
    /// this one read or locked it, so this one saves nothing more.
    Forgone(OtherWriter),
    /// The writer is gone, whatever still reads the dump.
    Ended,
}

/// A cache's file, open.
#[derive(Debug)]
struct Found {
    file: File,
    /// Why it is open for reading alone, where it is.
    unwritable: Option<std::io::Error>,
}

/// The cache's file, this run's to write, and the lock on it, released as this
/// drops.
#[derive(Debug)]
struct Hold {
    path: PathBuf,
    /// **What the lock is on is what the open read** ([`CacheWriter::read`])
    /// and what windows are read back from: SMB keeps every other open file
    /// from reading a locked one (RT37), this run's own included.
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
    /// Whether the filesystem took a lock.
    locked: bool,
    /// The file was made to be locked and no save has finished into it, so it
    /// goes with the lock.
    made: bool,
    /// The cache in it, from this run's first write.
    store: Option<Box<CacheStore>>,
}

impl Hold {
    /// Whether the path still names this file, rather than nothing or another
    /// put there since.
    fn is_named(&self) -> Result<bool> {
        names(&self.path, &self.file).map_err(|e| Error::file(OPEN_CACHE, &self.path, e))
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        if !self.locked {
            return;
        }
        if self.made && self.is_named().unwrap_or(false) {
            // Under the lock still, so no other writer has put a cache here.
            // The file goes first, and is not emptied, a source still reading
            // windows out of it. Best-effort: files no save finished into are
            // read as no cache, both of them or the journal alone.
            let removed = std::fs::remove_file(&self.path).is_ok();
            step(&self.path);
            if let Some(store) = self.store.as_ref().filter(|_| removed) {
                remove_journal_left(store, &self.path);
            }
        }
        // Stated rather than left to the file's closing: a source reading the
        // cache's windows holds it open as long as it lives. Where this fails,
        // the last close releases it.
        let _ = self.file.unlock();
    }
}

/// Remove `store`'s journal, its file just removed from `path`: **under the
/// lock on whatever file is there by now**, one made for it where there is none,
/// so no other run's journal is put in its place between its being told for
/// `store`'s and its removal. Where another run has that lock the journal is
/// left, to be begun over or read as no cache.
fn remove_journal_left(store: &CacheStore, path: &Path) {
    if let Ok(Asked::Held(_hold, _)) = ask(path, None, File::try_lock) {
        step(path);
        let _ = store.remove_own_head();
        step(path);
    }
}

/// What asking for a cache's lock found.
#[derive(Debug)]
enum Asked {
    /// The file is this run's to write: locked, or on a filesystem that takes
    /// no lock, which answered this.
    Held(Hold, Option<std::io::Error>),
    Taken,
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
            return Ok(CacheWriter { shared: None });
        };
        let claim = match claim_at_open.then(|| ask(path, None, File::try_lock)) {
            None => Claim::Unasked(existing(path).ok()),
            Some(Err(_)) => Claim::Unasked(None),
            Some(Ok(Asked::Held(hold, refused))) => held(hold, refused),
            Some(Ok(Asked::Taken)) => return Err(written_elsewhere(path, OtherWriter::Writing)),
        };
        let state = State { claim, seen: Sight::Nothing, base: None };
        let shared = Shared { path: path.clone(), state: Mutex::new(state) };
        Ok(CacheWriter { shared: Some(Arc::new(shared)) })
    }

    /// The path this writer saves to, or `None` where the cache is disabled.
    pub fn path(&self) -> Option<&Path> {
        self.shared.as_deref().map(|shared| &*shared.path)
    }

    /// What the cache this writer saves to holds: read through the file the
    /// lock is on, or will be asked for on, so a cache is never saved over by a
    /// run that read another. **The map this run builds forward from**, until
    /// it is told otherwise ([`CacheWriter::start_cold`]). A disabled one holds
    /// none.
    pub(super) fn read(&self) -> Result<std::result::Result<CacheFile, CacheStatus>> {
        let Some(shared) = &self.shared else { return Ok(Err(CacheStatus::Missing)) };
        let mut state = shared.state();
        let ReadCache { sight, cache } = match &state.claim {
            Claim::Unasked(Some(Found { file, .. })) | Claim::Held(Hold { file, .. }) => {
                read_cache(file, &shared.path)?
            }
            _ => read_cache_at(&shared.path)?,
        };
        state.seen = sight;
        Ok(cache.map(|(cache, kept)| {
            state.base = Some((kept, Written::all_of(&cache)));
            cache
        }))
    }

    /// The cache this writer's open read is not the one its run builds forward
    /// from: its first write begins another over it.
    pub(super) fn start_cold(&self) {
        if let Some(shared) = &self.shared {
            shared.state().base = None;
        }
    }

    /// Where a first pass reading this run's dump keeps its windows: the cache
    /// this writes, from the first of them, for as long as this run may write
    /// it, or a file with no name in `dir` (`docs/design/decisions.md`,
    /// "D115").
    pub(super) fn windows(&self, dir: PathBuf) -> WindowStore {
        let store = WindowStore::nameless_in(dir);
        match &self.shared {
            Some(shared) => store.kept_by(Arc::clone(shared) as Arc<dyn WindowKeeper>),
            None => store,
        }
    }

    /// **Hold the cache, or refuse** ([`Error::CacheWrittenElsewhere`]): what a
    /// pass whose purpose is the cache asks before it reads the dump. One
    /// written since this run's open read it is refused too, the map this run
    /// would build forward from being older than what it would replace. Nothing
    /// is asked where the cache is disabled, or the lock already held.
    pub fn require(&self) -> Result<()> {
        let Some(shared) = &self.shared else { return Ok(()) };
        let other = shared.ask_once(&mut shared.state())?;
        other.map_or(Ok(()), |other| Err(written_elsewhere(&shared.path, other)))
    }

    /// Persist `index` as a run goes: what of it is not written yet, in the
    /// journal beside the cache's file, whatever it maps.
    /// A disabled cache is a no-op — nothing is written, by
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
        source: &OwnedSource,
        index: &DumpIndex,
    ) -> Result<()> {
        self.put(watch, source, index, false).await
    }

    /// [`CacheWriter::save`], **a run's last**: where `index` is a finished
    /// parse's map, every block of the file listed and read, it goes inside the
    /// cache's file, which is then the cache's one file and has reached the
    /// disk. A map short of that is saved as any other, and so is what a run
    /// saves after this. Only whether the map is finished is asked, so a
    /// `parse` over a finished cache, with nothing to scan, writes its map again,
    /// through the journal and back inside.
    pub async fn finish(
        &self,
        watch: &SourceWatch,
        source: &OwnedSource,
        index: &DumpIndex,
    ) -> Result<()> {
        self.put(watch, source, index, true).await
    }

    async fn put(
        &self,
        watch: &SourceWatch,
        source: &OwnedSource,
        index: &DumpIndex,
        last: bool,
    ) -> Result<()> {
        // **No check where the cache is disabled**: nothing is written, so
        // there is no save for one to ride, and this run's checks are the ones
        // its readers make as they end ([`SourceWatch`]).
        let Some(shared) = &self.shared else { return Ok(()) };
        // **The check precedes the write**, so a run whose source moved
        // underneath it (`docs/design/decisions.md`, "D21") writes no partial
        // map and no statistics, and leaves the map already at the path
        // exactly as it is (`docs/design/decisions.md`, "D20").
        watch.check(source.dump()).await?;
        if !shared.may_write(&mut shared.state())? {
            return Ok(());
        }
        let mut cache = head_of(source, index).await?;
        let finished = last && is_finished(&cache);
        let mut state = shared.state();
        if !shared.may_write(&mut state)? {
            return Ok(());
        }
        let store = state.store()?;
        match finished {
            true => store.finish(&mut cache)?,
            false => store.save(&mut cache)?,
        }
        if let Claim::Held(hold) = &mut state.claim {
            hold.made = false;
        }
        Ok(())
    }
}

impl Drop for CacheWriter {
    fn drop(&mut self) {
        // Stated: a source reading the dump holds the rest for as long as it
        // lives, and places windows the cache takes none of from here on.
        if let Some(shared) = &self.shared {
            shared.state().claim = Claim::Ended;
        }
    }
}

impl WindowKeeper for Shared {
    fn keep(&self, window: &PlacedWindow<'_>) -> Result<Option<KeptWindow>> {
        let mut state = self.state();
        if matches!(state.claim, Claim::Ended) || !self.may_write(&mut state)? {
            return Ok(None);
        }
        state.store()?.keep(window).map(Some)
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether this run may write the cache, the lock asked for where it has not
    /// been: where it may not, it saves nothing from here on and says so once.
    fn may_write(&self, state: &mut State) -> Result<bool> {
        let Some(other) = self.ask_once(state)? else { return Ok(true) };
        if matches!(&state.claim, Claim::Forgone(_)) {
            return Ok(false);
        }
        state.claim = Claim::Forgone(other);
        let cache = self.path.display();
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
        Ok(false)
    }

    /// Ask for the lock unless it is held, and answer the other writer in this
    /// one's way, if any.
    ///
    /// **One held on a file the path no longer names is asked for again**, the
    /// user having removed the cache or put another there: the file it was on
    /// is written by nobody's next run.
    fn ask_once(&self, state: &mut State) -> Result<Option<OtherWriter>> {
        let found = match &mut state.claim {
            Claim::Unasked(found) => found.take(),
            Claim::Held(hold) if hold.is_named()? => return Ok(None),
            Claim::Held(hold) => {
                if let Some(store) = &hold.store {
                    store.remove_own_head()?;
                }
                state.claim = Claim::Unasked(None);
                state.base = None;
                None
            }
            Claim::Forgone(other) => return Ok(Some(*other)),
            Claim::Ended => unreachable!("no write outlives its writer"),
        };
        match ask(&self.path, found, File::try_lock)? {
            Asked::Held(hold, refused) => {
                // The file was read before it was locked, so another run may
                // have written it between.
                let now = sight(&hold.file, &self.path)?;
                if now != state.seen {
                    if now != Sight::Nothing {
                        return Ok(Some(OtherWriter::Wrote));
                    }
                    // Removed since, the file made in its place holding none.
                    state.base = None;
                }
                state.claim = held(hold, refused);
                Ok(None)
            }
            Asked::Taken => Ok(Some(OtherWriter::Writing)),
        }
    }
}

impl State {
    /// The cache this run writes, its claim held: the one its open read, written
    /// on from there, or one begun over whatever is at the path.
    fn store(&mut self) -> Result<&mut CacheStore> {
        let Claim::Held(hold) = &mut self.claim else { unreachable!("a write holds the cache") };
        let store = match hold.store.take() {
            Some(store) => store,
            None => match self.base.take() {
                Some((kept, written)) => {
                    Box::new(CacheStore::over(&hold.file, &hold.path, kept, written)?)
                }
                None => Box::new(CacheStore::begin(&hold.file, &hold.path)?),
            },
        };
        Ok(hold.store.insert(store))
    }
}

/// The refusal of a run that exists to write the cache at `path`.
fn written_elsewhere(path: &Path, other: OtherWriter) -> Error {
    Error::CacheWrittenElsewhere { path: path.to_path_buf(), other }
}

/// The claim of a run let write the cache, saying so where its filesystem
/// `refused` the lock: refusing the run would end every `parse` there.
fn held(hold: Hold, refused: Option<std::io::Error>) -> Claim {
    if let Some(cause) = refused {
        tracing::warn!(
            cache = %hold.path.display(),
            error = %cause,
            "the cache's filesystem takes no lock on it, so nothing stops two runs writing it at \
             once: run one at a time",
        );
    }
    Claim::Held(hold)
}

/// Ask for the lock on the file at `path` by `lock`, never waiting for it:
/// `found` where that is the file this run read, and an empty file made there
/// where there is none. A lock is a file's, so a cache not yet written is
/// claimed by one, which a read takes for no cache
/// ([`read_cache_file`](super::file::read_cache_file)).
///
/// **The lock is on the file the path names**: one granted on a file removed,
/// or replaced, since it was opened is nobody's, and is asked for again.
///
/// # Errors
///
/// [`Error::File`] for a file that cannot be opened, made or, its lock granted,
/// written.
fn ask(
    path: &Path,
    mut found: Option<Found>,
    lock: impl Fn(&File) -> std::result::Result<(), TryLockError>,
) -> Result<Asked> {
    loop {
        let (Found { file, unwritable }, made) = match found.take() {
            Some(found) => (found, false),
            None => opened(path)?,
        };
        let refused = match lock(&file) {
            Ok(()) => None,
            Err(TryLockError::WouldBlock) => return Ok(Asked::Taken),
            Err(TryLockError::Error(cause)) => match cause.kind() {
                ErrorKind::Interrupted => {
                    found = Some(Found { file, unwritable });
                    continue;
                }
                // What SMB answers of a lock another holds (RT37).
                ErrorKind::PermissionDenied => return Ok(Asked::Taken),
                _ => Some(cause),
            },
        };
        let opening = |cause| Error::file(OPEN_CACHE, path, cause);
        if !names(path, &file).map_err(opening)? {
            continue;
        }
        if let Some(cause) = unwritable {
            return Err(Error::file(WRITE_CACHE, path, cause));
        }
        let made = made && file.metadata().map_err(opening)?.len() == 0;
        let (path, locked) = (path.to_path_buf(), refused.is_none());
        return Ok(Asked::Held(Hold { path, file, locked, made, store: None }, refused));
    }
}

/// The file at `path` open to be locked, and whether there was none, one being
/// made.
fn opened(path: &Path) -> Result<(Found, bool)> {
    match existing(path) {
        Ok(found) => Ok((found, false)),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let mut making = OpenOptions::new();
            let made = making.read(true).write(true).create(true).truncate(false).open(path);
            made.map(|file| (Found { file, unwritable: None }, true))
                .map_err(|cause| Error::file(CREATE_CACHE, path, cause))
        }
        Err(cause) => Err(Error::file(OPEN_CACHE, path, cause)),
    }
}

/// The file at `path` open to be read and, where it may be, written, or else
/// for reading alone, which a run that writes nothing asks no more of.
fn existing(path: &Path) -> std::io::Result<Found> {
    match OpenOptions::new().read(true).write(true).open(path) {
        Ok(file) => Ok(Found { file, unwritable: None }),
        Err(e)
            if matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem) =>
        {
            Ok(Found { file: File::open(path)?, unwritable: Some(e) })
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests;
