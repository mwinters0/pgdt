//! Every identity a cache compares: what it records of the dump file it was
//! saved from ([`SourceIdentity`], reached through `internal` for the tests
//! that write a cache by hand), what that record says against a live
//! source's ([`WeakIdentity`], [`OriginMatch`]) and the warnings a load
//! carries for them, which of those signals a caller binds
//! ([`StrictIdentity`]), and the watch a run keeps on its source while it
//! reads ([`SourceWatch`]) — see the parent module's docs.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use pgdt_core::{Error, Result};
use pgdt_io::{OpenedDump, OwnedSource, internal::is_weak_tag};
use pgdt_model::Diagnostic;
use pgdt_model::internal::DiagnosticExt;

/// What the origin recorded in a cache said against the live source's — the
/// second half of what a cache load compares, beside [`WeakIdentity`]
/// (`docs/design/decisions.md`, "D87").
///
/// **Advisory by default and only two states**, where the modification signal
/// has more: an absent origin is not silence, it is the positive statement
/// that a source was not fetched from anywhere, so two of them agree and
/// [`StrictIdentity::location`] binds nothing on a local file (D87).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OriginMatch {
    /// Both were fetched from the same place, or neither was fetched at all.
    Agrees,
    /// They differ — advisory by default
    /// ([`pgdt_model::DiagnosticKind::CacheOriginChanged`]) — with
    /// each side's, `None` for a source that records none.
    Differs { cached: Option<String>, live: Option<String> },
}

impl OriginMatch {
    /// Why [`StrictIdentity::location`] is not met, or `None` where it is —
    /// the clause [`Error::StrictIdentityUnmet`] carries, naming the two
    /// origins it compared.
    pub(super) fn unmet(&self) -> Option<String> {
        let OriginMatch::Differs { cached, live } = self else { return None };
        let named = |origin: &Option<String>| match origin {
            Some(origin) => format!("`{origin}`"),
            None => "a source fetched from nowhere".to_string(),
        };
        Some(format!(
            "the cache was written for {}, and this run reads {}",
            named(cached),
            named(live)
        ))
    }
}

/// What the weak half of identity said when a cache was checked against the
/// live source it was written for (`docs/design/decisions.md`, "D21").
///
/// **States rather than a `bool`, because [`StrictIdentity::time`]
/// refuses on each but agreement.** A source that offers no modification signal at
/// all and a cache that recorded none agree on nothing: they are silent, and
/// silence is exactly what a caller asking for a guarantee is refused on. A
/// weak entity tag that agrees is the same want of a guarantee, spoken.
///
/// **Each state carries what was compared**, so the refusal built from it
/// states the evidence and not only the verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WeakIdentity {
    /// The cache's recorded modification signal is the source's.
    Agrees,
    /// The entity tags differ — both strong, the server's own statement that
    /// this is a different version of the object, which outranks whatever
    /// `Last-Modified` says (`docs/design/decisions.md`, "D21"); or either
    /// weak where neither side states a `Last-Modified`. Advisory by default,
    /// exactly as [`WeakIdentity::Differs`] is.
    TagDiffers { cached: String, live: String },
    /// They differ — advisory by default
    /// ([`pgdt_model::DiagnosticKind::CacheMtimeChanged`]) — with the
    /// time the cache recorded and the one the live source now reports.
    Differs { cached: SystemTime, live: SystemTime },
    /// A directory archive's `file`, the first whose modification time is not
    /// the one recorded, as advisory as [`WeakIdentity::Differs`]: a copied
    /// directory's are every one new (`docs/design/decisions.md`, "D310").
    FileDiffers { file: String, cached: SystemTime, live: SystemTime },
    /// One side has no modification signal, so there is nothing to compare;
    /// at least one of the two is `None`. Whatever the other side offered
    /// travels all the same, so a refusal can name which one is silent.
    Absent { cached: Option<SystemTime>, live: Option<SystemTime> },
    /// Neither side states a `Last-Modified`, and the entity tags are equal
    /// once a `W/` is set aside but at least one is weak: a weak tag promises
    /// equivalent content, not the bytes a map of offsets describes, so it
    /// confirms nothing (`SourceIdentity::weak_against`). **Silent by
    /// default, as `Absent` is** — an advisory warning reports evidence of a
    /// change, and there is none — and refused under [`StrictIdentity::time`],
    /// naming the weak tag. Both tags travel, so a source stating a strong one
    /// is not called silent.
    Unconfirmed { cached: String, live: String },
}

