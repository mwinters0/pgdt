//! On-disk structure cache: round-tripping, the refusal of a cache that cannot
//! be used and the opt-in replacing it (`docs/design/decisions.md`, "D20"),
//! and the source-identity check (`docs/design/decisions.md`, "D21") on top.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use futures::StreamExt;
use pgdt_core::Error;
use pgdt_dump::cache::{
    CacheMode, CacheStatus, Held, LoadedCache, OfflineCache, StrictIdentity, Unusable, WeakIdentity,
};
use pgdt_dump::{ScanOptions, cache, check_tiling, preamble_only};
use pgdt_fixtures::build_index;
use pgdt_io::{
    ByteRangeSource, CompressedFileSource, CompressionIndex, LocalFileSource, Origin, Parallelism,
};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::CACHE_FORMAT_VERSION;
use pgdt_model::DiagnosticKind;
use pgdt_model::SpanBody;
use pgdt_query::QueryOptions;

mod common;
use common::{Cold, edge_cases, sandboxed_edge_cases as sandboxed};
use pgdt_dump::ReadOptions;
use pgdt_fixtures::arranged;
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;

/// What an open of `dump` through `mode` holds, judged against a fresh
/// source over the file — what a scan builds forward from.
async fn held(mode: &CacheMode, dump: &Path) -> pgdt_core::Result<Held> {
    let local_file = LocalFileSource::open(dump).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    Ok(mode.open_source(source, &holdings).await?.cache)
}

#[test]
fn colocated_path_appends_the_cache_suffix() {
    assert_eq!(
        cache::colocated_path(Path::new("/a/b/dump.sql")),
        PathBuf::from("/a/b/dump.sql.pgdt")
    );
}

/// The unusable outcomes are told apart, not collapsed: each is a different
/// sentence `pgdt info` has to print (`docs/design/decisions.md`, "D22"), and
/// two of them, the files pgdt did not write, are never overwritten. `SourceChanged` and
/// `CompressionContradicted` have their own tests below, since producing
/// either needs a second file.
#[tokio::test]
async fn an_unusable_cache_says_which_kind_of_unusable_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let source = LocalFileSource::open(edge_cases()).unwrap();

    let missing = dir.path().join("nonexistent.pgdt");
    assert_eq!(pgdt_dump::internal::load(&missing, &source).await.unwrap(), CacheStatus::Missing);

    let foreign = dir.path().join("garbage.pgdt");
    std::fs::write(&foreign, b"not a cache file").unwrap();
    assert_eq!(
        pgdt_dump::internal::load(&foreign, &source).await.unwrap(),
        CacheStatus::Unusable(Unusable::NotACache)
    );
    assert!(!Unusable::NotACache.overwritable());

    let index = build_index(&source, &ScanOptions::default()).await.unwrap();
    let damaged = dir.path().join("damaged.pgdt");
    pgdt_dump::internal::save(&damaged, &source, &index).await.unwrap();
    let mut bytes = std::fs::read(&damaged).unwrap();
    bytes.truncate(bytes.len() / 2);
    std::fs::write(&damaged, &bytes).unwrap();
    assert_eq!(
        pgdt_dump::internal::load(&damaged, &source).await.unwrap(),
        CacheStatus::Unusable(Unusable::Unreadable)
    );
    assert!(Unusable::Unreadable.overwritable());
}

/// Rewrite the version the header of the cache at `path` states, leaving the
/// rest as it was — what a build of another format would find.
fn restamp(path: &Path, version: u32) {
    let mut bytes = std::fs::read(path).unwrap();
    bytes[8..12].copy_from_slice(&version.to_le_bytes());
    std::fs::write(path, &bytes).unwrap();
}

/// A cache whose header states another format version is
/// `UnsupportedVersion`, not foreign bytes — different advice: the path is
/// right, the build that wrote it was not, and it may be overwritten. **The
/// version is read before anything else is decoded**, so it holds whatever
/// the rest is: here the rest is cut to nothing, the shape a build whose
/// persisted fields changed presents to this one.
#[tokio::test]
async fn a_cache_from_another_build_is_told_apart_from_foreign_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let source = LocalFileSource::open(edge_cases()).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();
    let path = dir.path().join("edge_cases.sql.pgdt");
    pgdt_dump::internal::save(&path, &source, &index).await.unwrap();

    restamp(&path, CACHE_FORMAT_VERSION - 1);
    let other_build =
        CacheStatus::Unusable(Unusable::UnsupportedVersion { found: CACHE_FORMAT_VERSION - 1 });
    assert_eq!(pgdt_dump::internal::load(&path, &source).await.unwrap(), other_build);

    let mut bytes = std::fs::read(&path).unwrap();
    bytes.truncate(12);
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(pgdt_dump::internal::load(&path, &source).await.unwrap(), other_build);
}

/// A saved index round-trips exactly. `DumpIndex::metadata` is populated by
/// every `build_index` scan, so this also pins that a `Some(DumpMetadata { ..
/// })` round-trips; a block's gathered statistics are pinned by
/// `tests/statistics.rs`.
#[tokio::test]
async fn saved_index_round_trips_exactly() {
    let source = LocalFileSource::open(edge_cases()).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();
    assert!(index.blocks().next().is_some());
    assert!(index.metadata.is_some());

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edge_cases.sql.pgdt");
    pgdt_dump::internal::save(&path, &source, &index).await.unwrap();
    let loaded = match pgdt_dump::internal::load(&path, &source).await.unwrap() {
        CacheStatus::Loaded(loaded) => {
            assert!(loaded.is_complete(), "build_index always scans the whole file");
            let LoadedCache { index, weak, extent, compression, .. } = loaded;
            assert_eq!(
                weak,
                WeakIdentity::Agrees,
                "just-saved cache must match the source's current mtime"
            );
            assert_eq!(extent, source.extent().await.unwrap());
            assert_eq!(compression, None, "a plain source sits under no container");
            index
        }
        unusable => panic!("a freshly saved cache must load, got {unusable:?}"),
    };

    // Diagnostics are the one field that does not travel through the file —
    // they are recomputed on load from the spans it just read, and
    // `build_index` derives its own from the same spans by the same pure
    // function, so the two agree without anything being persisted
    // (`diagnostics_do_not_round_trip_through_the_cache` pins that directly).
    assert_eq!(loaded, index);
}

/// `preamble_only` is a genuinely partial scan — unlike `build_index`, which
/// always reaches EOF, it stops at the first `COPY` header — so it's the
/// place that persists a real `SpanBody::Unscanned` tail, rather than
/// the variant only ever appearing in `crate::map`'s own unit tests
/// (`docs/design/decisions.md`, "D30").
#[tokio::test]
async fn preamble_only_persists_a_real_unscanned_tail() {
    let local_file = LocalFileSource::open(edge_cases()).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edge_cases.sql.pgdt");
    let mode = CacheMode::enabled(path.clone());

    preamble_only(
        mode.open_source(Arc::clone(&source), &holdings).await.unwrap(),
        &ScanOptions::default(),
    )
    .await
    .unwrap();

    // A preamble-only scan never reaches EOF (that's the point of it), so
    // the cache it persists is incomplete by the same completeness check
    // `pgdt info`'s default listing uses to decide whether to trust a cache
    // as the whole file's map — and not missing either, since it's a real,
    // usable partial scan (`docs/design/decisions.md`, "D22").
    let index = match pgdt_dump::internal::load(&path, source.as_ref()).await.unwrap() {
        CacheStatus::Loaded(loaded) => {
            assert!(!loaded.is_complete(), "a preamble-only scan cannot reach EOF");
            loaded.index
        }
        unusable => panic!("preamble_only must persist a cache, got {unusable:?}"),
    };
    let size = source.extent().await.unwrap().exact().unwrap();
    assert!(index.scanned_through < size, "edge_cases.sql has COPY blocks past its preamble");

    let last = index.spans.last().expect("a partial scan still produces spans");
    assert_eq!(last.body, SpanBody::Unscanned);
    assert_eq!(last.start, index.scanned_through);
    assert_eq!(last.end, size);
    assert!(check_tiling(&index.spans, size).is_empty(), "spans: {:?}", index.spans);
}

#[tokio::test]
async fn save_overwrites_an_existing_cache() {
    let source = LocalFileSource::open(edge_cases()).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edge_cases.sql.pgdt");
    std::fs::write(&path, b"stale placeholder").unwrap();
    pgdt_dump::internal::save(&path, &source, &index).await.unwrap();

    let extent = source.extent().await.unwrap();
    let CacheStatus::Loaded(loaded) = pgdt_dump::internal::load(&path, &source).await.unwrap()
    else {
        panic!("the overwritten cache must load as the fresh save");
    };
    assert!(loaded.is_complete());
    assert_eq!((&loaded.weak, loaded.compression), (&WeakIdentity::Agrees, None));
    assert_eq!((loaded.index, loaded.extent), (index, extent));
}

