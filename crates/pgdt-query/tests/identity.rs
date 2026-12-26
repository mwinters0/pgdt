//! Source identity while a run is in flight, and the strictness that decides
//! which weak signals bind (`docs/design/decisions.md`, "D20", "D21").
//!
//! **Nothing here races a rewrite against a scan.** A test that edited a file
//! while a scan read it would pin a schedule rather than a rule
//! (`docs/design/decisions.md`, "D73"), so the source a run is handed is what
//! moves: [`Shifting`] wraps a real one and answers a different identity from
//! a chosen observation onward, which is exactly what the library sees through
//! the trait. The one property that *is* about the filesystem — a file
//! replaced by rename leaving the open descriptor on the intact inode — is
//! tested against the filesystem, since nothing else can establish it.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use futures::StreamExt;
use pgdt_core::{Error, Result};
use pgdt_dump::cache::{
    CacheMode, CacheStatus, LoadedCache, OriginMatch, SourceWatch, StrictIdentity, WeakIdentity,
};
use pgdt_dump::{ReadOptions, ScanOptions, cache, preamble_only};
use pgdt_io::OwnedSource;
use pgdt_io::{BuiltOver, ByteRangeSource, Identity, LocalFileSource, Partitioning};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::DiagnosticKind;
use pgdt_query::{QueryOptions, ScanExtent};

mod common;
use common::{Cold, edge_cases, sandboxed_edge_cases as sandboxed};
use pgdt_fixtures::{arranged, remove_cache};
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;

/// A source whose identity moves under the run reading it: the first
/// `observations` answers about `modified` are the file's, and every one
/// after that reports the file a second later; its size is the file's. Reads are the real
/// file's unless [`Shifting::dropping`] asked otherwise, which is the point —
/// the bytes a run has already returned are exactly what a changed identity
/// condemns.
impl Shifting {
    /// It, paired with its file's owner.
    fn owned(self: &Arc<Self>) -> OwnedSource {
        OwnedSource::built(Arc::clone(&self.inner))
            .wrap(|_| Arc::clone(self) as _)
            .identified(Arc::clone(self) as _)
    }
}

struct Shifting {
    inner: Arc<LocalFileSource>,
    observations: usize,
    seen: AtomicUsize,
    /// Answer `None` for the modification time rather than a moving one — the
    /// source that cannot give the guarantee `StrictIdentity::time` asks for.
    silent: bool,
    /// Where a read is dropped in flight instead of returning bytes, the way
    /// a source whose wait is a request answers a cancellation
    /// (`docs/design/decisions.md`, "D26"). `None` for a source that always
    /// delivers, which is every other test here.
    dropping: Option<(u64, CancellationToken)>,
    /// Where the file is cut short: a read reaching past it fails as
    /// `LocalFileSource` fails a read past a truncation, with the short read's
    /// own error. `None` for a file of its whole length.
    cut: Option<u64>,
    /// Refuse [`ByteRangeSource::complete_reads`], as a compressed source
    /// refuses where a pallet its reads stopped inside fails its own check.
    refusing: bool,
}

impl Shifting {
    fn new(path: PathBuf, observations: usize) -> Self {
        Self {
            inner: Arc::new(LocalFileSource::open(path).unwrap()),
            observations,
            seen: AtomicUsize::new(0),
            silent: false,
            dropping: None,
            cut: None,
            refusing: false,
        }
    }

    fn silent(path: PathBuf) -> Self {
        Self { silent: true, ..Self::new(path, usize::MAX) }
    }

    /// The same moving identity, over a source that answers a cancellation by
    /// abandoning every read at or past `trip` — so the run ends through
    /// `pgdt_mapping`'s `cancelled_read` rather than through a polled check point.
    fn dropping(path: PathBuf, observations: usize, trip: u64, cancel: CancellationToken) -> Self {
        Self { dropping: Some((trip, cancel)), ..Self::new(path, observations) }
    }

    /// The same moving identity, over a file whose reads past `cut` fail —
    /// the error a truncation is first met as, which says nothing of one.
    fn cut(path: PathBuf, observations: usize, cut: u64) -> Self {
        Self { cut: Some(cut), ..Self::new(path, observations) }
    }

    /// An unmoving identity over a source whose reads, once completed, fail
    /// their own check.
    fn refusing(path: PathBuf) -> Self {
        Self { refusing: true, ..Self::new(path, usize::MAX) }
    }

    /// Whether this observation is past the point the identity moves. Counted
    /// on `modified`, which every identity observation makes exactly once.
    fn shifted(&self) -> bool {
        self.seen.load(Ordering::SeqCst) > self.observations
    }
}

impl ByteRangeSource for Shifting {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        if let Some((trip, cancel)) = &self.dropping
            && offset >= *trip
        {
            cancel.cancel();
            return Box::pin(std::future::ready(Err(Error::ScanCancelled {
                scanned_through: offset,
            })));
        }
        if let Some(cut) = self.cut
            && offset + len as u64 > cut
        {
            let short = std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "failed to fill whole buffer",
            );
            return Box::pin(std::future::ready(Err(Error::Io(short))));
        }
        self.inner.read_range(offset, len)
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<pgdt_io::Extent>> + Send + '_>> {
        self.inner.extent()
    }

    /// Forwarded so a scan through this wrapper is cut exactly as it would be
    /// through the file itself — the default declines to advise, and a source
    /// that declines is never split, so a dropped read would never reach a
    /// worker.
    fn partitions(&self, range: std::ops::Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        self.inner.partitions(range, chunk, budget)
    }

    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        let refusal = self.refusing.then(|| {
            Error::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "a pallet fails its check",
            ))
        });
        Box::pin(std::future::ready(refusal.map_or(Ok(()), Err)))
    }
}