impl WeakIdentity {
    /// Why [`StrictIdentity::time`] is not met, or `None` where it is — the
    /// clause [`Error::StrictIdentityUnmet`] carries, naming the times it
    /// compared.
    pub(super) fn unmet(&self) -> Option<String> {
        match self {
            WeakIdentity::Agrees => None,
            WeakIdentity::TagDiffers { cached, live } => Some(format!(
                "the server's entity tag for it has changed since — the cache recorded {cached}, \
                 the source now reports {live}"
            )),
            WeakIdentity::Differs { cached, live } => Some(format!(
                "its modification time has moved since — the cache recorded {}, the source now reports {}",
                epoch_stamp(*cached),
                epoch_stamp(*live)
            )),
            WeakIdentity::FileDiffers { file, cached, live } => Some(format!(
                "the modification time of its `{file}` has moved since — the cache recorded {}, \
                 the source now reports {}",
                epoch_stamp(*cached),
                epoch_stamp(*live)
            )),
            // The fourth pairing is not a state `weak_against` builds, and it
            // falls in with `(None, None)` rather than being refuted here:
            // this clause is a message, not the place to assert an invariant.
            WeakIdentity::Absent { cached, live } => Some(match (cached, live) {
                (Some(cached), None) => format!(
                    "the source carries no modification time to compare with the {} the cache recorded",
                    epoch_stamp(*cached)
                ),
                (None, Some(live)) => format!(
                    "the cache carries no modification time to compare with the source's {}",
                    epoch_stamp(*live)
                ),
                _ => "neither it nor the source carries a modification time to compare".to_string(),
            }),
            WeakIdentity::Unconfirmed { cached, live } => {
                let which = match (is_weak_tag(cached), is_weak_tag(live)) {
                    (true, true) => format!(
                        "the cache recorded only the weak entity tag {cached} and the source reports \
                         only {live}"
                    ),
                    (true, false) => format!(
                        "the cache recorded only the weak entity tag {cached} to compare with the \
                         source's {live}"
                    ),
                    _ => format!(
                        "the source reports only the weak entity tag {live} to compare with the \
                         {cached} the cache recorded"
                    ),
                };
                Some(format!(
                    "{which}, and no modification time — a weak tag promises equivalent content, \
                     not the same bytes, so it cannot confirm the source is unchanged"
                ))
            }
        }
    }
}

/// A modification time as a refusal states it: seconds and nanoseconds since
/// the Unix epoch, rather than a calendar date: the value is what
/// `date -d @<n>` takes. A
/// time before the epoch, which no source here has offered, reads as the
/// epoch itself.
fn epoch_stamp(t: SystemTime) -> String {
    let since = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    format!("{}.{:09}", since.as_secs(), since.subsec_nanos())
}

/// What a load says about a cache's identity without refusing it: a
/// modification signal that moved, an origin that is not this run's, or both.
///
/// **Recomputed on every load and never persisted**, exactly as the coverage
/// diagnostics are (see the module docs). A caller a term it binds fails is
/// refused instead and never reaches here; one whose bound terms hold still
/// hears of those it left unbound.
pub fn advisory_identity_diagnostics(
    weak: &WeakIdentity,
    origin: &OriginMatch,
) -> impl Iterator<Item = Diagnostic> {
    let moved = match weak {
        WeakIdentity::Agrees | WeakIdentity::Absent { .. } | WeakIdentity::Unconfirmed { .. } => {
            None
        }
        WeakIdentity::Differs { .. } | WeakIdentity::FileDiffers { .. } => {
            Some(Diagnostic::cache_mtime_changed())
        }
        WeakIdentity::TagDiffers { .. } => Some(Diagnostic::cache_entity_tag_changed()),
    };
    let elsewhere = !matches!(origin, OriginMatch::Agrees);
    moved.into_iter().chain(elsewhere.then(Diagnostic::cache_origin_changed))
}