/// A write failure (here: parent directory doesn't exist) must propagate as
/// a hard error, never a silent fallback to running without a cache — naming
/// the cache's file, its OS message displayed once and not chained.
#[tokio::test]
async fn save_propagates_write_failures() {
    let source = LocalFileSource::open(edge_cases()).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("no-such-subdir").join("edge_cases.sql.pgdt");
    let err = pgdt_dump::internal::save(&path, &source, &index).await.unwrap_err();
    let Error::File { path: named, cause, .. } = &err else { panic!("{err:?}") };
    assert_eq!(named, &path, "the cache's file: {err}");
    assert_eq!(cause.kind(), std::io::ErrorKind::NotFound, "{err}");
    let message = err.to_string();
    assert!(message.contains(&named.display().to_string()), "{message}");
    assert!(message.ends_with(&cause.to_string()), "{message}");
    assert!(std::error::Error::source(&err).is_none(), "displayed, not chained: {err:?}");
}

/// A cache saved against a differently-sized file is invalidated outright —
/// every offset it holds could be wrong. It reports **which** sizes
/// disagreed, because "your file changed since you parsed it" is the sentence
/// a reporting caller has to print and those two numbers are its evidence.
#[tokio::test]
async fn size_mismatch_invalidates_the_cache() {
    let source = LocalFileSource::open(edge_cases()).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edge_cases.sql.pgdt");
    pgdt_dump::internal::save(&path, &source, &index).await.unwrap();

    let dump_bytes = std::fs::read(edge_cases()).unwrap();
    let grown = dir.path().join("grown.sql");
    let mut grown_bytes = dump_bytes.clone();
    grown_bytes.push(b'\n');
    std::fs::write(&grown, &grown_bytes).unwrap();
    let grown_source = LocalFileSource::open(&grown).unwrap();
    assert_ne!(
        grown_source.extent().await.unwrap().exact().unwrap(),
        source.extent().await.unwrap().exact().unwrap()
    );

    assert_eq!(
        pgdt_dump::internal::load(&path, &grown_source).await.unwrap(),
        CacheStatus::Unusable(Unusable::SourceChanged {
            cached_stored_size: source.stored_size().await.unwrap(),
            live_stored_size: grown_source.stored_size().await.unwrap(),
        })
    );
}

/// An open carries each unusable status across with its reason rather than
/// answering "no index" for each (`docs/design/decisions.md`, "D22"): the
/// refusal names it, and a mode that may replace the cache holds it as
/// `Held::Replacing`. It is the same ones
/// `an_unusable_cache_says_which_kind_of_unusable_it_is` and
/// `size_mismatch_invalidates_the_cache` put to a bare load; what this pins
/// is that the reason survives the trip to a caller that holds a live source
/// and could scan.
#[tokio::test]
async fn an_open_names_each_unusable_status() {
    let dir = tempfile::tempdir().unwrap();
    let source = LocalFileSource::open(edge_cases()).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();
    let reason = |held: pgdt_core::Result<Held>| match held {
        Err(Error::CacheUnusable { unusable, .. }) => unusable,
        other => panic!("expected the cache refused, got {other:?}"),
    };

    let missing = dir.path().join("nonexistent.pgdt");
    assert_eq!(held(&CacheMode::enabled(missing), &edge_cases()).await.unwrap(), Held::Missing);

    let foreign = dir.path().join("garbage.pgdt");
    std::fs::write(&foreign, b"not a cache file").unwrap();
    assert_eq!(
        reason(held(&CacheMode::enabled(foreign), &edge_cases()).await),
        Unusable::NotACache
    );

    let stale = dir.path().join("stale.pgdt");
    pgdt_dump::internal::save(&stale, &source, &index).await.unwrap();
    restamp(&stale, CACHE_FORMAT_VERSION + 1);
    let found = Unusable::UnsupportedVersion { found: CACHE_FORMAT_VERSION + 1 };
    assert_eq!(reason(held(&CacheMode::enabled(&stale), &edge_cases()).await), found);
    let replacing = CacheMode::enabled(&stale).with_overwrite_unusable(true);
    assert_eq!(held(&replacing, &edge_cases()).await.unwrap(), Held::Replacing(found));

    let path = dir.path().join("edge_cases.sql.pgdt");
    pgdt_dump::internal::save(&path, &source, &index).await.unwrap();
    let grown = dir.path().join("grown.sql");
    let mut grown_bytes = std::fs::read(edge_cases()).unwrap();
    grown_bytes.push(b'\n');
    std::fs::write(&grown, &grown_bytes).unwrap();
    let grown_source = LocalFileSource::open(&grown).unwrap();
    assert_eq!(
        reason(held(&CacheMode::enabled(path), &grown).await),
        Unusable::SourceChanged {
            cached_stored_size: source.stored_size().await.unwrap(),
            live_stored_size: grown_source.stored_size().await.unwrap(),
        },
        "the two sizes are the evidence a caller states the mismatch with"
    );
}

/// **The library never replaces cache data automatically.** The open the
/// mapping pass and `preamble_only` take, and a cold query, refuse
/// a cache that records another file's stored size — naming the path, what
/// the cache expected and what the source is — rather than starting cold and
/// overwriting it at their first save (`docs/design/decisions.md`, "D20");
/// every other unusable status is refused the same way
/// (`an_unusable_cache_is_refused_unless_it_may_be_replaced`).
///
/// **The open and a cold query are exercised here**: every query opens
/// through the same open, so its refusal is the open's.
///
/// The cache is read back byte for byte afterwards, which is the half that
/// would fail silently: a refusal that still wrote is indistinguishable from
/// one that did not until the file is compared.
#[tokio::test]
async fn a_scan_refuses_a_cache_that_records_another_source_and_leaves_it_alone() {
    let (_dir, dump) = sandboxed();
    let local_file = LocalFileSource::open(&dump).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let cached_stored_size = source.stored_size().await.unwrap();
    let path = cache::colocated_path(&dump);
    let mode = CacheMode::enabled(path.clone());
    map_file(
        mode.open_source(Arc::clone(&source), &holdings).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::default(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let before = std::fs::read(&path).unwrap();

    // Grow the dump under its own cache: the file at `path` is now a valid
    // cache for a file that no longer exists, which is what pointing
    // `--cache` at the wrong path produces too.
    let mut grown = std::fs::read(&dump).unwrap();
    grown.push(b'\n');
    std::fs::write(&dump, &grown).unwrap();
    let local_file = LocalFileSource::open(&dump).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let live_stored_size = source.stored_size().await.unwrap();
    assert_ne!(live_stored_size, cached_stored_size);

    let expected = |what: &str, e: Error| match e {
        Error::CacheUnusable {
            path: named,
            unusable: Unusable::SourceChanged { cached_stored_size: cached, live_stored_size: live },
        } => {
            assert_eq!(named, path, "{what}: the refusal names the cache it refused");
            assert_eq!(cached, cached_stored_size, "{what}: what the cache was written for");
            assert_eq!(live, live_stored_size, "{what}: what this source is");
        }
        other => panic!("{what}: expected a source mismatch, got {other:?}"),
    };

    // `map_file` and `preamble_only` take what the open hands back, so
    // their refusal is the open's.
    expected("the open", mode.open_source(Arc::clone(&source), &holdings).await.unwrap_err());
    let cold = Cold { cache: mode.clone(), ..Cold::default() };
    let refused = cold.table(Arc::clone(&source), "public.widgets", Default::default()).await;
    expected("a cold query", refused.unwrap_err());

    assert_eq!(std::fs::read(&path).unwrap(), before, "the refused cache is untouched");
}

/// An mtime mismatch alone is a loud warning, not grounds for invalidation
/// — the cache still loads, whole. Simulated by touching the dump file's
/// mtime forward after the cache was saved, without changing its size.
#[tokio::test]
async fn mtime_mismatch_alone_does_not_invalidate_the_cache() {
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("edge_cases.sql");
    std::fs::copy(edge_cases(), &dump).unwrap();
    let source = LocalFileSource::open(&dump).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();

    let path = cache::colocated_path(&dump);
    pgdt_dump::internal::save(&path, &source, &index).await.unwrap();

    let future = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    std::fs::File::options().write(true).open(&dump).unwrap().set_modified(future).unwrap();

    match pgdt_dump::internal::load(&path, &source).await.unwrap() {
        CacheStatus::Loaded(LoadedCache {
            index: loaded,
            weak,
            extent: pgdt_io::Extent::Exact(total_size),
            ..
        }) => {
            assert!(loaded.is_complete(total_size), "build_index always scans the whole file");
            let WeakIdentity::Differs { cached, live } = weak else {
                panic!("a moved mtime differs, got {weak:?}")
            };
            assert!(cached < live, "the comparison keeps both times it saw: {cached:?} {live:?}");
            // Diagnostics are recomputed on load rather than restored, and
            // `build_index`'s own are the same pure function of the same
            // spans, so the two agree without either being persisted.
            assert_eq!(loaded, index);
        }
        unusable => {
            panic!("an mtime-only mismatch must not invalidate the cache, got {unusable:?}")
        }
    }
}

/// A path is used as given, `none` included: no path is a disabled cache's
/// spelling, which is a front end's to parse.
#[test]
fn cache_mode_resolves_the_default_and_an_explicit_path() {
    let dump = Origin::local("/a/b/dump.sql");

    assert_eq!(
        CacheMode::resolve(&dump, None),
        CacheMode::enabled(PathBuf::from("/a/b/dump.sql.pgdt"))
    );
    assert_eq!(
        CacheMode::resolve(&dump, Some(Path::new("/other/path.pgdt"))),
        CacheMode::enabled(PathBuf::from("/other/path.pgdt"))
    );
    assert_eq!(
        CacheMode::resolve(&dump, Some(Path::new("none"))),
        CacheMode::enabled(PathBuf::from("none"))
    );
    assert_eq!(CacheMode::DISABLED.path(), None);
}

#[tokio::test]
async fn disabled_cache_ignores_an_existing_file_and_persists_nothing() {
    let source = LocalFileSource::open(edge_cases()).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();

    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("edge_cases.sql");
    let path = cache::colocated_path(&dump);
    pgdt_dump::internal::save(&path, &source, &index).await.unwrap();
    assert!(path.exists());

    let mode = CacheMode::DISABLED;

    // The existing valid cache at the colocated path is ignored, not read —
    // and the reason says so: `Disabled` is about the caller, not about
    // anything found at a path (`docs/design/decisions.md`, "D22").
    assert_eq!(held(&mode, &edge_cases()).await.unwrap(), Held::Disabled);

    // Saving under a disabled mode is a no-op: it must not touch whatever is
    // (or isn't) at the would-be colocated path.
    std::fs::write(&path, b"clobbered after the disabled mode was resolved").unwrap();
    let opened = mode.open(&Origin::local(edge_cases())).await.unwrap();
    opened.writer.save(&opened.watch, &source, &index).await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"clobbered after the disabled mode was resolved");
}

#[test]
fn require_enabled_errors_when_disabled() {
    assert!(CacheMode::enabled(PathBuf::from("/x")).require_enabled("parse").is_ok());
    assert!(matches!(
        CacheMode::DISABLED.require_enabled("parse"),
        Err(Error::CacheDisabled { operation: "parse" })
    ));
}

/// An mtime that changed since the cache was saved is a **warning on the
/// loaded index**, not an invalidation and not an error
/// (`docs/design/decisions.md`, "D21"): mtime granularity and preservation
/// vary too much across filesystems, copies and restores to be conclusive.
/// The cache's contents come back intact.
#[tokio::test]
async fn a_changed_mtime_is_a_diagnostic_not_an_invalidation() {
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("edge_cases.sql");
    std::fs::copy(edge_cases(), &dump).unwrap();
    let cache_path = pgdt_dump::cache::colocated_path(&dump);
    let source = LocalFileSource::open(&dump).unwrap();

    let index = build_index(&source, &ScanOptions::default()).await.unwrap();
    pgdt_dump::internal::save(&cache_path, &source, &index).await.unwrap();

    // Same bytes, new mtime — exactly the ambiguous case the design refuses
    // to treat as conclusive.
    let bytes = std::fs::read(&dump).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&dump, &bytes).unwrap();

    let Held::Loaded(LoadedCache { index: loaded, .. }) =
        held(&CacheMode::enabled(cache_path), &dump).await.unwrap()
    else {
        panic!("an mtime change does not invalidate")
    };
    assert_eq!(loaded.blocks().count(), index.blocks().count(), "contents survive intact");
    assert!(
        loaded.diagnostics.contains(
            &<pgdt_model::Diagnostic as pgdt_model::internal::DiagnosticExt>::cache_mtime_changed()
        ),
        "diagnostics: {:?}",
        loaded.diagnostics
    );
}

