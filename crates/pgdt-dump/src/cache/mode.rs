//! How a caller wants the cache handled for one operation ([`CacheMode`]),
//! the identity signals it binds among them, and the judgement and refusal
//! every open makes under it; and a cache read with no source at all
//! ([`OfflineCache`]).

use std::path::{Path, PathBuf};

use super::identity::{StrictIdentity, advisory_identity_diagnostics};
use super::store::load_offline;
use super::{CacheStatus, LoadedCache, colocated_path};
use pgdt_core::{Error, Result, Unusable};
use pgdt_io::{CheckpointBudget, Origin};
use pgdt_model::Diagnostic;
use pgdt_model::internal::DiagnosticExt;

/// How a caller wants the structure cache handled for one operation, and
/// which identity signals bind while it does. [`CacheMode::resolve`],
/// [`CacheMode::enabled`] and [`CacheMode::DISABLED`] each leave
/// [`StrictIdentity::ADVISORY`], an enabled one refusing an unusable cache and
/// asking for the cache's lock no later than its first write, and a first pass placing
/// its checkpoints within the default budget;
/// [`CacheMode::with_strict_identity`],
/// [`CacheMode::with_overwrite_unusable`],
/// [`CacheMode::with_claim_at_open`] and
/// [`CacheMode::with_checkpoint_budget`] state anything else, as a variant
/// built directly does.
/// **A caller states a disabled cache itself**: no path means one, so a
/// front end's spelling of "no cache" is its own to parse.
///
/// **Every mode has a live source to check against.** Reading a cache with no
/// source at all is [`OfflineCache`], a type no live entry point takes, so
/// the one cannot be handed where the other is wanted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheMode {
    /// Read/write the cache at this path (the colocated default, or an
    /// explicit path). `overwrite_unusable` is whether a scan starts cold
    /// over a cache it cannot use and replaces it rather than refusing
    /// ([`CacheMode::refusal`]), and `claim_at_open` whether the open takes the
    /// cache's lock before it reads the cache
    /// ([`CacheMode::with_claim_at_open`]). `checkpoint_budget` is what a first
    /// pass over a compressed dump may keep beside it
    /// ([`CacheMode::with_checkpoint_budget`]), `None` where none is stated.
    Enabled {
        path: PathBuf,
        strict: StrictIdentity,
        overwrite_unusable: bool,
        claim_at_open: bool,
        checkpoint_budget: Option<CheckpointBudget>,
    },
    /// The caller explicitly opted out: any existing file at what would
    /// otherwise be the resolved location is ignored, and a fresh scan is
    /// not persisted. **It still carries a strictness**, because a run that
    /// writes no cache is still a run that can have the file rewritten
    /// underneath it ([`SourceWatch`](super::SourceWatch)), **and a budget**,
    /// its first pass keeping its windows on disk all the same.
    Disabled { strict: StrictIdentity, checkpoint_budget: Option<CheckpointBudget> },
}

impl CacheMode {
    /// A disabled cache at the default strictness.
    pub const DISABLED: CacheMode =
        CacheMode::Disabled { strict: StrictIdentity::ADVISORY, checkpoint_budget: None };

    /// The cache at `path`, at the default strictness.
    pub fn enabled(path: impl Into<PathBuf>) -> CacheMode {
        CacheMode::Enabled {
            path: path.into(),
            strict: StrictIdentity::ADVISORY,
            overwrite_unusable: false,
            claim_at_open: false,
            checkpoint_budget: None,
        }
    }