/// Which weak identity signals a caller has asked to *bind*, and whether a
/// source that changes under an in-flight read is an error.
///
/// **The default is today's stance**: the weak signals are advisory *between*
/// runs — data moves, and a dump copied or touched is a different weak
/// identity holding the same bytes — while a source that changes *during* a
/// run is an error, which is [`SourceWatch`]. What still refuses either way is
/// the stored size (`docs/design/decisions.md`, "D20"), which is not a weak
/// signal and is not selectable.
///
/// It rides on [`CacheMode`](super::CacheMode) beside the path because the library owns the
/// refusal: an embedder gets the same comparison without re-implementing it,
/// and `pgdt`'s `--strict-identity` only sets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrictIdentity {
    time: bool,
    location: bool,
    in_flight: bool,
}

impl StrictIdentity {
    /// The default: nothing weak binds between runs, and a source that
    /// changes under an in-flight read is still an error.
    pub const ADVISORY: Self = Self { time: false, location: false, in_flight: true };
    /// Nothing binds at all, the in-flight check included — `pgdt
    /// --strict-identity=none`. The only way to turn that check off, because
    /// it is not a question of whether to trust a weak signal but of whether
    /// a read whose bytes changed underneath it may be believed.
    pub const NONE: Self = Self { time: false, location: false, in_flight: false };

    /// Bind the selected terms. The in-flight check is on: it is not one of
    /// the selectors.
    pub const fn binding(time: bool, location: bool) -> Self {
        Self { time, location, in_flight: true }
    }

    /// Whether the modification signals bind — the local mtime, and remotely
    /// `Last-Modified` and the ETag. Under it, **absence is a failure**: a
    /// source that can offer no such signal cannot give the guarantee that
    /// was asked for.
    pub fn time(self) -> bool {
        self.time
    }

    /// Whether the origin a cache was written for binds
    /// ([`OriginMatch`]). A local cache records no origin, so two local runs
    /// always agree and this binds nothing there.
    pub fn location(self) -> bool {
        self.location
    }

    /// Whether a source that changes under an in-flight read aborts the run
    /// rather than merely warning ([`SourceWatch`]) — and so whether a source
    /// nothing can check during a run is refused where a read of it begins
    /// ([`SourceWatch::require_checkable`]).
    pub fn in_flight(self) -> bool {
        self.in_flight
    }
}

impl Default for StrictIdentity {
    fn default() -> Self {
        Self::ADVISORY
    }
}

/// A selection as every front end writes it — `time`, `location`, both
/// comma-separated, `advisory` or `none` — so `pgdt --strict-identity` and the
/// DataFusion provider's option read one grammar. `advisory` is
/// [`StrictIdentity::ADVISORY`] and `none` [`StrictIdentity::NONE`], and each
/// is exclusive: it says what every term is, so naming it beside another is a
/// contradiction rather than an override.
///
/// **The default has a word** because a dump's own selection replaces its
/// session's rather than adding to it: without one, a dump under a stricter
/// session loosens only to `none`, off its in-flight check. *Rejected: a word
/// only where a dump overrides a session*, which would split this grammar
/// between front ends; *`default`*, which in a per-dump value reads as the
/// session's.
impl std::str::FromStr for StrictIdentity {
    type Err = String;

    fn from_str(text: &str) -> std::result::Result<Self, String> {
        const TERMS: &str = "`time`, `location`, `advisory` and `none`";
        let mut time = false;
        let mut location = false;
        let mut whole = None;
        for term in text.split(',') {
            match term.trim() {
                "time" => time = true,
                "location" => location = true,
                word @ ("advisory" | "none") => {
                    if whole.replace(word).is_some_and(|earlier| earlier != word) {
                        return Err("`advisory` and `none` each say what every term is, so they \
                                    cannot be combined"
                            .into());
                    }
                }
                "" => return Err(format!("an empty term; write one of {TERMS}")),
                other => return Err(format!("`{other}` is not one of {TERMS}")),
            }
        }
        match (whole, time || location) {
            (Some(word), true) => {
                Err(format!("`{word}` says what every term is, so it cannot be combined with one"))
            }
            (Some("none"), false) => Ok(Self::NONE),
            (Some(_), false) => Ok(Self::ADVISORY),
            (None, _) => Ok(Self::binding(time, location)),
        }
    }
}