/// Diagnostics are never persisted: a stored one would replay a warning
/// about a check *this* run performed successfully.
#[tokio::test]
async fn diagnostics_do_not_round_trip_through_the_cache() {
    use pgdt_model::internal::DiagnosticExt;
    use pgdt_model::{Diagnostic, DiagnosticKind};

    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("edge_cases.sql");
    std::fs::copy(edge_cases(), &dump).unwrap();
    let cache_path = pgdt_dump::cache::colocated_path(&dump);
    let source = LocalFileSource::open(&dump).unwrap();

    let mut index = build_index(&source, &ScanOptions::default()).await.unwrap();
    // `build_index` always reports a `TocCoverage` figure — cleared here so
    // this test's own pushed diagnostic is the only one in play.
    index.diagnostics.clear();
    index.diagnostics.push(Diagnostic::cache_mtime_changed());
    pgdt_dump::internal::save(&cache_path, &source, &index).await.unwrap();

    let Held::Loaded(LoadedCache { index: loaded, .. }) =
        held(&CacheMode::enabled(cache_path), &dump).await.unwrap()
    else {
        panic!("the cache this test just saved is usable")
    };
    // The saved `CacheMtimeChanged` is gone: the mismatch was between the
    // cache and *that* run's observation, and this run's mtime check passed.
    // What is present is recomputed, not restored — the TOC-coverage figure
    // the load derives from the spans it just read.
    assert!(
        !loaded.diagnostics.iter().any(|d| *d.kind() == DiagnosticKind::CacheMtimeChanged),
        "a persisted diagnostic must not be restored: {:?}",
        loaded.diagnostics
    );
    assert!(
        loaded.diagnostics.iter().any(|d| matches!(d.kind(), DiagnosticKind::TocCoverage { .. })),
        "the file-level figures are recomputed on load: {:?}",
        loaded.diagnostics
    );
}

/// A cache whose `scanned_through` falls short of its recorded size loads as
/// incomplete — the case `preamble_only_persists_a_real_unscanned_tail`
/// already exercises through `preamble_only` — but an open still hands it
/// back as `Held::Loaded`, the same as a complete cache, since its callers (a
/// cold query, the mapping pass, `preamble_only`) want a partial map to build
/// forward from rather than a signal to start over
/// (`docs/design/decisions.md`, "D22").
#[tokio::test]
async fn an_incomplete_cache_still_opens_as_a_loaded_index() {
    let local_file = LocalFileSource::open(edge_cases()).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edge_cases.sql.pgdt");
    let mode = CacheMode::enabled(path.clone());

    preamble_only(
        mode.open_source(Arc::clone(&source), &holdings).await.unwrap(),
        &ScanOptions::default(),
    )
    .await
    .unwrap();

    let Held::Loaded(LoadedCache { index, .. }) =
        mode.open_source(Arc::clone(&source), &holdings).await.unwrap().cache
    else {
        panic!("Incomplete still yields an index")
    };
    let size = source.extent().await.unwrap().exact().unwrap();
    assert!(index.scanned_through < size, "a preamble-only cache never reaches EOF");
}

/// A cache-only load of a cache that was never fully scanned reports it
/// incomplete against the total size it fell short of, the same way a load
/// does for a live source — the completeness check reads the cache's own
/// recorded size, since there is no live file to stat
/// (`docs/design/decisions.md`, "The compressed source and the cache").
#[tokio::test]
async fn an_offline_load_reports_a_partial_scan_incomplete() {
    let local_file = LocalFileSource::open(edge_cases()).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edge_cases.sql.pgdt");
    let mode = CacheMode::enabled(path.clone());
    preamble_only(
        mode.open_source(Arc::clone(&source), &holdings).await.unwrap(),
        &ScanOptions::default(),
    )
    .await
    .unwrap();

    let size = source.extent().await.unwrap().exact().unwrap();
    match OfflineCache::new(path).load().await.unwrap() {
        CacheStatus::Loaded(LoadedCache {
            index,
            extent: pgdt_io::Extent::Exact(total_size),
            ..
        }) => {
            assert_eq!(total_size, size);
            assert!(index.scanned_through < total_size);
        }
        other => panic!("expected an incomplete cache, got {other:?}"),
    }
}

/// A cache-only load — complete or not — always carries a
/// `CacheOffline` diagnostic: there is no live file to check it against, so
/// the result is unverified and historical regardless of completeness
/// (`docs/design/decisions.md`, "The compressed source and the cache").
#[tokio::test]
async fn an_offline_load_always_pushes_the_cache_offline_diagnostic() {
    use pgdt_model::DiagnosticKind;

    let local_file = LocalFileSource::open(edge_cases()).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let dir = tempfile::tempdir().unwrap();
    let full_path = dir.path().join("full.pgdt");
    let index = build_index(source.as_ref(), &ScanOptions::default()).await.unwrap();
    pgdt_dump::internal::save(&full_path, source.as_ref(), &index).await.unwrap();

    let status = OfflineCache::new(full_path).load().await.unwrap();
    let CacheStatus::Loaded(LoadedCache {
        index: loaded,
        extent: pgdt_io::Extent::Exact(total_size),
        ..
    }) = status
    else {
        panic!("expected a fully scanned cache");
    };
    assert!(loaded.is_complete(total_size));
    assert!(
        loaded.diagnostics.iter().any(|d| *d.kind() == DiagnosticKind::CacheOffline),
        "diagnostics: {:?}",
        loaded.diagnostics
    );

    let partial_path = dir.path().join("partial.pgdt");
    let mode = CacheMode::enabled(partial_path.clone());
    preamble_only(
        mode.open_source(Arc::clone(&source), &holdings).await.unwrap(),
        &ScanOptions::default(),
    )
    .await
    .unwrap();
    let status = OfflineCache::new(partial_path).load().await.unwrap();
    let CacheStatus::Loaded(LoadedCache {
        index: loaded,
        extent: pgdt_io::Extent::Exact(total_size),
        ..
    }) = status
    else {
        panic!("expected a preamble-only cache");
    };
    assert!(!loaded.is_complete(total_size));
    assert!(
        loaded.diagnostics.iter().any(|d| *d.kind() == DiagnosticKind::CacheOffline),
        "diagnostics: {:?}",
        loaded.diagnostics
    );
}