    /// The cache at `cache_path`, or where none is given the default for the
    /// source it is for.
    ///
    /// **The default is the name of the dump plus `.pgdt`, and only where
    /// it sits differs.** A local dump's cache sits *beside* it, so the
    /// pairing is the filesystem's. An object fetched over a network has no
    /// beside, so its cache is named after the URL's last path segment and
    /// sits in the working directory — predictable by reading the URL, where
    /// a hashed name would not be
    /// (`docs/design/decisions.md`, "D87").
    ///
    /// *Consequence, stated rather than defended away:* two same-named dumps
    /// of equal stored size from different hosts, read in one working
    /// directory, read each other's map. The default path is what makes that
    /// reachable; the origin the cache records is what makes it visible
    /// ([`OriginMatch`](crate::cache::OriginMatch)).
    pub fn resolve(origin: &Origin, cache_path: Option<&Path>) -> CacheMode {
        match cache_path {
            Some(p) => CacheMode::enabled(p),
            // A remote origin always names an object: a URL that names none is
            // refused when the origin is built, so there is no third case.
            None => CacheMode::enabled(colocated_path(
                origin.local_path().unwrap_or(Path::new(origin.remote_name().unwrap_or_default())),
            )),
        }
    }

    /// State which identity signals bind.
    pub fn with_strict_identity(mut self, stated: StrictIdentity) -> CacheMode {
        match &mut self {
            CacheMode::Enabled { strict, .. } | CacheMode::Disabled { strict, .. } => {
                *strict = stated;
            }
        }
        self
    }

    /// State whether a scan may start cold over a cache it cannot use and
    /// replace it — `pgdt --overwrite-unusable-cache`, for a source whose file
    /// is replaced under a stable name. A file pgdt did not write is
    /// refused all the same ([`Unusable::overwritable`]). Only
    /// [`CacheMode::Enabled`] has a cache to replace; a disabled mode is
    /// returned unchanged.
    pub fn with_overwrite_unusable(mut self, stated: bool) -> CacheMode {
        if let CacheMode::Enabled { overwrite_unusable, .. } = &mut self {
            *overwrite_unusable = stated;
        }
        self
    }

    /// State whether the open takes the cache's lock before it reads the
    /// cache, refusing where another run holds it
    /// ([`Error::CacheWrittenElsewhere`]): `pgdt parse`'s, a run that exists to
    /// write the cache and would find out only once the open was paid for. Any
    /// run may go without, its pass or its first save asking
    /// ([`CacheWriter`](super::CacheWriter); `docs/design/decisions.md`,
    /// "D317"). A disabled mode is returned unchanged.
    pub fn with_claim_at_open(mut self, stated: bool) -> CacheMode {
        if let CacheMode::Enabled { claim_at_open, .. } = &mut self {
            *claim_at_open = stated;
        }
        self
    }

    /// State what share of a compressed dump's bytes a first pass over it may
    /// keep beside it in its checkpoints' windows, `None` the default
    /// ([`CheckpointBudget::DEFAULT`]): `pgdt --checkpoint-budget`. **A cache
    /// whose index a first pass began is read, and resumed, within the share it
    /// was begun within**, the open warning where another is stated here
    /// (`docs/design/decisions.md`, "D319").
    pub fn with_checkpoint_budget(mut self, stated: Option<CheckpointBudget>) -> CacheMode {
        match &mut self {
            CacheMode::Enabled { checkpoint_budget, .. }
            | CacheMode::Disabled { checkpoint_budget, .. } => *checkpoint_budget = stated,
        }
        self
    }

    /// The share this mode states, if it states one.
    pub fn checkpoint_budget(&self) -> Option<CheckpointBudget> {
        match self {
            CacheMode::Enabled { checkpoint_budget, .. }
            | CacheMode::Disabled { checkpoint_budget, .. } => *checkpoint_budget,
        }
    }

    /// Which identity signals this mode binds.
    pub fn strict_identity(&self) -> StrictIdentity {
        match self {
            CacheMode::Enabled { strict, .. } | CacheMode::Disabled { strict, .. } => *strict,
        }
    }

    /// The path this mode reads and writes, or `None` where it is disabled.
    pub fn path(&self) -> Option<&Path> {
        match self {
            CacheMode::Enabled { path, .. } => Some(path),
            CacheMode::Disabled { .. } => None,
        }
    }