/// The selection as [`FromStr`](std::str::FromStr) reads it, so what a front
/// end shows back is what it would take.
impl std::fmt::Display for StrictIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match (self.in_flight, self.time, self.location) {
            (false, ..) => "none",
            (true, true, true) => "time,location",
            (true, true, false) => "time",
            (true, false, true) => "location",
            (true, false, false) => "advisory",
        })
    }
}

/// The source's identity as a run first observed it, re-read wherever asking
/// is cheap, so that bytes changing underneath a read that has already
/// returned some of them stop the run instead of producing a map or a row set
/// mixed from two versions of the file.
///
/// **It asks the opened dump, not the path** ([`OpenedDump::identity`]), which
/// for a local file is an `fstat` on the descriptor this run already reads:
/// that detects the dangerous case — the file modified in place, truncated or
/// rewritten — and ignores the harmless one, a file replaced by rename, where
/// the descriptor goes on reading the intact inode. A directory archive's files are each a `stat` by name, so one
/// `pg_dump` is still writing is met as one changing. It is deliberately *not*
/// [`pgdt_io::Origin`]'s probe, which is taken before the run and re-opens the
/// path.
///
/// **The cadence follows the cost of asking.** Locally the check rides the
/// cache save, which is already throttled (`docs/design/decisions.md`, "D62"),
/// so nothing is added to the read loop; a run that never saves — a disabled
/// cache, or a warm query answered wholly from the cache — is checked as its
/// reading ends: once, or once per sub-stream of a partitioned replay. Writing the rule as uniform would be false.
/// **A run that fails is checked before its failure is reported**
/// ([`Self::attribute`]), since that failure is often the change itself, and
/// **one that ends has its source compare the checks it still owes first**
/// ([`Self::finish`]).
#[derive(Debug)]
pub struct SourceWatch {
    baseline: SourceIdentity,
    strict: StrictIdentity,
}

impl SourceWatch {
    /// Observe `dump`'s identity as this run's baseline, before it has read
    /// anything it would have to distrust.
    /// **The dump is told whether the in-flight identity binds**, because on
    /// a provider that can have the server do the comparing the check is a
    /// precondition on every request rather than this watch's own re-read, and
    /// `--strict-identity=none` has to reach both
    /// (`docs/design/decisions.md`, "D21",
    /// [`pgdt_io::Identity::hint_in_flight_identity`]).
    ///
    /// **A source nothing can check opens all the same**: the watch is taken
    /// by whatever opens a dump, and a caller that reads nothing of it past
    /// the open — `pgdt info` — has no read for the check to protect. The
    /// refusal is [`Self::require_checkable`], where a read begins.
    pub async fn open(dump: &OpenedDump, strict: StrictIdentity) -> Result<Self> {
        dump.identity().hint_in_flight_identity(strict.in_flight());
        Ok(Self { baseline: SourceIdentity::observe(dump).await?, strict })
    }

    /// **The baseline taken again over every file of a directory archive**, once
    /// its source is told of those past `toc.dat` from that one's contents, which
    /// are the ones this watch saw only if `toc.dat` has not changed since. Of
    /// any other source, nothing. A file that grew since the map looked for it
    /// is taken as grown, its block's stored size then short; a read of it takes
    /// its end from the file.
    pub(super) async fn widen(&mut self, dump: &OpenedDump) -> Result<()> {
        let SourceIdentity::Directory { files } = &mut self.baseline else { return Ok(()) };
        files.truncate(1);
        let live = SourceIdentity::observe(dump).await?;
        if let SourceIdentity::Directory { files: now } = &live {
            files.extend_from_slice(now.get(1..).unwrap_or_default());
        }
        self.compare(&live)?;
        self.baseline = live;
        Ok(())
    }