impl Identity for Shifting {
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        Box::pin(async move {
            if self.silent {
                return Ok(None);
            }
            self.seen.fetch_add(1, Ordering::SeqCst);
            let real = self.inner.dump().identity().modified().await?;
            Ok(real.map(|t| if self.shifted() { t + Duration::from_secs(1) } else { t }))
        })
    }

    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        self.inner.dump().identity().stored_size()
    }
}

/// The three states the comparison has, at the level the library sees them.
#[tokio::test]
async fn a_watch_answers_the_identity_it_was_opened_on() {
    let source = LocalFileSource::open(edge_cases()).unwrap();
    let watch = SourceWatch::open(source.dump(), StrictIdentity::ADVISORY).await.unwrap();
    watch.check(source.dump()).await.expect("an unchanged source passes every check");

    // The first observation is the baseline, so the shift lands on the check.
    let shifting = Arc::new(Shifting::new(edge_cases(), 1)).owned();
    let watch = SourceWatch::open(shifting.dump(), StrictIdentity::ADVISORY).await.unwrap();
    let err =
        watch.check(shifting.dump()).await.expect_err("a moved identity is an error by default");
    let Error::SourceChangedWhileRead { differences } = &err else {
        panic!("the in-flight refusal, got {err:?}")
    };
    assert!(differences.contains("modification time"), "it says what moved: {differences}");
    let sentence = err.to_string();
    assert!(
        sentence.contains("while it was being read")
            && sentence.contains("nothing more was saved")
            && sentence.contains("no cache was removed"),
        "the sentence says what happened and what it cost: {sentence}"
    );

    // `none` is the only opt-out, and it makes the same condition a warning.
    let shifting = Arc::new(Shifting::new(edge_cases(), 1)).owned();
    let watch = SourceWatch::open(shifting.dump(), StrictIdentity::NONE).await.unwrap();
    watch.check(shifting.dump()).await.expect("`none` turns the abort into a diagnostic");
}