/// A cache path that doesn't exist is `Missing` offline too, and gets no
/// diagnostic pushed onto it — there is no index to push one onto.
#[tokio::test]
async fn an_offline_load_of_a_missing_file_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nonexistent.pgdt");
    assert_eq!(OfflineCache::new(path).load().await.unwrap(), CacheStatus::Missing);
}

/// Compress `path` with `xz`, forcing several blocks so this exercises the
/// seekable shape, into a temp file this test owns. `xz` is not
/// `mise`-pinned, so a missing binary fails loudly rather than skipping
/// (`docs/design/roadmap.md`, "A test may assume the tools `mise` pins").
///
/// **512, not a round number picked for looks**: `edge_cases.sql` is 2,352
/// bytes, so a `--block-size` at or above that never actually splits it —
/// confirmed with `xz --list -v`. 512 yields 5 blocks on this fixture;
/// callers that need the seekable property to hold assert `is_seekable()`
/// themselves rather than trusting the picked size to keep working as the
/// fixture changes.
fn xz_compress(path: &Path) -> tempfile::NamedTempFile {
    let out = Command::new("xz")
        .arg("--block-size=512")
        .arg("-c")
        .arg(path)
        .output()
        .expect("`xz` is not runnable, so this test cannot build its fixture; install it.");
    assert!(out.status.success(), "xz failed: {}", String::from_utf8_lossy(&out.stderr));
    let mut compressed = tempfile::NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut compressed, &out.stdout).unwrap();
    compressed
}

/// `CompressedFileSource` is just another `ByteRangeSource` to everything above `pgdt-io`
/// (`docs/design/decisions.md`, "D6"): `build_index`'s scan and
/// the cache's save and load round trip produce the same `DumpIndex` whether the
/// bytes came straight off disk or through the decoder — the differential
/// parity at the library level. The CLI-level parity against generated
/// fixtures is `crates/pgdt/tests/xz_source.rs`.
#[tokio::test]
async fn xz_source_produces_the_same_index_and_cache_as_the_plain_file() {
    let plain = LocalFileSource::open(edge_cases()).unwrap();
    let plain_index = build_index(&plain, &ScanOptions::default()).await.unwrap();

    let compressed = xz_compress(&edge_cases());
    let xz = CompressedFileSource::open(compressed.path()).unwrap();
    assert!(
        xz.compression_index().unwrap().is_seekable(),
        "this test's whole point is the seekable shape — a non-seekable fixture would earn a \
         D19 diagnostic the plain file's index does not have, and pass for the wrong reason"
    );
    assert_eq!(
        xz.extent().await.unwrap().exact().unwrap(),
        plain.extent().await.unwrap().exact().unwrap()
    );
    assert_ne!(
        xz.stored_size().await.unwrap(),
        plain.stored_size().await.unwrap(),
        "the compressed file's on-disk size must not be reported as the plain one's"
    );

    let xz_index = build_index(&xz, &ScanOptions::default()).await.unwrap();
    assert_eq!(xz_index, plain_index);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edge_cases.sql.xz.pgdt");
    pgdt_dump::internal::save(&path, &xz, &xz_index).await.unwrap();
    match pgdt_dump::internal::load(&path, &xz).await.unwrap() {
        CacheStatus::Loaded(LoadedCache {
            index,
            weak,
            extent: pgdt_io::Extent::Exact(total_size),
            compression,
            ..
        }) if index.is_complete(total_size) => {
            assert_eq!(
                weak,
                WeakIdentity::Agrees,
                "just-saved cache must match the source's current mtime"
            );
            assert_eq!(total_size, plain.extent().await.unwrap().exact().unwrap());
            assert_eq!(index, plain_index);
            // The shape comes back off the persisted seek table, so a
            // reader learns what to raise a budget to without `xz --list`.
            let shape = compression.expect("an .xz source records its container's shape");
            assert_eq!(shape.container, "xz");
            assert_eq!(shape.parcels, xz.compression_index().unwrap().pallet_count());
            assert_eq!(shape.pallets, shape.parcels, "an `.xz` block is one pallet, one parcel");
            let Some(CompressionIndex::Xz(table)) = xz.compression_index() else {
                panic!("an `.xz` source's index is its seek table")
            };
            assert_eq!(shape.streams, table.stream_count());
            assert_eq!(shape.largest_pallet, xz.compression_index().unwrap().largest_pallet());
            assert!(shape.parcels > 1, "the --block-size=512 fixture is multi-block");
        }
        other => panic!("a freshly saved cache must load, got {other:?}"),
    }
}

/// Compress `path` with a bare `xz` invocation — no `-T`/`--block-size` — so
/// it comes out one stream, one block: the non-seekable shape
/// (`docs/design/decisions.md`, "D19").
fn xz_compress_single_block(path: &Path) -> tempfile::NamedTempFile {
    let out = Command::new("xz")
        .arg("-c")
        .arg(path)
        .output()
        .expect("`xz` is not runnable, so this test cannot build its fixture; install it.");
    assert!(out.status.success(), "xz failed: {}", String::from_utf8_lossy(&out.stderr));
    let mut compressed = tempfile::NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut compressed, &out.stdout).unwrap();
    compressed
}

fn has_non_seekable_warning(diagnostics: &[pgdt_model::Diagnostic]) -> bool {
    diagnostics
        .iter()
        .any(|d| matches!(d.kind(), DiagnosticKind::NonSeekableCompressedSource { .. }))
}

/// `build_index` warns about a source with no seek structure, and does
/// not warn about the same content compressed seekably
/// (`docs/design/decisions.md`, "D19").
#[tokio::test]
async fn build_index_warns_about_a_non_seekable_xz_source() {
    let non_seekable = xz_compress_single_block(&edge_cases());
    let xz = CompressedFileSource::open(non_seekable.path()).unwrap();
    assert!(
        !xz.compression_index().unwrap().is_seekable(),
        "fixture must actually be single-block for this test to mean anything"
    );
    let index = build_index(&xz, &ScanOptions::default()).await.unwrap();
    assert!(has_non_seekable_warning(&index.diagnostics), "diagnostics: {:?}", index.diagnostics);

    let seekable = xz_compress(&edge_cases());
    let xz_seekable = CompressedFileSource::open(seekable.path()).unwrap();
    assert!(
        xz_seekable.compression_index().unwrap().is_seekable(),
        "fixture must actually be seekable"
    );
    let seekable_index = build_index(&xz_seekable, &ScanOptions::default()).await.unwrap();
    assert!(!has_non_seekable_warning(&seekable_index.diagnostics));
}

/// The warning survives a save/load round trip through the persisted
/// `compression` field — `loaded_from_file` recomputes it from the cache
/// alone, with no live source to re-walk
/// (`docs/design/decisions.md`, "D22").
#[tokio::test]
async fn a_non_seekable_warning_survives_the_cache_round_trip() {
    let non_seekable = xz_compress_single_block(&edge_cases());
    let xz = CompressedFileSource::open(non_seekable.path()).unwrap();
    let index = build_index(&xz, &ScanOptions::default()).await.unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("single_block.xz.pgdt");
    pgdt_dump::internal::save(&path, &xz, &index).await.unwrap();
    match pgdt_dump::internal::load(&path, &xz).await.unwrap() {
        CacheStatus::Loaded(LoadedCache {
            index,
            extent: pgdt_io::Extent::Exact(total_size),
            ..
        }) if index.is_complete(total_size) => {
            assert!(
                has_non_seekable_warning(&index.diagnostics),
                "diagnostics: {:?}",
                index.diagnostics
            );
        }
        other => panic!("expected a complete cache, got {other:?}"),
    }
}