    /// Refuse a read of `dump` that this watch's in-flight check binds and
    /// nothing can make ([`Error::SourceUncheckable`],
    /// [`pgdt_io::Identity::in_flight_unchecked`]): called where a read begins —
    /// the mapping pass and `crate::preamble_only` at their start, a query's
    /// mapping pass at its, a replay as it is planned and a provider as it is
    /// registered — before it reads a byte. Under
    /// [`StrictIdentity::NONE`] it answers `Ok`, there being no check to turn
    /// off.
    pub fn require_checkable(&self, dump: &OpenedDump) -> Result<()> {
        match dump.identity().in_flight_unchecked() {
            Some(why) if self.strict.in_flight() => Err(Error::SourceUncheckable { why }),
            _ => Ok(()),
        }
    }

    /// Re-observe `dump` and compare. A change is
    /// [`Error::SourceChangedWhileRead`] unless [`StrictIdentity::NONE`] was
    /// asked for, where it is a warning on the status channel instead.
    pub async fn check(&self, dump: &OpenedDump) -> Result<()> {
        self.compare(&SourceIdentity::observe(dump).await?)
    }

    /// [`Self::check`] of what `live` observed.
    fn compare(&self, live: &SourceIdentity) -> Result<()> {
        if *live == self.baseline {
            return Ok(());
        }
        let differences = self.baseline.differences(live);
        if self.strict.in_flight() {
            return Err(Error::SourceChangedWhileRead { differences });
        }
        tracing::warn!(differences, "source changed while it was being read");
        Ok(())
    }

    /// The run's last word before it reports success: the source compares
    /// every check its handed-out bytes still owe
    /// ([`pgdt_io::ByteRangeSource::complete_reads`]), then [`Self::check`]. A check
    /// that fails is attributed like any failure ([`Self::attribute`]), a
    /// rewritten block failing its own check being as often the change as a
    /// short read is.
    pub async fn finish(&self, source: &OwnedSource) -> Result<()> {
        let completed = source.complete_reads().await;
        self.attribute(source.dump(), completed).await?;
        self.check(source.dump()).await
    }

    /// `result`, re-checked where it failed. A read or a decode is often the
    /// first thing to meet a file changed underneath the run — a truncation
    /// as a short read, a rewrite as an `.xz` error, invalid UTF-8 or a row
    /// that does not parse — and its own error names the symptom, not the
    /// cause. So a change [`Self::check`] finds is the error instead; where it
    /// finds none, where `StrictIdentity::NONE` makes it a warning, or where
    /// the re-check itself cannot be made, the failure is reported as it was
    /// (`docs/design/decisions.md`, "D21").
    pub async fn attribute<T>(&self, dump: &OpenedDump, result: Result<T>) -> Result<T> {
        let failure = match result {
            Err(failure) if !matches!(failure, Error::SourceChangedWhileRead { .. }) => failure,
            answered => return answered,
        };
        match self.check(dump).await {
            Err(changed @ Error::SourceChangedWhileRead { .. }) => Err(changed),
            _ => Err(failure),
        }
    }
}

/// The dump file's identity as observed when a cache was last saved — see
/// the module docs.
///
/// **Opaque, not a struct** (`docs/design/decisions.md`, "D21"): each variant
/// carries whatever evidence its own kind of source has, an ETag not being a
/// `SystemTime` and a local file having no origin at all
/// (`docs/design/decisions.md`, "D87"). What the comparisons
/// below read is a *signal* — origin, modification, stored size —
/// rather than a variant, so a local file and a fetched one are compared rather
/// than refused. A directory archive is compared by its files, and no other
/// kind is one (`SourceIdentity::directory_change`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceIdentity {
    /// Backed by [`pgdt_io::Identity::stored_size`]/`modified` — a source that
    /// was not fetched from anywhere, decompressing or not.
    LocalFile {
        stored_size: u64,
        /// `(seconds, nanoseconds)` since the Unix epoch: the model's own on-disk
        /// vocabulary, `SystemTime` not being `Serialize`. `None` when the
        /// source exposed no mtime.
        mtime: Option<(u64, u32)>,
    },
    /// An object fetched from somewhere, which records two things a file does
    /// not: **where it came from**, which is what
    /// [`StrictIdentity::location`](super::StrictIdentity::location) binds, and
    /// the server's **entity tag**, which is the stronger of the two
    /// modification signals
    /// [`StrictIdentity::time`](super::StrictIdentity::time) binds.
    Remote {
        origin: String,
        etag: Option<String>,
        /// `Last-Modified`, in [`SourceIdentity::LocalFile`]'s on-disk
        /// vocabulary. `None` where the server sent none — which is what a
        /// substituted epoch is read as (`pgdt_io`'s `weak_identity`).
        last_modified: Option<(u64, u32)>,
        stored_size: u64,
    },
    /// A directory archive: `toc.dat`, then each file of a table's rows its
    /// source was told of, in the table of contents' order. No large object's
    /// file, each object being one (`docs/design/decisions.md`, "D310").
    Directory { files: Vec<FileIdentity> },
}