    /// A loaded cache judged on its weak identity: refused where this mode
    /// binds a signal it fails, and otherwise carrying
    /// [`advisory_identity_diagnostics`] on its index — reported rather than
    /// acted on, too weak to invalidate, and recomputed on every load (see the
    /// module docs). **The one judgement every load with a live source
    /// makes**, so one selection means one thing on every command
    /// (`docs/design/decisions.md`, "D21").
    ///
    /// Only [`CacheMode::Enabled`] can refuse: [`CacheMode::Disabled`] loads
    /// no cache to compare.
    pub(super) fn judged(&self, mut loaded: LoadedCache) -> Result<LoadedCache> {
        if let CacheMode::Enabled { path, strict, .. } = self {
            // One selector at a time, in the order they are written: a run
            // that bound both and fails both is told about the modification
            // signal first, there being no second sentence to print after a
            // refusal.
            let unmet = [
                strict.time().then(|| ("time", loaded.weak.unmet())),
                strict.location().then(|| ("location", loaded.origin.unmet())),
            ];
            if let Some(refusal) = unmet.into_iter().flatten().find_map(|(term, unmet)| {
                unmet.map(|unmet| Error::StrictIdentityUnmet { path: path.clone(), term, unmet })
            }) {
                return Err(refusal);
            }
        }
        loaded
            .index
            .diagnostics
            .extend(advisory_identity_diagnostics(&loaded.weak, &loaded.origin));
        Ok(loaded)
    }

    /// What a scan entry point does about a cache it cannot use: the refusal,
    /// or `None` where this mode may start cold and replace it at its first
    /// write (`docs/design/decisions.md`, "D20"). The one decision every open
    /// makes ([`CacheMode::open`], [`CacheMode::open_source`]), whichever
    /// step finds the cache unusable — the claim, recognition refusing it, or
    /// the live source — so a refusal is word for word the same wherever it
    /// is made. The path lives here rather than on [`Unusable`] because
    /// [`CacheMode::Disabled`] has none.
    ///
    /// Only [`CacheMode::Enabled`] finds a cache to refuse; a disabled mode
    /// reads none, so it starts cold over whatever is there, as it always
    /// does.
    pub fn refusal(&self, unusable: &Unusable) -> Option<Error> {
        match self {
            CacheMode::Enabled { overwrite_unusable: true, .. } if unusable.overwritable() => None,
            CacheMode::Enabled { path, .. } => {
                Some(Error::CacheUnusable { path: path.clone(), unusable: unusable.clone() })
            }
            CacheMode::Disabled { .. } => None,
        }
    }

    /// The path this mode resolves to, or `Error::CacheDisabled` if the
    /// caller disabled the cache but `operation` requires one — so a
    /// disabled cache is rejected up front rather than discovered when a
    /// write silently no-ops.
    pub fn require_enabled(&self, operation: &'static str) -> Result<&Path> {
        match self {
            CacheMode::Enabled { path, .. } => Ok(path),
            CacheMode::Disabled { .. } => Err(Error::CacheDisabled { operation }),
        }
    }
}

/// A cache read with **no live dump source at all** — answered strictly from
/// the file at its path (`docs/design/decisions.md`,
/// "The compressed source and the cache"), as `pgdt info` with no `--source`
/// does. Its own type rather than a [`CacheMode`], since every entry point
/// that takes a mode reads a live source; it carries no strictness, there
/// being nothing to compare against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineCache {
    path: PathBuf,
}

impl OfflineCache {
    /// The cache at `path`.
    pub fn new(path: impl Into<PathBuf>) -> OfflineCache {
        OfflineCache { path: path.into() }
    }

    /// The path this cache is read from.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load the cache. A loaded one is answered whole, complete or not —
    /// with no scan to fall back on a caller needs the coverage — and gets a
    /// [`pgdt_model::DiagnosticKind::CacheOffline`] pushed onto it
    /// unconditionally: unverified, historical. A hard I/O error reading the
    /// path propagates; what the file *holds* is answered as a status.
    pub async fn load(&self) -> Result<CacheStatus> {
        let mut status = load_offline(&self.path).await?;
        if let CacheStatus::Loaded(loaded) = &mut status {
            loaded.index.diagnostics.push(Diagnostic::cache_offline());
        }
        Ok(status)
    }
}