/// `map_file` carries the warning `build_index` and a cache load do, once,
/// both on a cold run and on one resuming over the complete cache the first
/// saved — whose load carried it already (`pgdt_dump::internal::derived_diagnostics`).
#[tokio::test]
async fn map_file_warns_about_a_non_seekable_xz_source_once() {
    let non_seekable = xz_compress_single_block(&edge_cases());
    let xz: Arc<dyn ByteRangeSource> =
        Arc::new(CompressedFileSource::open(non_seekable.path()).unwrap());
    let dir = tempfile::tempdir().unwrap();
    let mode = CacheMode::enabled(dir.path().join("single_block.xz.pgdt"));
    for run in ["cold", "resumed"] {
        let mapped = map_file(
            mode.open_source(Arc::clone(&xz), &pgdt_io::Holdings::new()).await.unwrap(),
            ReadOptions::default(),
            &arranged(1),
            PostgresInvalidValues::Default,
            &StatisticsRequest::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        let warnings = mapped
            .index
            .diagnostics
            .iter()
            .filter(|d| matches!(d.kind(), DiagnosticKind::NonSeekableCompressedSource { .. }))
            .count();
        assert_eq!(warnings, 1, "{run}: {:?}", mapped.index.diagnostics);
    }
}

/// `preamble_only` pushes the same warning on a fresh scan, and does not
/// duplicate it on a second call that finds the preamble already complete in
/// the cache the first call just wrote.
#[tokio::test]
async fn preamble_only_warns_without_duplicating_across_calls() {
    let non_seekable = xz_compress_single_block(&edge_cases());
    let xz: Arc<dyn ByteRangeSource> =
        Arc::new(CompressedFileSource::open(non_seekable.path()).unwrap());
    let dir = tempfile::tempdir().unwrap();
    let mode = CacheMode::enabled(dir.path().join("preamble.xz.pgdt"));

    let (_metadata, diagnostics) = preamble_only(
        mode.open_source(Arc::clone(&xz), &pgdt_io::Holdings::new()).await.unwrap(),
        &ScanOptions::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        diagnostics
            .iter()
            .filter(|d| matches!(d.kind(), DiagnosticKind::NonSeekableCompressedSource { .. }))
            .count(),
        1,
        "diagnostics: {diagnostics:?}"
    );

    // The preamble is now complete in the cache this just wrote, so this
    // second call takes the `known` branch — the warning it inherits from
    // the cache load must not be pushed a second time.
    let (_metadata, diagnostics) = preamble_only(
        mode.open_source(Arc::clone(&xz), &pgdt_io::Holdings::new()).await.unwrap(),
        &ScanOptions::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        diagnostics
            .iter()
            .filter(|d| matches!(d.kind(), DiagnosticKind::NonSeekableCompressedSource { .. }))
            .count(),
        1,
        "diagnostics: {diagnostics:?}"
    );
}

/// The saving, end to end at the library level: a cache saved from an `.xz`
/// source hands its seek table back to recognition, which builds a source
/// from it instead of re-walking the file's stream footers
/// (`docs/design/decisions.md`, "D18"). The table the
/// new source reports is the one that was persisted, and it reads the same
/// bytes.
#[tokio::test]
async fn a_saved_cache_hands_its_seek_table_back_to_recognition() {
    let compressed = xz_compress(&edge_cases());
    let xz = CompressedFileSource::open(compressed.path()).unwrap();
    assert!(xz.compression_index().unwrap().is_seekable(), "fixture must actually be seekable");
    let index = build_index(&xz, &ScanOptions::default()).await.unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edge_cases.sql.xz.pgdt");
    pgdt_dump::internal::save(&path, &xz, &index).await.unwrap();

    let opened = CacheMode::enabled(&path).open(&Origin::local(compressed.path())).await.unwrap();
    assert!(matches!(opened.cache, Held::Loaded(_)), "the file's own cache describes it");
    let source = opened.source;
    assert_eq!(source.compression_index(), xz.compression_index());
    assert_eq!(
        source.extent().await.unwrap().exact().unwrap(),
        xz.extent().await.unwrap().exact().unwrap()
    );
    let whole = source.extent().await.unwrap().exact().unwrap() as usize;
    assert_eq!(source.read_range(0, whole).await.unwrap(), xz.read_range(0, whole).await.unwrap());
}

/// A cache saved from a source with no compression layer says so, which is a
/// claim recognition can check rather than an absence it has to guess at: an
/// open believes it and builds a plain source, the statistics the cache holds
/// loaded beside it.
#[tokio::test]
async fn a_cache_saved_from_a_plain_source_opens_plain() {
    let plain = LocalFileSource::open(edge_cases()).unwrap();
    let index = build_index(&plain, &ScanOptions::default()).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edge_cases.sql.pgdt");
    pgdt_dump::internal::save(&path, &plain, &index).await.unwrap();

    let opened = CacheMode::enabled(&path).open(&Origin::local(edge_cases())).await.unwrap();
    assert_eq!(opened.source.compression_index(), None);
    let Held::Loaded(loaded) = opened.cache else { panic!("the file's own cache describes it") };
    assert_eq!(loaded.index.statistics_heap_bytes(), index.statistics_heap_bytes());
}

/// An open sizes the statistics the scan will hold before any worker is
/// carved: the number a caller carving its workers first bills as held
/// (`docs/design/decisions.md`, "D85"), and exactly what a load of the same
/// cache hands back.
#[tokio::test]
async fn an_open_sizes_the_statistics_the_parse_left() {
    let (_dir, dump) = sandboxed();
    let local_file = LocalFileSource::open(&dump).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let path = cache::colocated_path(&dump);
    let mode = CacheMode::enabled(path.clone());
    map_file(
        mode.open_source(Arc::clone(&source), &holdings).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::default(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    let Held::Loaded(loaded) = mode.open(&Origin::local(&dump)).await.unwrap().cache else {
        panic!("the file's own cache describes it")
    };
    let held = loaded.index.statistics_heap_bytes();
    assert!(held > 0, "a default parse gathers statistics");
    let CacheStatus::Loaded(load) =
        pgdt_dump::internal::load(&path, source.as_ref()).await.unwrap()
    else {
        panic!("the file's own cache loads")
    };
    assert_eq!(held, load.index.statistics_heap_bytes());
}

/// An open with nothing cached opens the source claiming nothing, and one
/// with a real cache but no file to compare it against settles nothing
/// either: the source's own open is where that has a sentence to say, not a
/// cache refusal.
#[tokio::test]
async fn an_open_settles_nothing_wherever_nothing_is_cached_to_compare() {
    let dir = tempfile::tempdir().unwrap();
    let missing = CacheMode::enabled(dir.path().join("nothing.pgdt"));
    let opened = missing.open(&Origin::local(edge_cases())).await.unwrap();
    assert_eq!(opened.cache, Held::Missing);
    assert_eq!(opened.source.compression_index(), None);

    let plain = LocalFileSource::open(edge_cases()).unwrap();
    let index = build_index(&plain, &ScanOptions::default()).await.unwrap();
    let path = dir.path().join("edge_cases.sql.pgdt");
    pgdt_dump::internal::save(&path, &plain, &index).await.unwrap();
    let gone = CacheMode::enabled(&path).open(&Origin::local(dir.path().join("gone.sql"))).await;
    assert!(
        !matches!(gone, Err(Error::CacheUnusable { .. }) | Ok(_)),
        "the missing dump is the open's failure, not the cache's: {gone:?}"
    );
}

/// The one unusable outcome a caller can act on before opening anything: a
/// cache whose recorded stored size is not this file's describes some *other*
/// file, and every command refuses it. The stored-size check is the same one
/// `load` applies, done here against the origin's probe because no source
/// exists yet — and answering it here is what spares an `.xz` file the footer
/// walk it would otherwise pay to reach that refusal
/// (`docs/design/decisions.md`, "D20").
#[tokio::test]
async fn a_cache_recorded_against_another_file_is_settled_before_any_source_exists() {
    let dir = tempfile::tempdir().unwrap();
    let compressed = xz_compress(&edge_cases());
    let xz = CompressedFileSource::open(compressed.path()).unwrap();
    let index = build_index(&xz, &ScanOptions::default()).await.unwrap();
    let path = dir.path().join("edge_cases.sql.xz.pgdt");
    pgdt_dump::internal::save(&path, &xz, &index).await.unwrap();

    // The compressed file's own cache, put to the plain file it decompresses
    // to: same content, different stored size.
    let refused = CacheMode::enabled(&path).open(&Origin::local(edge_cases())).await;
    match refused {
        Err(Error::CacheUnusable { unusable, .. }) => assert_eq!(
            unusable,
            Unusable::SourceChanged {
                cached_stored_size: std::fs::metadata(compressed.path()).unwrap().len(),
                live_stored_size: std::fs::metadata(edge_cases()).unwrap().len(),
            },
            "a cache of the compressed file must not be believed about the plain one"
        ),
        other => panic!("expected the cache refused, got {other:?}"),
    }

    // The same verdict `load` reaches once a source exists, which is what
    // makes the early refusal a pre-emption rather than a second rule.
    let plain = LocalFileSource::open(edge_cases()).unwrap();
    assert_eq!(
        pgdt_dump::internal::load(&path, &plain).await.unwrap(),
        CacheStatus::Unusable(Unusable::SourceChanged {
            cached_stored_size: std::fs::metadata(compressed.path()).unwrap().len(),
            live_stored_size: std::fs::metadata(edge_cases()).unwrap().len(),
        })
    );
}

/// A source opened without the cache's claim is compared against the
/// compression layer the cache records, so a cache for another file of the
/// same stored size is not believed (`docs/design/decisions.md`, "D18"). The
/// two files here are one file's bytes read two ways — as `.xz`, and as plain
/// — so the stored size cannot tell them apart and only the layer can, in
/// either direction.
#[tokio::test]
async fn a_load_refuses_a_cache_whose_compression_layer_is_not_the_sources() {
    let dir = tempfile::tempdir().unwrap();
    let compressed = xz_compress(&edge_cases());
    let xz = CompressedFileSource::open(compressed.path()).unwrap();
    let as_plain = LocalFileSource::open(compressed.path()).unwrap();
    assert_eq!(xz.stored_size().await.unwrap(), as_plain.stored_size().await.unwrap());

    let index = pgdt_model::DumpIndex::default();
    for (saved_by, loaded_by) in
        [(&xz as &dyn ByteRangeSource, &as_plain as &dyn ByteRangeSource), (&as_plain, &xz)]
    {
        let path = dir.path().join("layer.pgdt");
        pgdt_dump::internal::save(&path, saved_by, &index).await.unwrap();
        assert!(matches!(
            pgdt_dump::internal::load(&path, saved_by).await.unwrap(),
            CacheStatus::Loaded(_)
        ));
        assert_eq!(
            pgdt_dump::internal::load(&path, loaded_by).await.unwrap(),
            CacheStatus::Unusable(Unusable::CompressionContradicted)
        );
    }
}

/// **Every unusable cache is refused, and one recognisably ours may be
/// replaced when the caller says so** (`docs/design/decisions.md`, "D20").
/// Each reason is put to the open `map_file` takes twice: under the default
/// mode it refuses naming the reason and leaves the file byte for byte, and
/// under `with_overwrite_unusable` the pass starts cold and saves a cache that
/// describes this source. A file that is not a pgdt cache is refused under both.
#[tokio::test]
async fn an_unusable_cache_is_refused_unless_it_may_be_replaced() {
    let (dir, dump) = sandboxed();
    let local_file = LocalFileSource::open(&dump).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let path = cache::colocated_path(&dump);

    let statistics = StatisticsRequest::default();
    map_file(
        CacheMode::enabled(path.clone()).open_source(Arc::clone(&source), &holdings).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &statistics,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let good = std::fs::read(&path).unwrap();

    let other = dir.path().join("other.sql");
    std::fs::write(&other, b"-- a dump of another size\n").unwrap();
    let other_source = LocalFileSource::open(&other).unwrap();
    let other_path = dir.path().join("other.pgdt");
    let whole = pgdt_model::DumpIndex {
        scanned_through: std::fs::metadata(&other).unwrap().len(),
        ..pgdt_model::DumpIndex::default()
    };
    pgdt_dump::internal::save(&other_path, &other_source, &whole).await.unwrap();

    let mut other_build = good.clone();
    other_build[8..12].copy_from_slice(&(CACHE_FORMAT_VERSION + 1).to_le_bytes());
    let cases: [(&[u8], Unusable); 4] = [
        (b"not a cache at all", Unusable::NotACache),
        (&good[..good.len() / 2], Unusable::Unreadable),
        (&other_build, Unusable::UnsupportedVersion { found: CACHE_FORMAT_VERSION + 1 }),
        (
            &std::fs::read(&other_path).unwrap(),
            Unusable::SourceChanged {
                cached_stored_size: std::fs::metadata(&other).unwrap().len(),
                live_stored_size: source.stored_size().await.unwrap(),
            },
        ),
    ];
    for (bytes, why) in cases {
        std::fs::write(&path, bytes).unwrap();
        let refused = CacheMode::enabled(path.clone())
            .open_source(Arc::clone(&source), &holdings)
            .await
            .unwrap_err();
        match refused {
            Error::CacheUnusable { path: named, unusable } => {
                assert_eq!(named, path);
                assert_eq!(unusable, why);
            }
            other => panic!("{why:?}: expected the cache refused, got {other:?}"),
        }
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{why:?}: the refused file is untouched");

        let replacing = CacheMode::enabled(path.clone()).with_overwrite_unusable(true);
        let run = match replacing.open_source(Arc::clone(&source), &holdings).await {
            Ok(opened) => {
                map_file(
                    opened,
                    ReadOptions::default(),
                    &arranged(1),
                    PostgresInvalidValues::Default,
                    &statistics,
                    &CancellationToken::new(),
                )
                .await
            }
            Err(refused) => Err(refused),
        };
        if why.overwritable() {
            run.unwrap();
            assert!(
                matches!(
                    pgdt_dump::internal::load(&path, source.as_ref()).await.unwrap(),
                    CacheStatus::Loaded(loaded) if loaded.is_complete()
                ),
                "{why:?}: replaced by a cache of this source"
            );
        } else {
            assert!(
                matches!(&run, Err(Error::CacheUnusable { unusable: Unusable::NotACache, .. })),
                "{why:?}: never overwritten, whatever is asked: {run:?}"
            );
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{why:?}: still untouched");
        }
    }
}

/// **An open hands back what the cache holds, the source and the watch
/// beside it** (`CacheMode::open`): nothing at the path, a partial map, a
/// whole one — judged as a load judges it — and, for a disabled mode, no
/// path consulted even with a cache sitting at the default one.
#[tokio::test]
async fn an_open_hands_back_what_the_cache_holds() {
    let (_dir, dump) = sandboxed();
    let origin = Origin::local(&dump);
    let path = cache::colocated_path(&dump);
    let mode = CacheMode::enabled(path.clone());

    let opened = mode.open(&origin).await.unwrap();
    assert_eq!(opened.cache, Held::Missing);
    assert_eq!(
        opened.source.extent().await.unwrap().exact().unwrap(),
        std::fs::metadata(&dump).unwrap().len()
    );

    preamble_only(opened, &ScanOptions::default()).await.unwrap();
    let Held::Loaded(partial) = mode.open(&origin).await.unwrap().cache else {
        panic!("a preamble-only scan leaves a cache")
    };
    assert!(!partial.is_complete(), "a preamble-only scan cannot reach EOF");

    let local_file = LocalFileSource::open(&dump).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    map_file(
        mode.open_source(Arc::clone(&source), &holdings).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let Held::Loaded(whole) = mode.open(&origin).await.unwrap().cache else {
        panic!("a parse leaves a cache")
    };
    assert!(whole.is_complete());
    let Held::Loaded(loaded) =
        mode.open_source(Arc::clone(&source), &holdings).await.unwrap().cache
    else {
        panic!("the same cache loads")
    };
    assert_eq!(whole.index, loaded.index, "an open judges the cache as an open of a source does");
    assert_eq!(whole.weak, WeakIdentity::Agrees);

    let disabled = CacheMode::DISABLED.open(&origin).await.unwrap();
    assert_eq!(disabled.cache, Held::Disabled, "a cache sits at the default path, unread");
}

/// **An open refuses every unusable cache as a scan does, word for word, and
/// one recognisably ours is answered as replaced where the mode may replace
/// it** (`docs/design/decisions.md`, "D20"): the source then opened claiming
/// nothing. A file that is not a pgdt cache is refused whatever is asked.
#[tokio::test]
async fn an_open_refuses_an_unusable_cache_unless_it_may_be_replaced() {
    let (dir, dump) = sandboxed();
    let origin = Origin::local(&dump);
    let source = LocalFileSource::open(&dump).unwrap();
    let path = cache::colocated_path(&dump);
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();
    pgdt_dump::internal::save(&path, &source, &index).await.unwrap();
    let good = std::fs::read(&path).unwrap();

    let other = dir.path().join("other.sql");
    std::fs::write(&other, b"-- a dump of another size\n").unwrap();
    let other_path = dir.path().join("other.pgdt");
    let other_source = LocalFileSource::open(&other).unwrap();
    let whole = pgdt_model::DumpIndex {
        scanned_through: std::fs::metadata(&other).unwrap().len(),
        ..pgdt_model::DumpIndex::default()
    };
    pgdt_dump::internal::save(&other_path, &other_source, &whole).await.unwrap();

    let mut other_build = good.clone();
    other_build[8..12].copy_from_slice(&(CACHE_FORMAT_VERSION + 1).to_le_bytes());
    let cases: [(&[u8], Unusable); 3] = [
        (b"not a cache at all", Unusable::NotACache),
        (&other_build, Unusable::UnsupportedVersion { found: CACHE_FORMAT_VERSION + 1 }),
        (
            &std::fs::read(&other_path).unwrap(),
            Unusable::SourceChanged {
                cached_stored_size: std::fs::metadata(&other).unwrap().len(),
                live_stored_size: source.stored_size().await.unwrap(),
            },
        ),
    ];
    for (bytes, why) in cases {
        std::fs::write(&path, bytes).unwrap();
        let mode = CacheMode::enabled(path.clone());
        let refused = mode.open(&origin).await.unwrap_err();
        assert_eq!(
            refused.to_string(),
            mode.refusal(&why).expect("an enabled mode refuses").to_string(),
            "{why:?}: the scans' refusal"
        );
        let replacing = mode.with_overwrite_unusable(true);
        match replacing.open(&origin).await {
            Ok(opened) => {
                assert!(why.overwritable(), "{why:?}");
                assert_eq!(opened.cache, Held::Replacing(why.clone()));
                assert_eq!(opened.source.compression_index(), None, "claiming nothing");
            }
            Err(Error::CacheUnusable { unusable, .. }) => {
                assert!(!why.overwritable(), "{why:?}");
                assert_eq!(unusable, why);
            }
            Err(other) => panic!("{why:?}: {other:?}"),
        }
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{why:?}: an open writes nothing");
    }
}

/// **An open hands recognition the seek table the cache holds**, and refuses
/// a cache whose compression layer recognition contradicts — one saved from
/// the same bytes read as plain (`docs/design/decisions.md`, "D18").
#[tokio::test]
async fn an_open_builds_the_source_on_the_layer_the_cache_settles() {
    let dir = tempfile::tempdir().unwrap();
    let compressed = xz_compress(&edge_cases());
    let origin = Origin::local(compressed.path());
    let xz = CompressedFileSource::open(compressed.path()).unwrap();
    let path = dir.path().join("layer.pgdt");
    let index = pgdt_model::DumpIndex::default();

    pgdt_dump::internal::save(&path, &xz, &index).await.unwrap();
    let opened = CacheMode::enabled(path.clone()).open(&origin).await.unwrap();
    assert_eq!(opened.source.compression_index(), xz.compression_index());
    assert!(matches!(opened.cache, Held::Loaded(_)));

    let as_plain = LocalFileSource::open(compressed.path()).unwrap();
    pgdt_dump::internal::save(&path, &as_plain, &index).await.unwrap();
    assert!(matches!(
        CacheMode::enabled(path.clone()).open(&origin).await,
        Err(Error::CacheUnusable { unusable: Unusable::CompressionContradicted, .. })
    ));
}

/// **An open judges the weak signals as a load does**: a moved modification
/// time warns on the index by default and refuses where `time` binds it
/// (`docs/design/decisions.md`, "D21").
#[tokio::test]
async fn an_open_judges_a_moved_modification_time_as_a_load_does() {
    let (_dir, dump) = sandboxed();
    let origin = Origin::local(&dump);
    let source = LocalFileSource::open(&dump).unwrap();
    let path = cache::colocated_path(&dump);
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();
    pgdt_dump::internal::save(&path, &source, &index).await.unwrap();
    let future = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    std::fs::File::options().write(true).open(&dump).unwrap().set_modified(future).unwrap();

    let Held::Loaded(loaded) = CacheMode::enabled(path.clone()).open(&origin).await.unwrap().cache
    else {
        panic!("a moved time does not invalidate")
    };
    assert!(
        loaded.index.diagnostics.iter().any(|d| *d.kind() == DiagnosticKind::CacheMtimeChanged),
        "{:?}",
        loaded.index.diagnostics
    );
    let bound = CacheMode::enabled(path).with_strict_identity(StrictIdentity::binding(true, false));
    assert!(matches!(
        bound.open(&origin).await,
        Err(Error::StrictIdentityUnmet { term: "time", .. })
    ));
}

/// **A query succeeds only once the block it stopped inside has passed its
/// check.** A warm query over a single-block `.xz` under a budget too small
/// for the block reads its table's rows out of the block's middle, so no read
/// reaches the block's end, where `pgdt_xz_seek` compares the check; the run's end
/// compares it instead (`SourceWatch::finish`). The map comes from the intact
/// file, and only the stored check is then changed, so every row is right and
/// the stream still ends in the check's failure.
#[tokio::test]
async fn a_query_stopping_inside_a_block_fails_on_the_block_s_check() {
    let compressed = xz_compress_single_block(&edge_cases());
    let dir = tempfile::tempdir().unwrap();
    let mode = CacheMode::enabled(dir.path().join("single_block.xz.pgdt"));
    let intact = CompressedFileSource::open(compressed.path()).unwrap();
    let index = intact.compression_index().unwrap();
    map_file(
        mode.open_source(Arc::new(intact), &pgdt_io::Holdings::new()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::default(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    // Where the block's check sits is `pgdt_xz_seek`'s to say, `pgdt_io::SeekTable`
    // giving only plaintext ranges.
    let file = std::fs::File::open(compressed.path()).unwrap();
    let walked = pgdt_xz_seek::walk(&file).unwrap();
    let block = &walked.blocks[0];
    let at = usize::try_from(block.compressed_offset + block.total_size() - 1).unwrap();
    let mut bytes = std::fs::read(compressed.path()).unwrap();
    bytes[at] ^= 0xFF;
    std::fs::write(compressed.path(), bytes).unwrap();

    let xz = CompressedFileSource::open(compressed.path()).unwrap();
    let options = QueryOptions::default();
    let replay = Parallelism::Serial { memory_bytes: Some(index.largest_pallet() - 1) };
    let cold = Cold { cache: mode, replay, ..Cold::default() };
    let stream = cold.stream(Arc::new(xz), "public.widgets", options).await.unwrap();
    let items: Vec<_> = stream.expect("the dump holds the table").collect().await;
    let (last, rows) = items.split_last().expect("the stream yields");
    assert!(rows.iter().all(Result::is_ok) && !rows.is_empty(), "{items:?}");
    assert!(
        matches!(&last, Err(error) if matches!(error.codec_cause(), Some(pgdt_xz_seek::Error::BlockCheckFailed { .. }))),
        "the run must end on the block's check: {last:?}"
    );
}

/// The persisted format version and the digest of every fixture's persisted
/// index it was pinned beside, re-pinned together
/// (`persisted_index_is_pinned_to_the_format_version`).
const PERSISTED_INDEX: (u32, u64) = (135, 15_238_644_864_860_982_097);

/// **Every fixture's persisted [`DumpIndex`](pgdt_model::DumpIndex)
/// digests to the value pinned beside `CACHE_FORMAT_VERSION`.** A cache saved
/// by a build that parsed or gathered the same input into other bytes answers
/// as that build did, so any change to what a save writes for an unchanged
/// dump is a persisted reshape that bumps the version
/// (`docs/design/decisions.md`, "D22"); this fails until it is bumped and the
/// digest re-pinned. A regenerated or added fixture moves the digest with no
/// change to any parse, and is re-pinned alone.
///
/// The bytes are the index exactly as a save encodes it — spans with
/// their bodies and text, `scanned_through`, metadata, roles, tablespaces and
/// every block's statistics — and nothing else the file holds: the source's
/// identity, its size and the calendar are the envelope's, and observed
/// rather than parsed. So no list of persisted fields is kept to drift from
/// the types. One fixed setting maps every file: the serial path, the default
/// chunk and the line bound, every table and column at the data level but a column
/// holding a field PostgreSQL refuses (`common::sweep_request`), no cache. It sees only
/// what the fixtures exercise, as `golden_order_is_pinned_to_the_format_version`
/// does; a digest of the preamble alone would see less, the statistics and
/// the data spans being persisted beside it.
///
/// FNV-1a over each file's path under the fixture tree, in sorted order — the
/// hand-written `edge_cases.sql` among them, under the label
/// `tests/data/edge_cases.sql` the pin was taken with — then the length and
/// bytes of its encoded index.
#[tokio::test]
async fn persisted_index_is_pinned_to_the_format_version() {
    fn fnv(hash: &mut u64, bytes: &[u8]) {
        for byte in bytes {
            *hash ^= u64::from(*byte);
            *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    let root = common::fixtures_root();
    let mut files: Vec<(String, PathBuf)> = common::all_fixtures()
        .into_iter()
        .map(|path| {
            let name = path.strip_prefix(&root).unwrap().to_string_lossy().into_owned();
            (name, path)
        })
        .collect();
    files.push(("tests/data/edge_cases.sql".to_owned(), edge_cases()));
    files.sort();
    let mut digest = 0xcbf2_9ce4_8422_2325u64;
    for (name, path) in &files {
        let local_file = LocalFileSource::open(path).unwrap();
        let holdings = local_file.holdings().clone();
        let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
        let request = common::sweep_request(path);
        let run = map_file(
            CacheMode::DISABLED.open_source(Arc::clone(&source), &holdings).await.unwrap(),
            ReadOptions::default(),
            &arranged(1),
            PostgresInvalidValues::Default,
            &request,
            &CancellationToken::new(),
        )
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(run.interrupted.is_none(), "{name}");
        let bytes = bincode::serde::encode_to_vec(&run.index, bincode::config::standard()).unwrap();
        fnv(&mut digest, name.as_bytes());
        fnv(&mut digest, &(bytes.len() as u64).to_le_bytes());
        fnv(&mut digest, &bytes);
    }
    // A floor, not a count: six majors of every schema's flag sets.
    assert!(files.len() > 250, "only {} fixtures mapped", files.len());
    assert_eq!(
        (CACHE_FORMAT_VERSION, digest),
        PERSISTED_INDEX,
        "what a cache persists for the fixtures moved, or CACHE_FORMAT_VERSION did: bump \
         CACHE_FORMAT_VERSION if the same dump now saves other bytes, then re-pin both here"
    );
}

/// What a save writes, read against the encoding it is held to: the cache's
/// own unit tests until the crates were carved, here because a statistics
/// fixture's index is `map_file`'s to build.
mod encoding {
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::Arc;

    use pgdt_core::Error;
    use pgdt_dump::ReadOptions;
    use pgdt_dump::cache::{CacheMode, CacheStatus, Held, Unusable};
    use pgdt_dump::internal::{
        CACHE_MAGIC, CacheFile, CacheFileRef, ContainerKind, SourceIdentity, StreamIndex,
        read_cache_file, write_cache_file,
    };
    use pgdt_dump::internal::{load, save};
    use pgdt_fixtures::arranged;
    use pgdt_io::{
        ByteRangeSource, CompressedFileSource, CompressionIndex, LocalFileSource, Origin,
    };
    use pgdt_mapping::map_file;
    use pgdt_mapping::statistics::StatisticsRequest;
    use pgdt_model::PostgresInvalidValues;
    use pgdt_model::{BoundsSet, CACHE_FORMAT_VERSION, DataBlock, SpanBody, calendar_end};
    use tokio_util::sync::CancellationToken;

    /// Real `pg_dump` output whose columns gather bounds and dictionaries.
    fn statistics_fixture() -> PathBuf {
        pgdt_fixtures::statistics_fixture(16, "default")
    }

    /// Streaming changed where the bytes go, not what they are: a save of a
    /// whole map writes, behind the cache's header, exactly what the owned
    /// [`CacheFile`] encodes to in one buffer, for a
    /// plain source and for a compressed one carrying its seek table, with
    /// statistics gathered — and reads back through the reader as the index it
    /// wrote. The same file cut short reads as [`Unusable::Unreadable`] —
    /// ours, so overwritable — never as an I/O error, and cut inside its magic
    /// as not a pgdt cache.
    #[tokio::test]
    async fn a_save_writes_the_bytes_the_whole_file_encodes_to() {
        let dir = tempfile::tempdir().unwrap();
        let compressed = dir.path().join("default.sql.xz");
        let out = Command::new("xz")
            .args(["--block-size=65536", "-c"])
            .arg(statistics_fixture())
            .output()
            .expect("`xz` is not runnable, so this test cannot build its fixture; install it.");
        assert!(out.status.success(), "xz failed: {}", String::from_utf8_lossy(&out.stderr));
        std::fs::write(&compressed, &out.stdout).unwrap();

        let plain = LocalFileSource::open(statistics_fixture()).unwrap();
        let xz = CompressedFileSource::open(&compressed).unwrap();
        let plain_holdings = plain.holdings().clone();
        let sources: [(&str, Arc<dyn ByteRangeSource>, _); 2] = [
            ("plain", Arc::new(plain), plain_holdings),
            ("xz", Arc::new(xz), pgdt_io::Holdings::new()),
        ];
        for (name, source, holdings) in sources {
            let run = map_file(
                CacheMode::DISABLED.open_source(Arc::clone(&source), &holdings).await.unwrap(),
                ReadOptions::default(),
                &arranged(1),
                PostgresInvalidValues::Default,
                &StatisticsRequest::default(),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
            assert!(
                run.index.spans.iter().any(|span| matches!(
                    &span.body,
                    SpanBody::Data(DataBlock::Rows(block)) if block.record.statistics.as_ref().is_some_and(
                        |statistics| statistics.columns.iter().flatten().any(|column| {
                            column.listed_groups(BoundsSet::Primary).is_some()
                                && column.dictionary.is_some()
                        })
                    )
                )),
                "{name}: the encoding under test must carry statistics"
            );
            assert_eq!(source.compression_index().is_some(), name == "xz");

            let path = dir.path().join(format!("{name}.pgdt"));
            save(&path, source.as_ref(), &run.index).await.unwrap();
            let whole = CacheFile {
                container_kind: ContainerKind::Plain,
                streams: StreamIndex::of_file(source.compression_index()),
                identity: SourceIdentity::observe(source.as_ref()).await.unwrap(),
                extent: source.extent().await.unwrap(),
                calendar_end: calendar_end(),
                index: run.index.clone(),
            };
            let bytes = std::fs::read(&path).unwrap();
            let opening = [&CACHE_MAGIC[..], &CACHE_FORMAT_VERSION.to_le_bytes()].concat();
            assert!(bytes.starts_with(&opening), "{name}");
            // The magic, the version, the cache's id and where its head is.
            let header = 8 + 4 + 8 + 1;
            let encoded = |file: &CacheFile| {
                bincode::serde::encode_to_vec(file, bincode::config::standard()).unwrap()
            };
            let written = &bytes[header..header + encoded(&whole).len()];
            assert!(written == encoded(&whole), "{name}: the streamed save's bytes");
            let Ok(Ok(read)) = read_cache_file(&path) else {
                panic!("{name}: the streamed save must read back");
            };
            // Diagnostics are not persisted, so the index is compared by its
            // encoding: what reads back encodes to what was written.
            assert!(encoded(&read) == written, "{name}: the file read back");

            std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
            assert!(
                matches!(
                    read_cache_file(&path),
                    Ok(Err(CacheStatus::Unusable(Unusable::Unreadable)))
                ),
                "{name}: a cache cut short is unreadable, not an I/O failure"
            );
            std::fs::write(&path, &bytes[..CACHE_MAGIC.len() - 1]).unwrap();
            assert!(
                matches!(
                    read_cache_file(&path),
                    Ok(Err(CacheStatus::Unusable(Unusable::NotACache)))
                ),
                "{name}: a file cut inside the magic never said it was a pgdt cache"
            );
        }
    }

    /// **A gzip cache carries its windows, and a source opened through it
    /// reads every pallet with them**: a metadata-level map over an index built
    /// in memory saves the windows beside the index; an open through the
    /// cache, its index settled before the source exists, re-reads each data
    /// block at the data level through the cache's own windows and
    /// saves over it, and the file read whole through the next open is the
    /// plaintext (`docs/design/decisions.md`, "D114").
    #[tokio::test]
    async fn a_gzip_cache_reads_its_pallets_through_its_own_windows() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().unwrap();
        let plaintext = std::fs::read(statistics_fixture()).unwrap();
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        // A flush ends a deflate block, so the member has boundaries to
        // checkpoint at whichever backend `flate2` is built over.
        for piece in plaintext.chunks(64 * 1024) {
            encoder.write_all(piece).unwrap();
            encoder.flush().unwrap();
        }
        let compressed = encoder.finish().unwrap();
        let dump = dir.path().join("default.sql.gz");
        std::fs::write(&dump, &compressed).unwrap();
        let index = pgdt_io::internal::gzip_indexed_in_memory(&compressed, 128 * 1024);
        assert!(index.pallet_count() > 2, "{} pallets", index.pallet_count());
        let mode = CacheMode::enabled(dir.path().join("default.sql.gz.pgdt"));

        let held = CompressedFileSource::with_index(&dump, CompressionIndex::Gzip(index)).unwrap();
        let run = map_file(
            mode.open_source(Arc::new(held), &pgdt_io::Holdings::new()).await.unwrap(),
            ReadOptions::default(),
            &arranged(1),
            PostgresInvalidValues::Default,
            &StatisticsRequest::METADATA,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert!(run.interrupted.is_none());

        let opened = mode.open(&Origin::local(&dump)).await.unwrap();
        assert!(matches!(&opened.cache, Held::Loaded(loaded) if loaded.is_complete()));
        let Some(CompressionIndex::Gzip(cached)) = opened.source.compression_index() else {
            panic!("a gzip source")
        };
        assert!(cached.has_windows(), "the cache's own windows");
        let run = map_file(
            opened,
            ReadOptions::default(),
            &arranged(2),
            PostgresInvalidValues::Default,
            &StatisticsRequest::DATA,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert!(run.interrupted.is_none());
        assert!(
            run.index.blocks().any(|block| block.record.statistics.is_some()),
            "re-read at data"
        );

        let opened = mode.open(&Origin::local(&dump)).await.unwrap();
        assert!(matches!(&opened.cache, Held::Loaded(loaded) if loaded.is_complete()));
        let read = opened.source.read_range(0, plaintext.len()).await.unwrap();
        assert_eq!(&read[..], &plaintext[..], "the plaintext through the saved-over cache");
        opened.source.complete_reads().await.unwrap();
    }

    /// **A cache counted under another calendar is refused, and one holding
    /// no count is not**: counts past a calendar's end are the calendar's, so
    /// a build whose calendar ends elsewhere reads none of them as current,
    /// while a map at the metadata level counted nothing to be wrong about
    /// (`docs/design/decisions.md`, "D96"). The refusal is ours, so a `parse`
    /// told it may overwrite the cache replaces it.
    #[tokio::test]
    async fn a_cache_counted_under_another_calendar_is_refused() {
        // A run's count is a block's, refused alike.
        let inserts = pgdt_fixtures::statistics_fixture(16, "inserts");
        for fixture in [statistics_fixture(), inserts] {
            let dir = tempfile::tempdir().unwrap();
            let dump = dir.path().join("dump.sql");
            std::fs::copy(&fixture, &dump).unwrap();
            let local_file = LocalFileSource::open(&dump).unwrap();
            let holdings = local_file.holdings().clone();
            let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
            let mode = CacheMode::enabled(dir.path().join("scratch.pgdt"));

            let data = map_file(
                mode.open_source(Arc::clone(&source), &holdings).await.unwrap(),
                ReadOptions::default(),
                &arranged(1),
                PostgresInvalidValues::Default,
                &StatisticsRequest::DATA,
                &CancellationToken::new(),
            )
            .await
            .unwrap();
            let metadata = map_file(
                CacheMode::DISABLED.open_source(Arc::clone(&source), &holdings).await.unwrap(),
                ReadOptions::default(),
                &arranged(1),
                PostgresInvalidValues::Default,
                &StatisticsRequest::METADATA,
                &CancellationToken::new(),
            )
            .await
            .unwrap();

            let other = calendar_end() - 1;
            for (name, index, refused) in
                [("data", &data.index, true), ("metadata", &metadata.index, false)]
            {
                let path = dir.path().join(format!("{name}.pgdt"));
                let mut file = CacheFileRef {
                    container_kind: ContainerKind::Plain,
                    streams: Vec::new(),
                    identity: SourceIdentity::observe(source.as_ref()).await.unwrap(),
                    extent: source.extent().await.unwrap(),
                    calendar_end: other,
                    index,
                };
                write_cache_file(&path, &mut file, true).unwrap();
                let status = load(&path, source.as_ref()).await.unwrap();
                if refused {
                    let why =
                        Unusable::CalendarChanged { counted_under: other, build: calendar_end() };
                    assert_eq!(status, CacheStatus::Unusable(why.clone()), "{name}");
                    assert!(why.overwritable());
                    let message =
                        Error::CacheUnusable { path: path.clone(), unusable: why }.to_string();
                    assert!(
                        message.contains("262142-12-30") && message.contains("262142-12-31"),
                        "{message}"
                    );
                } else {
                    assert!(
                        matches!(&status, CacheStatus::Loaded(loaded) if loaded.is_complete()),
                        "{name}: {status:?}"
                    );
                }
            }
        }
    }
}