/// One file of a directory archive, as it was when a cache was saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileIdentity {
    /// The name looked for it under.
    stated: String,
    /// `None` where it was under none.
    found: Option<FoundIdentity>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FoundIdentity {
    /// The name it was under, the one looked for or that with a suffix.
    name: String,
    stored_size: u64,
    /// In [`SourceIdentity::LocalFile`]'s on-disk vocabulary.
    mtime: (u64, u32),
}

impl FileIdentity {
    /// Its name as a message says it.
    fn name(&self) -> &str {
        self.found.as_ref().map_or(&self.stated, |found| &found.name)
    }

    /// What `live`, the file looked for under the same name now, differs from
    /// it in that makes it another file: where it is, or its size.
    fn change(&self, live: &Self) -> Option<String> {
        let name = self.name();
        match (&self.found, &live.found) {
            (None, None) => None,
            (Some(_), None) => Some(format!("its file `{name}` is not there")),
            (None, Some(_)) => Some(format!("its file `{}` was not there, and is", live.name())),
            (Some(was), Some(now)) if was.name != now.name => {
                Some(format!("its file `{name}` is now read as `{}`", now.name))
            }
            (Some(was), Some(now)) if was.stored_size != now.stored_size => Some(format!(
                "the stored size of its file `{name}` went from {} to {} byte(s)",
                was.stored_size, now.stored_size
            )),
            (Some(_), Some(_)) => None,
        }
    }

    /// Both modification times, where `live`'s is another.
    fn moved(&self, live: &Self) -> Option<(SystemTime, SystemTime)> {
        let (was, now) = (self.found.as_ref()?.mtime, live.found.as_ref()?.mtime);
        (was != now).then(|| (time_of(was), time_of(now)))
    }
}

/// `time` as the cache writes it.
fn stamp_of(time: SystemTime) -> (u64, u32) {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    (since.as_secs(), since.subsec_nanos())
}

fn time_of((seconds, nanoseconds): (u64, u32)) -> SystemTime {
    UNIX_EPOCH + Duration::new(seconds, nanoseconds)
}

impl SourceIdentity {
    pub async fn observe(dump: &OpenedDump) -> Result<Self> {
        if let Some(directory) = dump.directory() {
            let files = directory.identified().await?.into_iter().map(|(stated, found)| {
                let found = found.map(|found| FoundIdentity {
                    name: found.name,
                    stored_size: found.stored_size,
                    mtime: stamp_of(found.modified),
                });
                FileIdentity { stated, found }
            });
            return Ok(SourceIdentity::Directory { files: files.collect() });
        }
        let identity = dump.identity();
        let stored_size = identity.stored_size().await?;
        let modified = identity.modified().await?.map(stamp_of);
        // A source that was fetched from somewhere says so; every other one
        // records no origin, which is the decision rather than a gap
        // (`pgdt_io::Identity::remote_identity`).
        Ok(match identity.remote_identity() {
            Some(remote) => SourceIdentity::Remote {
                origin: remote.origin().to_string(),
                etag: remote.etag().map(ToOwned::to_owned),
                last_modified: modified,
                stored_size,
            },
            None => SourceIdentity::LocalFile { stored_size, mtime: modified },
        })
    }