/// **A run whose source moves saves nothing and removes nothing.** The change
/// is noticed ahead of the save that would have banked the map, so what is
/// already at the cache path is still there, byte for byte
/// (`docs/design/decisions.md`, "D20").
#[tokio::test]
async fn an_aborted_run_leaves_the_cache_on_disk_exactly_as_it_was() {
    let (dir, dump) = sandboxed();
    let path = cache::colocated_path(&dump);

    // A real, complete cache to be preserved, written from an unmoving source.
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    map_file(
        CacheMode::enabled(&path).open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(!before.is_empty());

    // The load's observation only warns of a moved time, so a run whose
    // identity moves after the baseline aborts at the check ahead of its save.
    let shifting = Shifting::new(dump.clone(), 1);
    let err = map_file(
        CacheMode::enabled(&path).open_source(Arc::new(shifting).owned()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .expect_err("a run whose source moved underneath it does not finish");
    assert!(matches!(err, Error::SourceChangedWhileRead { .. }), "got {err:?}");
    assert_eq!(std::fs::read(&path).unwrap(), before, "the cache on disk is untouched");
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        2,
        "the dump and its cache, and no half-written file beside them"
    );
}

/// **What the run saved before the change was noticed stands**, which is why
/// the refusal says nothing *more* was saved: a cold run banks its
/// preamble, and the save the change is noticed at leaves that cache as it was
/// (`docs/design/decisions.md`, "D20").
#[tokio::test]
async fn an_aborted_run_leaves_its_own_earlier_save() {
    let (_dir, dump) = sandboxed();
    let path = cache::colocated_path(&dump);

    // The baseline and the first save's check see the file unmoved.
    let shifting = Shifting::new(dump.clone(), 2);
    let err = map_file(
        CacheMode::enabled(&path).open_source(Arc::new(shifting).owned()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .expect_err("a run whose source moved underneath it does not finish");
    assert!(matches!(err, Error::SourceChangedWhileRead { .. }), "got {err:?}");
    let left = cache::OfflineCache::new(&path).load().await.unwrap();
    let CacheStatus::Loaded(left) = left else { panic!("the first save stands, got {left:?}") };
    assert!(left.index.scanned_through > 0 && !left.is_complete(), "the prefix that save banked");
}

/// **A map reaching a plain file's end is saved once the reads that built it
/// are completed** ([`SourceWatch::finish`]): a cold parse, and a cold query,
/// whose source refuses to complete its reads fails with that refusal, and
/// the cache it leaves holds no complete map — of a dump with a trailer past
/// its last block, saved at the end the pass reaches; of one its last block
/// ends, which settles the query; and of one holding no block, which the
/// preamble's scan maps whole.
#[tokio::test]
async fn a_complete_map_is_saved_only_once_its_reads_are_completed() {
    let dir = tempfile::tempdir().unwrap();
    let ddl = "CREATE TABLE public.widgets (id integer);\n\n";
    let block = "COPY public.widgets (id) FROM stdin;\n1\n\\.\n";
    let trailed = format!("{ddl}{block}\nSELECT 1;\n");
    for (which, text) in [
        ("a trailer", trailed.as_str()),
        ("a block at the end", &format!("{ddl}{block}")),
        ("no block", ddl),
    ] {
        let dump = dir.path().join("dump.sql");
        std::fs::write(&dump, text).unwrap();
        let path = cache::colocated_path(&dump);
        for (reader, extent) in [
            ("a parse", None),
            ("a query", Some(ScanExtent::Full)),
            ("a query stopping early", Some(ScanExtent::UntilTargetSettled)),
        ] {
            // One settled ahead of the end reaches no complete map.
            if which == "a trailer" && extent == Some(ScanExtent::UntilTargetSettled) {
                continue;
            }
            remove_cache(&path);
            let refusing = Arc::new(Shifting::refusing(dump.clone())).owned();
            let mode = CacheMode::enabled(&path);
            let err = match extent {
                None => map_file(
                    mode.open_source(refusing).await.unwrap(),
                    ReadOptions::default(),
                    &arranged(1),
                    PostgresInvalidValues::Default,
                    &StatisticsRequest::METADATA,
                    &CancellationToken::new(),
                )
                .await
                .err(),
                Some(extent) => {
                    let cold = Cold { cache: mode, extent, ..Cold::default() };
                    cold.stream(refusing, "public.widgets", QueryOptions::default()).await.err()
                }
            };
            let err = err.unwrap_or_else(|| panic!("{reader} of {which} fails its check"));
            assert!(
                matches!(&err, Error::Io(e) if e.kind() == std::io::ErrorKind::InvalidData),
                "{reader} of {which}: {err:?}"
            );
            let left = cache::OfflineCache::new(&path).load().await.unwrap();
            assert!(
                !matches!(&left, CacheStatus::Loaded(loaded) if loaded.is_complete()),
                "{reader} of {which}: no complete map is left on disk"
            );
        }
    }
}

/// **A run that never saves is still checked, once, when it finishes.** A
/// disabled cache reaches no save at all, and a warm query answers wholly out
/// of the cache — the two cases the save's own check cannot cover.
#[tokio::test]
async fn a_run_that_saves_nothing_is_checked_when_it_finishes() {
    let (_dir, dump) = sandboxed();

    // `--cache none`: the load is not an observation (nothing is read), so
    // the baseline is the only one before the end-of-run check.
    let shifting = Shifting::new(dump.clone(), 1);
    let err = map_file(
        CacheMode::DISABLED.open_source(Arc::new(shifting).owned()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .expect_err("a disabled-cache run still says the file moved");
    assert!(matches!(err, Error::SourceChangedWhileRead { .. }), "got {err:?}");

    // A warm query: the map is complete, so pass 1 extends nothing and pass 2
    // replays out of the cache. The rows come out and the failure lands after
    // them, which is the most that is recoverable by then.
    let path = cache::colocated_path(&dump);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    map_file(
        CacheMode::enabled(&path).open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    let shifting = Arc::new(Shifting::new(dump.clone(), 1));
    let cold = Cold { cache: CacheMode::enabled(&path), ..Cold::default() };
    let stream = cold.stream(shifting.owned(), "public.widgets", QueryOptions::default()).await;
    let mut stream = stream.unwrap().expect("the dump holds the table");
    let mut rows = 0;
    let mut failure = None;
    while let Some(batch) = stream.next().await {
        match batch {
            Ok(batch) => rows += batch.num_rows(),
            Err(err) => failure = Some(err),
        }
    }
    assert!(rows > 0, "the rows are emitted before the run's last word");
    assert!(
        matches!(failure, Some(Error::SourceChangedWhileRead { .. })),
        "the warm query ends in the refusal, got {failure:?}"
    );

    // `preamble_only` over that same complete cache saves nothing either.
    let shifting = Shifting::new(dump.clone(), 1);
    let opened = CacheMode::enabled(&path).open_source(Arc::new(shifting).owned()).await.unwrap();
    let err = preamble_only(opened, &ScanOptions::default())
        .await
        .expect_err("a preamble-only run over a complete cache is checked too");
    assert!(matches!(err, Error::SourceChangedWhileRead { .. }), "got {err:?}");
}

/// **A run ended by a dropped read is checked too.** The interrupt arriving
/// by another door is still an interrupt (`pgdt_mapping`'s `cancelled_read`), and the
/// two arms that catch one leave `map_file` by the one exit the polled path
/// takes, which asks the source itself. Under
/// `--cache none` there is no save to inherit the question from, which is
/// the case this pins; with a cache enabled the save asks it anyway, except
/// in the prepass, which saves nothing at all
/// (`tests/map_file.rs`'s `a_dropped_read_inside_the_prepass_banks_and_writes_nothing`).
///
/// Both arms, because only one of them is reachable at a time: a read the
/// mapping pass makes itself is caught at a check point of its own, so what
/// unwinds out of it is a read the **leader** dispatched. That wants a source
/// advising a partitioning, which is why the second half wraps one that
/// forwards `partitions`.
#[tokio::test]
async fn a_run_ended_by_a_dropped_read_is_checked_too() {
    let (_dir, dump) = sandboxed();

    // Every read of the run drops, so the interrupt lands on the prepass's
    // first one: the token is the run's, announced past the open, whose own
    // read drops for nothing. The identity moves from the run's first look.
    let cancel = CancellationToken::new();
    let mut opened = CacheMode::DISABLED
        .open_source(LocalFileSource::open(&dump).unwrap().into())
        .await
        .unwrap();
    opened.source = Arc::new(Shifting::dropping(dump, 0, 0, cancel.clone())).owned();

    let err = map_file(
        opened,
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &cancel,
    )
    .await
    .expect_err("a dropped prepass read still says the file moved");
    assert!(matches!(err, Error::SourceChangedWhileRead { .. }), "got {err:?}");

    // And a read the leader dispatched, which unwinds out of the mapping pass
    // rather than being caught inside it. One `COPY` block, the trip on its
    // first data byte — which is the leader's own first read.
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("wide.sql");
    let mut file = b"COPY public.t (a) FROM stdin;\n".to_vec();
    let data_offset = file.len() as u64;
    for i in 0..2000 {
        file.extend_from_slice(format!("{i}\n").as_bytes());
    }
    file.extend_from_slice(b"\\.\n\nSELECT 1;\n");
    std::fs::write(&dump, &file).unwrap();
    let cancel = CancellationToken::new();
    let shifting = Shifting::dropping(dump, 1, data_offset, cancel.clone());
    let options = ReadOptions::default().with_chunk_size(64);
    let err = map_file(
        CacheMode::DISABLED.open_source(Arc::new(shifting).owned()).await.unwrap(),
        options,
        &arranged(4),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &cancel,
    )
    .await
    .expect_err("a dropped region read still says the file moved");
    assert!(matches!(err, Error::SourceChangedWhileRead { .. }), "got {err:?}");
}

/// **A run that fails is checked before its failure is reported.** A file cut
/// short or rewritten under a run is often first met as a read that comes up
/// short or bytes that do not parse, and that error names the symptom; the
/// identity re-read in its place names the change. So each entry point that
/// watches its source says the file changed — the mapping pass, the preamble,
/// and a warm query's replay, serial and partitioned — while a failure over an
/// unmoved source, or under `none`, is reported as it was
/// (`docs/design/decisions.md`, "D21").
#[tokio::test]
async fn a_failing_read_is_checked_before_it_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("cut.sql");
    // A preamble past what an archive's open reads of a file's start, so the
    // open reads whole and the preamble's read is the one cut short.
    let mut file = "-- a comment ahead of the table's rows\n".repeat(30).into_bytes();
    let preamble = file.len() as u64;
    file.extend_from_slice(b"COPY public.t (a) FROM stdin;\n");
    let cut = file.len() as u64 + 1000;
    for i in 0..2000 {
        file.extend_from_slice(format!("{i}\n").as_bytes());
    }
    file.extend_from_slice(b"\\.\n\nSELECT 1;\n");
    std::fs::write(&dump, &file).unwrap();
    let options =
        ScanOptions { read: ReadOptions::default().with_chunk_size(64), ..ScanOptions::default() };
    let changed = |err: &Error| matches!(err, Error::SourceChangedWhileRead { .. });
    let short =
        |err: &Error| matches!(err, Error::Io(e) if e.kind() == std::io::ErrorKind::UnexpectedEof);

    // `--cache none` observes nothing but the baseline before the read that
    // fails, so the re-check is the first to see the move.
    let map = |source: Shifting, cache: CacheMode| async move {
        map_file(
            cache.open_source(Arc::new(source).owned()).await.unwrap(),
            options.read,
            &arranged(1),
            PostgresInvalidValues::Default,
            &StatisticsRequest::METADATA,
            &CancellationToken::new(),
        )
        .await
    };
    let err = map(Shifting::cut(dump.clone(), 1, cut), CacheMode::DISABLED).await.unwrap_err();
    assert!(changed(&err), "the mapping pass names the change: {err:?}");
    let err =
        map(Shifting::cut(dump.clone(), usize::MAX, cut), CacheMode::DISABLED).await.unwrap_err();
    assert!(short(&err), "an unmoved source's failure is its own: {err:?}");
    let none = CacheMode::DISABLED.with_strict_identity(StrictIdentity::NONE);
    let err = map(Shifting::cut(dump.clone(), 1, cut), none).await.unwrap_err();
    assert!(short(&err), "`none` reports the failure, the move a warning: {err:?}");

    let cut_short = Arc::new(Shifting::cut(dump.clone(), 1, preamble - 10));
    let opened = CacheMode::DISABLED.open_source(cut_short.owned()).await.unwrap();
    let err = preamble_only(opened, &options).await.unwrap_err();
    assert!(changed(&err), "the preamble names the change: {err:?}");

    // A warm query: the map is complete, so every read is the replay's. The
    // baseline and the load are the two observations before it fails.
    let path = cache::colocated_path(&dump);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    map_file(
        CacheMode::enabled(&path).open_source(source.clone()).await.unwrap(),
        options.read,
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let last = |mut stream: pgdt_query::TableStream<'static>| async move {
        let mut failure = None;
        while let Some(batch) = stream.next().await {
            if let Err(err) = batch {
                failure = Some(err);
            }
        }
        failure
    };
    let cold = Cold { scan: options, cache: CacheMode::enabled(&path), ..Cold::default() };
    let shifting = Arc::new(Shifting::cut(dump.clone(), 2, cut));
    let stream = cold.stream(shifting.owned(), "public.t", QueryOptions::default()).await.unwrap();
    let failure = last(stream.expect("the dump holds the table")).await.expect("the replay fails");
    assert!(changed(&failure), "the replay names the change: {failure:?}");

    let shifting = Arc::new(Shifting::cut(dump.clone(), 2, cut));
    let plan =
        cold.plan(shifting.owned(), "public.t", QueryOptions::default()).await.unwrap().unwrap();
    let mut failures = Vec::new();
    for partition in 0..plan.len() {
        failures.extend(last(plan.stream(partition, cold.max_rows)).await);
    }
    assert!(
        !failures.is_empty() && failures.iter().all(changed),
        "each failing sub-stream names the change: {failures:?}"
    );
}

/// **The check reads the descriptor, not the path**, which is what makes it
/// the right analogue of a remote precondition rather than merely the
/// available one: a dump replaced by rename leaves the open source reading the
/// intact inode it opened, and nothing about that run is wrong.
#[tokio::test]
async fn a_dump_replaced_by_rename_under_an_open_source_is_not_a_change() {
    let (dir, dump) = sandboxed();
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());

    // A different file of a different length, renamed over the dump's name
    // while the source above holds the original open.
    let replacement = dir.path().join("replacement");
    std::fs::write(&replacement, b"-- an entirely different dump\n").unwrap();
    std::fs::rename(&replacement, &dump).unwrap();

    let run = map_file(
        CacheMode::enabled(cache::colocated_path(&dump)).open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .expect("the descriptor still reads the file this run opened");
    assert!(run.index.blocks().next().is_some(), "it read the dump, not the replacement");
}

/// Seconds and nanoseconds since the Unix epoch, as
/// `Error::StrictIdentityUnmet` spells a modification time, which is
/// what `date -d @<n>` takes.
fn epoch_stamp(t: SystemTime) -> String {
    let since = t.duration_since(std::time::UNIX_EPOCH).unwrap();
    format!("{}.{:09}", since.as_secs(), since.subsec_nanos())
}

/// `--strict-identity=time` promotes the advisory modification-time
/// diagnostic to a refusal, and **absence is a failure under it**: a source
/// that offers no modification time cannot give the guarantee that was asked
/// for, and silence is what strict identity exists to refuse. Either way the
/// clause names what it *saw* — the times compared, or which side is silent —
/// so the refusal can be checked against the file without a second run.
#[tokio::test]
async fn strict_time_refuses_a_moved_mtime_and_a_missing_one() {
    let (_dir, dump) = sandboxed();
    let path = cache::colocated_path(&dump);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let recorded = std::fs::metadata(&dump).unwrap().modified().unwrap();
    map_file(
        CacheMode::enabled(&path).open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    let future = SystemTime::now() + Duration::from_secs(3600);
    std::fs::File::options().write(true).open(&dump).unwrap().set_modified(future).unwrap();
    let moved = std::fs::metadata(&dump).unwrap().modified().unwrap();

    // Strict first: a run that reads the cache saves it again, recording the
    // mtime it now sees, so the advisory case would otherwise settle the very
    // difference the strict one is about.
    let strict =
        CacheMode::enabled(&path).with_strict_identity(StrictIdentity::binding(true, false));
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let err =
        strict.open_source(source.clone()).await.expect_err("`time` binds the modification time");
    let Error::StrictIdentityUnmet { unmet, .. } = &err else {
        panic!("the strict refusal, got {err:?}")
    };
    assert!(unmet.contains("has moved since"), "it says which way it failed: {unmet}");
    assert!(
        unmet.contains(&epoch_stamp(recorded)) && unmet.contains(&epoch_stamp(moved)),
        "it names the time the cache recorded and the one the source now reports: {unmet}"
    );

    // The default reads it: the mtime is advisory and the map is reused.
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    map_file(
        CacheMode::enabled(&path).open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .expect("an mtime is too weak to invalidate a cache by default");

    // A source with no modification time at all: the cache it wrote records
    // none, the live source offers none, and `time` refuses both silences.
    let (_dir, dump) = sandboxed();
    let path = cache::colocated_path(&dump);
    let silent = Shifting::silent(dump.clone());
    map_file(
        CacheMode::enabled(&path).open_source(Arc::new(silent).owned()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let silent = Shifting::silent(dump);
    let err = CacheMode::enabled(&path)
        .with_strict_identity(StrictIdentity::binding(true, false))
        .open_source(Arc::new(silent).owned())
        .await
        .expect_err("absence is a failure under a selected term");
    let Error::StrictIdentityUnmet { unmet, .. } = &err else {
        panic!("the strict refusal, got {err:?}")
    };
    assert!(unmet.contains("modification time to compare"), "it names the silence: {unmet}");
    assert!(
        unmet.contains("neither it nor the source"),
        "with both sides silent it says so rather than blaming one: {unmet}"
    );

    // Silence on *one* side: a cache written from a source that had an mtime,
    // read back through one that offers none. The clause says which side went
    // quiet and names the time the other one has.
    let (_dir, dump) = sandboxed();
    let path = cache::colocated_path(&dump);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let recorded = std::fs::metadata(&dump).unwrap().modified().unwrap();
    map_file(
        CacheMode::enabled(&path).open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let silent = Shifting::silent(dump);
    let err = CacheMode::enabled(&path)
        .with_strict_identity(StrictIdentity::binding(true, false))
        .open_source(Arc::new(silent).owned())
        .await
        .expect_err("a source that has gone silent cannot give the guarantee either");
    let Error::StrictIdentityUnmet { unmet, .. } = &err else {
        panic!("the strict refusal, got {err:?}")
    };
    assert!(
        unmet.contains("the source carries no modification time")
            && unmet.contains(&epoch_stamp(recorded)),
        "it names the silent side and the time the other one kept: {unmet}"
    );
}

/// `location` binds where a source was fetched from, and a local cache
/// records no origin — so selecting it changes nothing here, which is a
/// property to pin rather than a gap to apologize for.
#[tokio::test]
async fn location_binds_nothing_on_a_local_source() {
    let (_dir, dump) = sandboxed();
    let path = cache::colocated_path(&dump);
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    map_file(
        CacheMode::enabled(&path).open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    let future = SystemTime::now() + Duration::from_secs(3600);
    std::fs::File::options().write(true).open(&dump).unwrap().set_modified(future).unwrap();
    let source = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    map_file(
        CacheMode::enabled(&path)
            .with_strict_identity(StrictIdentity::binding(false, true))
            .open_source(source.clone())
            .await
            .unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .expect("`location` alone binds nothing a local source has");
}

// ---------------------------------------------------------------------------
// A source that was fetched from somewhere (`docs/design/decisions.md`, "D87"
// and "D21")
// ---------------------------------------------------------------------------

/// A dump that reports having been fetched from an origin, with a stated
/// entity tag, so the identity rules below are pinned here with no server in
/// the way. The bytes and the stored size are a real local file's throughout,
/// which is what keeps the *refusing* half of identity out of these tests.
#[derive(Clone)]
struct Fetched {
    file: OwnedSource,
    origin: String,
    etag: Option<String>,
    /// What `modified` answers, so a test can make the modification time
    /// agree while the tag does not.
    modified: Option<SystemTime>,
}

impl Fetched {
    fn new(path: &std::path::Path, origin: &str, etag: Option<&str>) -> Self {
        Self {
            file: LocalFileSource::open(path).unwrap().into(),
            origin: origin.to_string(),
            etag: etag.map(ToOwned::to_owned),
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_784_764_800)),
        }
    }

    /// The file, identified as this says.
    fn owned(&self) -> OwnedSource {
        self.file.identified(Arc::new(self.clone()))
    }
}

impl Identity for Fetched {
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        Box::pin(async move { Ok(self.modified) })
    }

    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        self.file.dump().identity().stored_size()
    }

    fn remote_identity(&self) -> Option<pgdt_io::RemoteIdentity> {
        Some(pgdt_io::RemoteIdentity::new(self.origin.clone(), self.etag.clone()))
    }
}

/// Map `dump` through `source`, saving to `path` under `strict`: the open and
/// the pass, either refusing.
async fn mapped(source: OwnedSource, path: &std::path::Path, strict: StrictIdentity) -> Result<()> {
    let opened = CacheMode::enabled(path).with_strict_identity(strict).open_source(source).await?;
    map_file(
        opened,
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .map(drop)
}

/// A cache written for one origin and read against another is **advisory**:
/// the map loads, and the difference is a warning
/// (`docs/design/decisions.md`, "D87"). The same stored size is
/// what makes the case reachable at all — two same-named dumps of equal size
/// from different hosts is exactly the collision the derived cache path
/// admits.
#[tokio::test]
async fn a_cache_written_for_another_origin_loads_with_a_warning() {
    let (_dir, dump) = sandboxed();
    let path = cache::colocated_path(&dump);
    let here = Fetched::new(&dump, "https://one.example/koji.dump", Some("\"abc\""));
    mapped(here.owned(), &path, StrictIdentity::ADVISORY).await.unwrap();

    let elsewhere = Fetched::new(&dump, "https://two.example/koji.dump", Some("\"abc\""));
    let status = pgdt_dump::internal::load(&path, elsewhere.owned().dump()).await.unwrap();
    let CacheStatus::Loaded(LoadedCache {
        origin,
        weak,
        index,
        extent: pgdt_io::Extent::Exact(total_size),
        ..
    }) = status
    else {
        panic!("an origin difference must not invalidate the cache, got {status:?}")
    };
    assert!(index.is_complete(total_size));
    assert_eq!(weak, WeakIdentity::Agrees, "the entity tag is unchanged");
    let OriginMatch::Differs { cached, live } = origin else {
        panic!("the two origins differ, got {origin:?}")
    };
    assert_eq!(cached.as_deref(), Some("https://one.example/koji.dump"));
    assert_eq!(live.as_deref(), Some("https://two.example/koji.dump"));

    // And the advisory answer reaches a scan as a diagnostic rather than
    // stopping it.
    let run = map_file(
        CacheMode::enabled(&path).open_source(elsewhere.owned()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &CancellationToken::new(),
    )
    .await
    .expect("advisory by default");
    assert!(
        run.index.diagnostics.iter().any(|d| *d.kind() == DiagnosticKind::CacheOriginChanged),
        "{:?}",
        run.index.diagnostics
    );
}

/// `--strict-identity=location` promotes that diagnostic to a refusal, and the
/// refusal names both origins rather than only the verdict.
#[tokio::test]
async fn location_refuses_a_cache_written_for_another_origin() {
    let (_dir, dump) = sandboxed();
    let path = cache::colocated_path(&dump);
    let here = Fetched::new(&dump, "https://one.example/koji.dump", Some("\"abc\""));
    mapped(here.owned(), &path, StrictIdentity::ADVISORY).await.unwrap();

    let elsewhere = Fetched::new(&dump, "https://two.example/koji.dump", Some("\"abc\""));
    let err =
        mapped(elsewhere.owned(), &path, StrictIdentity::binding(false, true)).await.unwrap_err();
    let Error::StrictIdentityUnmet { term, unmet, .. } = &err else {
        panic!("`location` refuses a differing origin, got {err:?}")
    };
    assert_eq!(*term, "location");
    assert!(unmet.contains("one.example"), "{unmet}");
    assert!(unmet.contains("two.example"), "{unmet}");
}

/// A cache written for a source that was fetched from nowhere, read against
/// one that was, differs in origin — one side records none, which is a
/// statement rather than silence (D87).
#[tokio::test]
async fn a_local_cache_read_over_a_fetched_source_differs_in_origin() {
    let (_dir, dump) = sandboxed();
    let path = cache::colocated_path(&dump);
    let local = LocalFileSource::open(&dump).unwrap();
    mapped(pgdt_io::OwnedSource::built(Arc::new(local)), &path, StrictIdentity::ADVISORY)
        .await
        .unwrap();

    let fetched = Fetched::new(&dump, "https://one.example/koji.dump", Some("\"abc\""));
    let status = pgdt_dump::internal::load(&path, fetched.owned().dump()).await.unwrap();
    let CacheStatus::Loaded(LoadedCache {
        origin,
        index,
        extent: pgdt_io::Extent::Exact(total_size),
        ..
    }) = status
    else {
        panic!("still usable, got {status:?}")
    };
    assert!(index.is_complete(total_size));
    assert_eq!(
        origin,
        OriginMatch::Differs {
            cached: None,
            live: Some("https://one.example/koji.dump".to_string())
        }
    );
}

/// A strong entity tag is the strongest of the modification signals, so where
/// both sides carry one it settles the question — here saying the object
/// changed while the modification time says it did not
/// (`docs/design/decisions.md`, "D21").
#[tokio::test]
async fn an_entity_tag_that_differs_outranks_a_modification_time_that_agrees() {
    let (_dir, dump) = sandboxed();
    let path = cache::colocated_path(&dump);
    let first = Fetched::new(&dump, "https://one.example/koji.dump", Some("\"abc\""));
    mapped(first.owned(), &path, StrictIdentity::ADVISORY).await.unwrap();

    // Same origin, same `Last-Modified`, a tag the server has changed.
    let second = Fetched::new(&dump, "https://one.example/koji.dump", Some("\"def\""));
    let status = pgdt_dump::internal::load(&path, second.owned().dump()).await.unwrap();
    let CacheStatus::Loaded(LoadedCache {
        weak,
        origin,
        index,
        extent: pgdt_io::Extent::Exact(total_size),
        ..
    }) = status
    else {
        panic!("a tag difference must not invalidate the cache, got {status:?}")
    };
    assert!(index.is_complete(total_size));
    assert_eq!(origin, OriginMatch::Agrees);
    assert_eq!(
        weak,
        WeakIdentity::TagDiffers { cached: "\"abc\"".to_string(), live: "\"def\"".to_string() }
    );

    let err =
        mapped(second.owned(), &path, StrictIdentity::binding(true, false)).await.unwrap_err();
    let Error::StrictIdentityUnmet { term, unmet, .. } = &err else {
        panic!("`time` binds the entity tag too, got {err:?}")
    };
    assert_eq!(*term, "time");
    assert!(unmet.contains("entity tag"), "{unmet}");
}

/// Where either side carries no tag, the modification time is what is left —
/// so a source whose server stopped sending tags is still compared rather
/// than being treated as silent.
#[tokio::test]
async fn a_missing_entity_tag_falls_back_to_the_modification_time() {
    let (_dir, dump) = sandboxed();
    let path = cache::colocated_path(&dump);
    let tagged = Fetched::new(&dump, "https://one.example/koji.dump", Some("\"abc\""));
    mapped(tagged.owned(), &path, StrictIdentity::ADVISORY).await.unwrap();

    let mut untagged = Fetched::new(&dump, "https://one.example/koji.dump", None);
    let status = pgdt_dump::internal::load(&path, untagged.owned().dump()).await.unwrap();
    assert!(
        matches!(&status, CacheStatus::Loaded(LoadedCache { weak: WeakIdentity::Agrees, .. })),
        "the two `Last-Modified`s agree, got {status:?}"
    );

    untagged.modified = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_784_768_400));
    let status = pgdt_dump::internal::load(&path, untagged.owned().dump()).await.unwrap();
    assert!(
        matches!(
            &status,
            CacheStatus::Loaded(LoadedCache { weak: WeakIdentity::Differs { .. }, .. })
        ),
        "the times differ, got {status:?}"
    );
}

/// A weak entity tag states equivalent content rather than the same bytes, so
/// **it gives way to `Last-Modified` wherever either side states one**, and
/// counts only where neither does — there showing a change, a `W/` set aside,
/// and never confirming one (`SourceIdentity::weak_against`).
#[tokio::test]
async fn a_weak_entity_tag_decides_only_where_no_modification_time_is_stated() {
    let (_dir, dump) = sandboxed();
    let path = cache::colocated_path(&dump);
    let origin = "https://one.example/koji.dump";
    let weak = |tag: &str, modified: Option<SystemTime>| {
        let mut source = Fetched::new(&dump, origin, Some(tag));
        source.modified = modified;
        source
    };
    let then = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_784_764_800));
    let later = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_784_768_400));
    let weak_of = |source: Fetched| {
        let path = path.clone();
        async move {
            match pgdt_dump::internal::load(&path, source.owned().dump()).await.unwrap() {
                CacheStatus::Loaded(LoadedCache { weak, .. }) => weak,
                other => panic!("a weak difference never invalidates the cache, got {other:?}"),
            }
        }
    };

    mapped(weak("W/\"abc\"", then).owned(), &path, StrictIdentity::ADVISORY).await.unwrap();
    assert_eq!(
        weak_of(weak("W/\"def\"", then)).await,
        WeakIdentity::Agrees,
        "the `Last-Modified`s agree, and a weak tag does not outrank them"
    );
    assert!(
        matches!(weak_of(weak("W/\"abc\"", later)).await, WeakIdentity::Differs { .. }),
        "a moved `Last-Modified` is not answered by a weak tag that agrees"
    );
    assert!(
        matches!(
            weak_of(weak("W/\"abc\"", None)).await,
            WeakIdentity::Absent { cached: Some(_), live: None }
        ),
        "one side stating a `Last-Modified` leaves the weak tag undeciding"
    );

    mapped(weak("W/\"abc\"", None).owned(), &path, StrictIdentity::ADVISORY).await.unwrap();
    assert_eq!(
        weak_of(weak("W/\"def\"", None)).await,
        WeakIdentity::TagDiffers { cached: "W/\"abc\"".to_string(), live: "W/\"def\"".to_string() },
        "with no `Last-Modified` on either side, a weak tag that differs shows a change"
    );
}

/// A weak entity tag **can show a change and never confirm one**: tags equal
/// once a `W/` is set aside, where either is weak and neither side states a
/// `Last-Modified`, are `Unconfirmed` — refused under `time`, naming the weak
/// tag, and silent under the default (`SourceIdentity::weak_against`).
#[tokio::test]
async fn an_equal_weak_entity_tag_confirms_nothing() {
    let (_dir, dump) = sandboxed();
    let path = cache::colocated_path(&dump);
    let origin = "https://one.example/koji.dump";
    let tagged = |tag: &str| {
        let mut source = Fetched::new(&dump, origin, Some(tag));
        source.modified = None;
        source
    };
    let weak_of = |source: Fetched| {
        let path = path.clone();
        async move {
            match pgdt_dump::internal::load(&path, source.owned().dump()).await.unwrap() {
                CacheStatus::Loaded(LoadedCache { weak, .. }) => weak,
                other => panic!("a weak tag never invalidates the cache, got {other:?}"),
            }
        }
    };
    let time = StrictIdentity::binding(true, false);

    mapped(tagged("W/\"abc\"").owned(), &path, StrictIdentity::ADVISORY).await.unwrap();
    for live in ["W/\"abc\"", "\"abc\""] {
        let weak = weak_of(tagged(live)).await;
        assert_eq!(
            weak,
            WeakIdentity::Unconfirmed { cached: "W/\"abc\"".to_string(), live: live.to_string() },
            "an equal tag where the cache's is weak"
        );
        assert_eq!(
            pgdt_dump::internal::advisory_identity_diagnostics(&weak, &OriginMatch::Agrees).count(),
            0,
            "silent under the default: nothing shows a change"
        );
        let err = mapped(tagged(live).owned(), &path, time).await.unwrap_err();
        let Error::StrictIdentityUnmet { term, unmet, .. } = &err else {
            panic!("`time` wants a guarantee a weak tag cannot give, got {err:?}")
        };
        assert_eq!(*term, "time");
        assert!(unmet.contains("the cache recorded only the weak entity tag W/\"abc\""), "{unmet}");
    }

    // The live side weak and the cache's strong: the weak one named is the
    // source's, and the cache is not called silent.
    let strong = tempfile::tempdir().unwrap();
    let path = strong.path().join("strong.pgdt");
    mapped(tagged("\"abc\"").owned(), &path, StrictIdentity::ADVISORY).await.unwrap();
    let err = mapped(tagged("W/\"abc\"").owned(), &path, time).await.unwrap_err();
    let Error::StrictIdentityUnmet { unmet, .. } = &err else {
        panic!("`time` refuses a live weak tag too, got {err:?}")
    };
    assert!(unmet.contains("the source reports only the weak entity tag W/\"abc\""), "{unmet}");
    assert!(unmet.contains("\"abc\" the cache recorded"), "{unmet}");
}

/// A source nothing can check while it is read — as a remote object is whose
/// server states no usable validator: its bytes are a real file's, and it says
/// why no change could be seen. `reads` counts what the run took of it.
impl Unpinnable {
    /// It, paired with its file's owner.
    fn owned(self: &Arc<Self>) -> OwnedSource {
        OwnedSource::built(Arc::clone(&self.inner))
            .wrap(|_| Arc::clone(self) as _)
            .identified(Arc::clone(self) as _)
    }
}

struct Unpinnable {
    inner: Arc<LocalFileSource>,
    reads: AtomicUsize,
}

impl ByteRangeSource for Unpinnable {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.inner.read_range(offset, len)
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<pgdt_io::Extent>> + Send + '_>> {
        self.inner.extent()
    }
}

impl Identity for Unpinnable {
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        self.inner.dump().identity().modified()
    }

    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        self.inner.dump().identity().stored_size()
    }

    fn in_flight_unchecked(&self) -> Option<String> {
        Some("nothing pins it".to_string())
    }
}

/// **A run binding the in-flight identity over a source nothing can check is
/// refused where a read begins, before it reads**, under every selection but
/// `none`, which maps it as any other (`docs/design/decisions.md`, "D21"). The
/// open itself is not refused, its one read the first bytes that say whether
/// the file is an archive (`docs/design/decisions.md`, "D303"): a caller that
/// reads nothing past it — `pgdt info` — has no read for the check to protect.
#[tokio::test]
async fn a_source_nothing_can_check_is_refused_where_a_read_begins_unless_nothing_binds() {
    let (_dir, dump) = sandboxed();
    let source = Arc::new(Unpinnable {
        inner: Arc::new(LocalFileSource::open(&dump).unwrap()),
        reads: 0.into(),
    });
    let uncheckable = |refused: &Error, strict: StrictIdentity| {
        let Error::SourceUncheckable { why } = refused else {
            panic!("{strict:?} binds the in-flight check, got {refused:?}")
        };
        assert_eq!(why, "nothing pins it");
        assert!(refused.to_string().contains("binding no identity signal"), "{refused}");
    };
    for strict in [
        StrictIdentity::ADVISORY,
        StrictIdentity::binding(true, false),
        StrictIdentity::binding(false, true),
    ] {
        let mode = CacheMode::DISABLED.with_strict_identity(strict);
        let opened =
            mode.open_source(source.clone().owned()).await.expect("an open is not refused");
        let refused = map_file(
            opened,
            ReadOptions::default(),
            &arranged(1),
            PostgresInvalidValues::Default,
            &StatisticsRequest::METADATA,
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
        uncheckable(&refused, strict);

        let opened = mode.open_source(source.clone().owned()).await.unwrap();
        let refused = preamble_only(opened, &ScanOptions::default()).await.unwrap_err();
        uncheckable(&refused, strict);

        let cold = Cold { cache: mode.clone(), ..Cold::default() };
        let refused =
            cold.table(source.clone().owned(), "public.widgets", Default::default()).await;
        uncheckable(&refused.expect_err("the query refuses"), strict);
    }
    // Three opens under each of three selections.
    assert_eq!(source.reads.load(Ordering::Relaxed), 9, "refused before a run read a byte");

    let path = cache::colocated_path(&dump);
    mapped(source.clone().owned(), &path, StrictIdentity::NONE).await.unwrap();
    assert!(matches!(
        pgdt_dump::internal::load(&path, source.owned().dump()).await.unwrap(),
        CacheStatus::Loaded(loaded) if loaded.is_complete()
    ));
}