    /// Bytes as stored — the half that refuses (`docs/design/decisions.md`,
    /// "D20"); a directory archive's every file's, which each refuses by itself
    /// ([`Self::directory_change`]).
    pub(super) fn stored_size(&self) -> u64 {
        match self {
            SourceIdentity::LocalFile { stored_size, .. }
            | SourceIdentity::Remote { stored_size, .. } => *stored_size,
            SourceIdentity::Directory { files } => {
                let found = files.iter().filter_map(|file| file.found.as_ref());
                found.map(|found| found.stored_size).sum()
            }
        }
    }

    /// How many bytes each file of a directory archive is stored in, by the
    /// name looked for it under; none of any other kind of source.
    pub(super) fn stored_files(&self) -> BTreeMap<&str, u64> {
        let Self::Directory { files } = self else { return BTreeMap::new() };
        let stored = |file: &'_ FileIdentity| Some(file.found.as_ref()?.stored_size);
        files.iter().filter_map(|file| Some((&*file.stated, stored(file)?))).collect()
    }

    /// **What makes `live` another source than this, where either is a directory
    /// archive**: the first of its files that is not where it was or of its size,
    /// or the other not being one. `None` where every file is, and between two
    /// sources that are neither.
    pub(super) fn directory_change(&self, live: &Self) -> Option<String> {
        match (self, live) {
            (Self::Directory { files: was }, Self::Directory { files: now }) => {
                let changed = was.iter().zip(now).find_map(|(was, now)| was.change(now));
                // A cache's own map names the files looked for, so only one
                // whose map and identity disagree reaches the count.
                let counts = || format!("it had {} file(s) and has {}", was.len(), now.len());
                changed.or_else(|| (was.len() != now.len()).then(counts))
            }
            (Self::Directory { .. }, _) => Some("that one was a directory, and this is not".into()),
            (_, Self::Directory { .. }) => Some("this one is a directory, and that was not".into()),
            _ => None,
        }
    }

    /// The modification time this identity carries, as a `SystemTime`: the model's
    /// on-disk `(seconds, nanoseconds)` is backed out at the boundary, so
    /// what leaves this module is what the trait answered and what an
    /// embedder formats.
    pub(super) fn modified(&self) -> Option<SystemTime> {
        let stamp = match self {
            SourceIdentity::LocalFile { mtime, .. }
            | SourceIdentity::Remote { last_modified: mtime, .. } => *mtime,
            // Each file's is compared by itself.
            SourceIdentity::Directory { .. } => None,
        };
        stamp.map(time_of)
    }

    /// The server's entity tag, where this identity has one at all.
    pub(super) fn etag(&self) -> Option<&str> {
        match self {
            SourceIdentity::LocalFile { .. } | SourceIdentity::Directory { .. } => None,
            SourceIdentity::Remote { etag, .. } => etag.as_deref(),
        }
    }

    /// Where the object was fetched from, or `None` for a source that was not
    /// fetched from anywhere (D87).
    pub(super) fn origin(&self) -> Option<&str> {
        match self {
            SourceIdentity::LocalFile { .. } | SourceIdentity::Directory { .. } => None,
            SourceIdentity::Remote { origin, .. } => Some(origin),
        }
    }

    /// What the weak half of this identity says against `live`'s — the half
    /// that warns rather than refuses (see the module docs). **The answer
    /// keeps what was compared**, so a caller refusing on it states what it
    /// saw rather than only that it looked.
    ///
    /// **The strongest signal both sides carry decides it: a strong entity
    /// tag, then `Last-Modified`, then a weak tag.** A strong tag is the
    /// server's statement that these are the same bytes, so where both sides
    /// have one it settles the question and a `Last-Modified` disagreeing
    /// with it is not consulted (`docs/design/decisions.md`, "D21"). A weak
    /// one states only equivalent content (RFC 9110, §8.8.1), which is not
    /// what a map of byte offsets needs, so it cannot outrank a moved
    /// `Last-Modified` — the reason `pgdt_io`'s remote source pins no read by it either —
    /// and decides only where neither side states one. **There it can show a
    /// change and never confirm one**: opaque tags that differ, with either
    /// side's `W/` set aside, are [`WeakIdentity::TagDiffers`], and equal ones
    /// are [`WeakIdentity::Unconfirmed`] — the same reason RFC 9110, §13.1.5
    /// forbids a weak tag in `If-Range`. Rejected: comparing them weakly
    /// (§8.8.3.2) and agreeing, which answers equivalence where the map asks
    /// for bytes; exact equality, `W/` being the tag's strength and not part
    /// of it.
    ///
    /// A directory archive's is each file's modification time, the first that
    /// moved answering for them all; one not there on either side has none to
    /// move.
    pub(super) fn weak_against(&self, live: &Self) -> WeakIdentity {
        if let (Self::Directory { files: was }, Self::Directory { files: now }) = (self, live) {
            let moved = was.iter().zip(now).find_map(|(was, now)| {
                let (cached, live) = was.moved(now)?;
                Some(WeakIdentity::FileDiffers { file: was.name().to_owned(), cached, live })
            });
            return moved.unwrap_or(WeakIdentity::Agrees);
        }
        let tags = self.etag().zip(live.etag());
        if let Some((cached, live)) = tags.filter(|(c, l)| !is_weak_tag(c) && !is_weak_tag(l)) {
            return tag_against(cached, live, cached == live);
        }
        match (self.modified(), live.modified()) {
            (Some(cached), Some(live)) if cached == live => WeakIdentity::Agrees,
            (Some(cached), Some(live)) => WeakIdentity::Differs { cached, live },
            (None, None) => match tags {
                Some((cached, live)) => {
                    let opaque = |tag: &'_ str| tag.strip_prefix("W/").unwrap_or(tag).to_owned();
                    if opaque(cached) == opaque(live) {
                        WeakIdentity::Unconfirmed {
                            cached: cached.to_string(),
                            live: live.to_string(),
                        }
                    } else {
                        tag_against(cached, live, false)
                    }
                }
                None => WeakIdentity::Absent { cached: None, live: None },
            },
            (cached, live) => WeakIdentity::Absent { cached, live },
        }
    }

    /// What this identity's origin says against `live`'s — the second advisory
    /// answer, and the one
    /// [`StrictIdentity::location`](super::StrictIdentity::location) binds
    /// (`docs/design/decisions.md`, "D87").
    ///
    /// **Two sources that were both fetched from nowhere agree**, which is
    /// what makes `location` inert on a local file rather than a refusal
    /// nobody asked for (D87).
    pub(super) fn origin_against(&self, live: &Self) -> OriginMatch {
        match (self.origin(), live.origin()) {
            (cached, live) if cached == live => OriginMatch::Agrees,
            (cached, live) => OriginMatch::Differs {
                cached: cached.map(ToOwned::to_owned),
                live: live.map(ToOwned::to_owned),
            },
        }
    }

    /// How a run that started from this identity and now sees `live` says what
    /// moved —
    /// [`Error::SourceChangedWhileRead`](pgdt_core::Error::SourceChangedWhileRead)'s
    /// evidence clause. Never called where the two are equal, and empty only
    /// where they differ in a directory's stated file name alone.
    pub(super) fn differences(&self, live: &Self) -> String {
        if let Some(changed) = self.directory_change(live) {
            return changed;
        }
        if let WeakIdentity::FileDiffers { file, .. } = self.weak_against(live) {
            return format!("the modification time of its file `{file}` moved");
        }
        let mut said = Vec::new();
        let (was, now) = (self.stored_size(), live.stored_size());
        if was != now {
            said.push(format!("its stored size went from {was} to {now} byte(s)"));
        }
        if self.modified() != live.modified() {
            said.push("its modification time moved".to_string());
        }
        if self.etag() != live.etag() {
            said.push("the server's entity tag for it changed".to_string());
        }
        if !matches!(self.origin_against(live), OriginMatch::Agrees) {
            said.push("it is no longer the same origin".to_string());
        }
        said.join(" and ")
    }
}

/// A tag comparison's answer, `matched` being whichever comparison the
/// tags' strength called for ([`SourceIdentity::weak_against`]).
fn tag_against(cached: &str, live: &str, matched: bool) -> WeakIdentity {
    if matched {
        WeakIdentity::Agrees
    } else {
        WeakIdentity::TagDiffers { cached: cached.to_string(), live: live.to_string() }
    }
}
