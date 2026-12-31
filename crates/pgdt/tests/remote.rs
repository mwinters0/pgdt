//! The remote source, read against the oracle.
//!
//! **Here rather than in the library's own tests** because the oracle is here:
//! a `tests/*.rs` file is its own crate and this is the crate that enables the
//! `http` feature, so `cargo test --workspace` runs every assertion below
//! unconditionally.
//!
//! Two kinds of subject, deliberately mixed in one file because they share the
//! instrument: `pgdt` over a URL, which is what a user does, and a
//! `ByteRangeSource` over one, which is where a server's misbehaviour is
//! visible at all — a scan reports the first fault it meets and says nothing
//! about the request that produced it.

mod common;

use std::time::{Duration, Instant};

use common::oracle::Oracle;
use common::{fixture, run, run_in, run_ok, run_ok_in, stderr_of, strip_cache_line};
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_fixtures::arranged;
use pgdt_io::{
    BuiltOver, CompressionIndex, Extent, KnownCompression, Origin, Parallelism, ReadingRun,
    Recognized, open,
};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;

/// The dump every test here serves: real `pg_dump` output, so a scan over it
/// finds the same tables a local read finds.
fn dump_bytes() -> Vec<u8> {
    std::fs::read(fixture(16, "edge_cases", "default")).unwrap()
}

/// An oracle serving that dump, with no knob set — the correct origin every
/// misbehaving case is read against.
fn serving_dump() -> Oracle {
    Oracle::serving(dump_bytes()).start()
}

/// The source `url` names, opened as a run opens it: probe, then recognition.
async fn source_of(url: &str) -> pgdt_io::OwnedSource {
    let origin = Origin::resolve(url).expect("the URL resolves");
    match open(&origin, KnownCompression::Unknown, &pgdt_io::WindowStore::default())
        .await
        .expect("the origin opens")
    {
        Recognized::Source(source) => source,
        Recognized::Mismatch => panic!("nothing was claimed, so nothing can be contradicted"),
    }
}

// ---------------------------------------------------------------------------
// What a `--source` argument names
// ---------------------------------------------------------------------------

#[test]
fn a_bare_path_is_a_path() {
    let origin = Origin::resolve("fixtures/16/edge_cases/default.sql").unwrap();
    assert_eq!(
        origin.local_path().unwrap().to_str().unwrap(),
        "fixtures/16/edge_cases/default.sql"
    );
}

#[test]
fn an_absolute_path_is_a_path() {
    let origin = Origin::resolve("/var/tmp/koji.dump").unwrap();
    assert_eq!(origin.local_path().unwrap().to_str().unwrap(), "/var/tmp/koji.dump");
}

#[test]
fn a_file_url_is_the_path_it_names_percent_decoded() {
    let origin = Origin::resolve("file:///var/tmp/two%20words.dump").unwrap();
    assert_eq!(origin.local_path().unwrap().to_str().unwrap(), "/var/tmp/two words.dump");
}

#[test]
fn a_file_url_on_localhost_is_this_machine() {
    let origin = Origin::resolve("file://localhost/var/tmp/koji.dump").unwrap();
    assert_eq!(origin.local_path().unwrap().to_str().unwrap(), "/var/tmp/koji.dump");
}

#[test]
fn a_file_url_naming_another_host_is_refused_by_name() {
    let err = Origin::resolve("file://elsewhere/var/tmp/koji.dump").unwrap_err().to_string();
    assert!(err.contains("elsewhere"), "{err}");
    assert!(err.contains("`localhost`"), "{err}");
}

#[test]
fn an_http_url_is_remote() {
    let origin = Origin::resolve("http://example.com/koji.dump").unwrap();
    assert!(origin.local_path().is_none(), "a URL has no path beside it");
    assert_eq!(origin.to_string(), "http://example.com/koji.dump");
}

#[test]
fn another_scheme_is_refused_by_name_and_says_how_to_write_a_path() {
    let err = Origin::resolve("s3://bucket/koji.dump").unwrap_err().to_string();
    assert!(err.contains("`s3:`"), "{err}");
    assert!(err.contains("./s3://bucket/koji.dump"), "{err}");
}

#[test]
fn a_url_carrying_a_credential_is_refused_rather_than_stripped() {
    let err = Origin::resolve("https://user:secret@example.com/koji.dump").unwrap_err().to_string();
    assert!(err.contains("username or password"), "{err}");
    assert!(err.contains("presigned"), "{err}");
    // The refusal names the URL, and the one thing it must not repeat back is
    // the credential it has just said it will not send.
    assert!(err.contains("https://example.com/koji.dump"), "{err}");
    assert!(!err.contains("secret"), "{err}");
    assert!(!err.contains("user:"), "{err}");
}

// ---------------------------------------------------------------------------
// The probe and what the source answers
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_origin_probe_costs_one_round_trip() {
    let oracle = serving_dump();
    let origin = Origin::resolve(&oracle.url()).unwrap();
    let probe = origin.probe().await.unwrap();

    assert_eq!(probe.stored_size(), oracle.body().len() as u64);
    assert!(probe.modified().is_some(), "the oracle sends a Last-Modified");
    assert_eq!(probe.leading(), &dump_bytes()[..probe.leading().len()]);
    // One request, and a ranged GET rather than a HEAD: the 206 carries the
    // object's total size in `Content-Range`, so the size, the validators and
    // the magic bytes all arrive together.
    let requests = oracle.requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(requests[0].method, "GET");
    assert!(requests[0].range().is_some(), "{requests:?}");
}

#[tokio::test]
async fn a_second_probe_asks_nothing_further() {
    let oracle = serving_dump();
    let origin = Origin::resolve(&oracle.url()).unwrap();
    origin.probe().await.unwrap();
    origin.probe().await.unwrap();
    assert_eq!(oracle.request_count(), 1);
}

/// **A probe of a file opening with skippable frames reads past them**, one
/// ranged GET a frame's head, each pinned to the version the first saw, so
/// recognition sees the magic behind them — an lz4 frame's here — as a local
/// probe does.
#[tokio::test]
async fn a_probe_reads_past_leading_skippable_frames_a_round_trip_each() {
    let skippable = |nibble: u32, len: u32| {
        let mut frame = (0x184D_2A50u32 | nibble).to_le_bytes().to_vec();
        frame.extend(len.to_le_bytes());
        frame.extend(std::iter::repeat_n(0u8, len as usize));
        frame
    };
    let mut body = skippable(0, 40);
    body.extend(skippable(9, 3));
    body.extend(0x184D_2204u32.to_le_bytes());
    body.extend(b"not a whole frame, which the probe never reads");
    let oracle = Oracle::serving(body.clone()).start();
    let origin = Origin::resolve(&oracle.url()).unwrap();
    let probe = origin.probe().await.unwrap();
    assert_eq!(probe.leading(), &body[..probe.leading().len()]);
    assert_eq!(probe.behind_skippable(), &body[59..77], "the head behind both frames");
    let requests = oracle.requests();
    assert_eq!(requests.len(), 3, "{requests:?}");
    assert!(requests.iter().all(|r| r.method == "GET" && r.range().is_some()), "{requests:?}");
    let etag = oracle.etag();
    assert!(requests[1..].iter().all(|r| r.header("if-match") == Some(etag)), "{requests:?}");
}

/// **A probe refused behind a leading skippable frame keeps nothing**, so its
/// retry, across a rewrite between the two, pins its own reads to its own
/// response and the source names the version it read, not the failed probe's.
#[tokio::test]
async fn a_retried_probe_pins_its_skippable_reads_to_its_own_validators() {
    let mut body = (0x184D_2A50u32).to_le_bytes().to_vec();
    body.extend(40u32.to_le_bytes());
    body.extend([0u8; 40]);
    body.extend(0x184D_2204u32.to_le_bytes());
    body.extend(b"not a whole frame, which the probe never reads");
    // The first probe's leading GET sees one version; its read behind the
    // frame, pinned to it, meets the rewrite and is refused.
    let oracle = Oracle::serving(body.clone()).etag_changing_after(1).start();
    let origin = Origin::resolve(&oracle.url()).unwrap();
    origin.probe().await.expect_err("the read behind the frame is refused");

    let probe = origin.probe().await.expect("the retry pins its read to what it saw");
    assert_eq!(probe.behind_skippable(), &body[48..66], "the head behind the frame");
    let requests = oracle.requests();
    assert_eq!(requests.len(), 4, "{requests:?}");
    assert_eq!(requests[1].header("if-match"), Some(oracle.etag()), "{requests:?}");
    assert_eq!(requests[3].header("if-match"), Some(oracle.changed_etag()), "{requests:?}");

    let source =
        match open(&origin, KnownCompression::Unknown, &pgdt_io::WindowStore::default()).await {
            Ok(Recognized::Source(source)) => source,
            _ => panic!("the origin opens as an lz4 file's first pass"),
        };
    assert_eq!(
        source.dump().identity().remote_identity().unwrap().etag(),
        Some(oracle.changed_etag()),
        "the identity is the retry's"
    );
}

#[tokio::test]
async fn a_server_sending_no_modification_time_reads_as_silence() {
    // The backend cannot say "absent" for a `Last-Modified`: it substitutes
    // the Unix epoch (`docs/design/runtime-invariants.md`, "RT16"). No dump
    // was modified in 1970, so the epoch is read back as the silence it is.
    let oracle = Oracle::serving(dump_bytes()).without_last_modified().start();
    let origin = Origin::resolve(&oracle.url()).unwrap();
    assert_eq!(origin.probe().await.unwrap().modified(), None);

    let source = source_of(&oracle.url()).await;
    assert_eq!(source.dump().identity().modified().await.unwrap(), None);
}

#[tokio::test]
async fn the_source_answers_its_size_and_identity_without_asking_again() {
    let oracle = serving_dump();
    let source = source_of(&oracle.url()).await;
    let after_open = oracle.request_count();

    assert_eq!(source.extent().await.unwrap(), Extent::Exact(oracle.body().len() as u64));
    assert_eq!(source.dump().identity().stored_size().await.unwrap(), oracle.body().len() as u64);
    assert!(source.dump().identity().modified().await.unwrap().is_some());
    assert_eq!(oracle.request_count(), after_open, "the probe already answered all three");
}

#[tokio::test]
async fn the_source_declines_every_advisory_answer_it_has_no_reading_for() {
    let oracle = serving_dump();
    let source = source_of(&oracle.url()).await;
    let size = source.extent().await.unwrap().exact().unwrap();

    assert_eq!(
        source.default_workers(pgdt_io::RowWork::Passed),
        pgdt_io::Recommendation::Workers(1),
        "no block structure to cut at"
    );
    assert!(
        source.default_worker_memory(1 << 10, pgdt_io::RowWork::Replayed).is_none(),
        "no per-worker recommendation"
    );
    assert!(source.parcel_decode_bytes(1 << 10).is_none(), "there is no parcel path to price");
    let advice = source.partitions(0..size, 1 << 10, pgdt_io::DEFAULT_MEMORY_BUDGET);
    assert_eq!(advice.max_partitions(), Some(1), "one partition");
    assert!(source.dump().compression_index().is_none());
}

#[tokio::test]
async fn a_ranged_read_answers_exactly_what_was_asked_for() {
    let oracle = serving_dump();
    let source = source_of(&oracle.url()).await;
    let body = dump_bytes();

    let head = source.read_range(0, 32).await.unwrap();
    assert_eq!(&head[..], &body[..32]);
    let middle = source.read_range(100, 64).await.unwrap();
    assert_eq!(&middle[..], &body[100..164]);
    let tail = source.read_range(body.len() as u64 - 8, 8).await.unwrap();
    assert_eq!(&tail[..], &body[body.len() - 8..]);
}

#[tokio::test]
async fn a_read_past_the_end_is_an_unexpected_eof_naming_the_url() {
    let oracle = serving_dump();
    let source = source_of(&oracle.url()).await;
    let size = source.extent().await.unwrap().exact().unwrap();
    let err = source.read_range(size - 4, 64).await.unwrap_err().to_string();
    assert!(err.contains("byte(s) of the 64 asked for"), "{err}");
    assert!(err.contains(&oracle.url()), "{err}");
}

#[tokio::test]
async fn the_query_string_of_a_presigned_url_survives_into_every_request() {
    let oracle = serving_dump();
    let source = source_of(&signed(&oracle)).await;
    source.read_range(0, 16).await.unwrap();

    let requests = oracle.requests();
    assert!(requests.len() >= 2, "{requests:?}");
    for request in &requests {
        assert_eq!(request.path, "/dump.sql?X-Amz-Signature=deadbeef", "{request:?}");
    }
}

// ---------------------------------------------------------------------------
// What a server's misbehaviour costs (D6)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_range_ignoring_server_is_refused_rather_than_read_whole() {
    let oracle = Oracle::serving(dump_bytes()).ignoring_range().start();
    let origin = Origin::resolve(&oracle.url()).unwrap();
    let err = origin.probe().await.unwrap_err().to_string();
    assert!(err.contains(&oracle.url()), "{err}");
    assert!(err.to_lowercase().contains("range"), "{err}");
}

#[tokio::test]
async fn a_short_206_is_a_fault_rather_than_a_short_read() {
    // Honest: the server declares the prefix it sent. The client asked for a
    // span and got less of it, which is a fault it must notice — the bytes
    // that did arrive are not the bytes the caller addressed.
    let oracle = Oracle::serving(dump_bytes()).short_range_after(1, 8).start();
    let source = source_of(&oracle.url()).await;
    let err = source.read_range(0, 64).await.unwrap_err().to_string();
    assert!(err.contains(&oracle.url()), "{err}");
}

#[tokio::test]
async fn a_body_that_stops_short_of_its_declared_length_is_a_failure() {
    // The other truncation: `Content-Length` says one thing and the connection
    // closes with bytes owing. A reader that trusted the header would hand
    // back a short chunk as though it were whole.
    let oracle = Oracle::serving(dump_bytes()).without_etag().truncating_body_after(1, 4).start();
    let source = source_of(&oracle.url()).await;
    let err = source.read_range(0, 64).await.unwrap_err().to_string();
    assert!(err.contains(&oracle.url()), "{err}");
}

#[tokio::test]
async fn an_object_withdrawn_mid_scan_is_an_error_naming_the_url() {
    let oracle = Oracle::serving(dump_bytes()).not_found_after(1).start();
    let source = source_of(&oracle.url()).await;
    let err = source.read_range(0, 64).await.unwrap_err().to_string();
    assert!(err.contains(&oracle.url()), "{err}");
}

// ---------------------------------------------------------------------------
// The stalled origin: the deadline and the cancellation race (D26)
// ---------------------------------------------------------------------------

/// How long a stalling oracle stays quiet where nothing interrupts it: long
/// enough that a wait it ended by itself would be unmistakable, since every
/// assertion below is that something *else* ended the wait.
const STALL: Duration = Duration::from_secs(30);

/// The request each test below stalls: the probe is the first, so the first
/// `read_range` is the second.
const FIRST_READ: usize = 2;

#[tokio::test]
async fn a_stalled_request_is_abandoned_and_retried_rather_than_waited_out() {
    // The shipped read timeout is thirty seconds of wall clock to a test, so the
    // deadline is asserted through a stated one — the same setting, valued
    // where it can be produced. **Not `start_paused`**: the oracle is a
    // blocking server on real time, so a virtual-time client sees every real
    // server delay as infinite and the retry this needs to succeed would race
    // the crate's three-minute deadline.
    let oracle = Oracle::serving(dump_bytes()).stalling_request(FIRST_READ, STALL).start();
    let origin = Origin::remote_with_read_timeout(&oracle.url().parse().unwrap(), ms(150)).unwrap();
    let source = match open(&origin, KnownCompression::Unknown, &pgdt_io::WindowStore::default())
        .await
        .unwrap()
    {
        Recognized::Source(source) => source,
        Recognized::Mismatch => unreachable!(),
    };

    let started = Instant::now();
    let read = source.read_range(0, 32).await;
    // The retry is answered, so the read succeeds — which is the point: a
    // connection that has gone quiet costs a deadline, not the run.
    assert!(read.is_ok(), "{:?}", read.err());
    assert!(started.elapsed() < STALL, "the deadline fired rather than the stall ending");
    assert!(
        oracle.request_count() > FIRST_READ,
        "the client gave up on the stalled request and asked again"
    );
}

#[tokio::test]
async fn a_cancellation_drops_the_request_in_flight() {
    let oracle = Oracle::serving(dump_bytes()).stalling_request(FIRST_READ, STALL).start();
    let source = source_of(&oracle.url()).await;
    let cancel = CancellationToken::new();
    source.hint_cancellation(cancel.clone());

    let asker = tokio::spawn(async move {
        tokio::time::sleep(ms(100)).await;
        cancel.cancel();
    });
    let started = Instant::now();
    let err = source.read_range(0, 32).await.unwrap_err();
    asker.await.unwrap();

    assert!(matches!(err, pgdt_core::Error::ScanCancelled { .. }), "{err}");
    assert!(
        started.elapsed() < STALL,
        "the request was waited out rather than dropped: {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn a_source_nobody_has_cancelled_reads_as_before() {
    let oracle = serving_dump();
    let source = source_of(&oracle.url()).await;
    let cancel = CancellationToken::new();
    source.hint_cancellation(cancel);
    assert_eq!(source.read_range(0, 4).await.unwrap().len(), 4);
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

// ---------------------------------------------------------------------------
// End to end: the three commands over a URL
// ---------------------------------------------------------------------------

/// A cache path in a fresh tempdir. A remote source has nothing to sit beside,
/// so a command not testing the default is given one.
fn cache_in(dir: &tempfile::TempDir) -> String {
    dir.path().join("remote.pgdt").to_str().unwrap().to_string()
}

#[test]
fn parse_over_a_url_finds_what_a_local_parse_finds() {
    let oracle = serving_dump();
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(&dir);
    let remote = run_ok(&["parse", "--source", &oracle.url(), "--cache", &cache]);

    let local_dir = tempfile::tempdir().unwrap();
    let local_cache = local_dir.path().join("local.pgdt");
    let dump = fixture(16, "edge_cases", "default");
    let local = run_ok(&[
        "parse",
        "--source",
        dump.to_str().unwrap(),
        "--cache",
        local_cache.to_str().unwrap(),
    ]);

    assert_eq!(strip_cache_line(&remote), strip_cache_line(&local));
}

#[test]
fn info_reports_the_cache_a_remote_parse_left() {
    let oracle = serving_dump();
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(&dir);
    run_ok(&["parse", "--source", &oracle.url(), "--cache", &cache]);
    let report = run_ok(&["info", "--source", &oracle.url(), "--cache", &cache]);
    assert!(report.contains("public.widgets"), "{report}");
}

#[test]
fn query_over_a_url_streams_the_same_rows_a_local_query_streams() {
    let oracle = serving_dump();
    let dump = fixture(16, "edge_cases", "default");
    let remote = run_ok(&[
        "query",
        "--source",
        &oracle.url(),
        "--table",
        "public.widgets",
        "--cache",
        "none",
        "--no-columns",
    ]);
    let local = run_ok(&[
        "query",
        "--source",
        dump.to_str().unwrap(),
        "--table",
        "public.widgets",
        "--cache",
        "none",
        "--no-columns",
    ]);
    assert_eq!(remote, local);
}

// ---------------------------------------------------------------------------
// The derived cache path, and the origin it records (D87)
// ---------------------------------------------------------------------------

#[test]
fn a_url_naming_no_object_is_refused_by_name() {
    for url in ["http://example.com", "http://example.com/", "https://example.com/dumps/"] {
        let err = Origin::resolve(url).unwrap_err().to_string();
        assert!(err.contains("names no object"), "{url}: {err}");
    }
}

#[test]
fn a_remote_cache_defaults_to_the_urls_last_segment_in_the_working_directory() {
    let oracle = serving_dump();
    let dir = tempfile::tempdir().unwrap();
    let said = run_ok_in(&dir, &["parse", "--source", &oracle.url()]);

    // Predictable by reading the URL: `…/dump.sql` becomes `./dump.sql.pgdt`.
    assert!(said.contains("wrote cache to dump.sql.pgdt"), "{said}");
    assert!(dir.path().join("dump.sql.pgdt").exists(), "{:?}", std::fs::read_dir(dir.path()));

    // And the run that follows reads it: `info` never scans, so a report of
    // this dump's tables can only have come from the cache just written.
    let report = run_ok_in(&dir, &["info", "--source", &oracle.url()]);
    assert!(report.contains("public.widgets"), "{report}");
}

#[test]
fn two_hosts_serving_the_same_name_share_a_cache_and_the_origin_says_so() {
    // The consequence `docs/design/decisions.md`, "D87" states rather than
    // defends away: two same-named dumps of equal stored size from different
    // hosts, cached in one working directory, read each other's map. The
    // default path is what makes that reachable; the recorded origin is what
    // makes it visible.
    let here = serving_dump();
    let elsewhere = serving_dump();
    let dir = tempfile::tempdir().unwrap();
    run_ok_in(&dir, &["parse", "--source", &here.url()]);

    let report = run_ok_in(&dir, &["info", "--source", &elsewhere.url()]);
    assert!(report.contains("public.widgets"), "the cache is still read: {report}");
    assert!(report.contains("fetched from somewhere else"), "and the origin is reported: {report}");

    // `location` promotes that to a refusal, naming both origins.
    let refused =
        run_in(&dir, &["info", "--source", &elsewhere.url(), "--strict-identity=location"]);
    assert!(!refused.status.success());
    let said = stderr_of(&refused);
    assert!(said.contains(&here.url()) && said.contains(&elsewhere.url()), "{said}");
}

#[test]
fn a_cache_recorded_against_another_object_names_the_url_that_refused_it() {
    // The cache path is derived, so "the cache at dump.sql.pgdt" does not
    // say which `dump.sql` this run asked for.
    let here = serving_dump();
    let mut longer = dump_bytes();
    longer.extend_from_slice(b"\n-- one more byte\n");
    let elsewhere = Oracle::serving(longer).start();
    let dir = tempfile::tempdir().unwrap();
    run_ok_in(&dir, &["parse", "--source", &here.url()]);

    let refused = run_in(&dir, &["parse", "--source", &elsewhere.url()]);
    assert!(!refused.status.success());
    let said = stderr_of(&refused);
    assert!(said.contains(&format!("Error: {}: the cache at", elsewhere.url())), "{said}");
    assert!(said.contains("dump.sql.pgdt"), "the cache is still named: {said}");
}

// ---------------------------------------------------------------------------
// An origin without its query (D87)
// ---------------------------------------------------------------------------

/// A presigned URL's credential, which no test below may find anywhere but in
/// a request.
const SIGNATURE: &str = "X-Amz-Signature=deadbeef";

fn signed(oracle: &Oracle) -> String {
    format!("{}?{SIGNATURE}", oracle.url())
}

/// Every message names a source by this one form: what was left out is marked
/// where it was a query, and a fragment, which no request carries, is not.
#[test]
fn a_url_is_shown_without_its_query() {
    for (url, shown) in [
        ("https://h/koji.dump?sig=abc&id=1", "https://h/koji.dump?…"),
        ("https://h/koji.dump?sig=abc#part", "https://h/koji.dump?…"),
        ("https://h/koji.dump#part", "https://h/koji.dump"),
        ("https://h/koji.dump?", "https://h/koji.dump"),
        ("https://h:8443/a%20b/koji.dump", "https://h:8443/a%20b/koji.dump"),
    ] {
        let origin = Origin::resolve(url).unwrap();
        assert_eq!(origin.to_string(), shown, "{url}");
        let debugged = format!("{origin:?}");
        assert!(debugged.contains(shown) && !debugged.contains("abc"), "{url}: {debugged}");
    }
}

/// A refusal of a URL is a message too, whichever scheme it is refused for.
#[test]
fn a_refused_url_is_named_without_what_no_message_prints() {
    for url in [
        "s3://user:hunter2@bucket/koji.dump?sig=abc",
        "ftp:user:hunter2@host/koji.dump",
        "file://elsewhere/koji.dump?sig=abc",
        "https://user:hunter2@h/koji.dump?sig=abc",
        "https://h/dumps/?sig=abc",
    ] {
        let err = Origin::resolve(url).unwrap_err().to_string();
        assert!(!err.contains("hunter2") && !err.contains("abc"), "{url}: {err}");
    }
    // A path read as a URL is still said as it was typed.
    let err = Origin::resolve("Koji:2026 07.dump").unwrap_err().to_string();
    assert!(err.contains("`./Koji:2026 07.dump`"), "{err}");
}

/// **One object signed twice, or not at all, is one origin**: nothing is
/// warned of, and `location` binds nothing between them. Two objects only a
/// query tells apart are one origin too, the price of that (D87).
#[test]
fn an_object_signed_again_is_the_same_origin() {
    let oracle = serving_dump();
    let dir = tempfile::tempdir().unwrap();
    let listing = run_ok_in(&dir, &["parse", "--source", &signed(&oracle)]);
    assert!(!listing.contains(SIGNATURE), "{listing}");

    let again = format!("{}?X-Amz-Signature=cafe", oracle.url());
    for url in [&again, &oracle.url()] {
        let report = run_ok_in(&dir, &["info", "--source", url, "--strict-identity=location"]);
        assert!(report.contains("public.widgets"), "{report}");
        assert!(!report.contains("fetched from somewhere else"), "{report}");
    }
    // What the cache recorded, read from it alone.
    let recorded = run_ok_in(&dir, &["info", "--cache", "dump.sql.pgdt", "--json"]);
    assert!(recorded.contains(&format!("\"{}\"", oracle.url())), "{recorded}");
    assert!(!recorded.contains("Signature"), "{recorded}");
}

/// **No output of a run prints the query, at any level**: a scan that
/// succeeds, one the server refuses with a page echoing the request's target,
/// and the transport's own lines, which `PGDT_LOG=trace` admits.
#[test]
fn no_output_prints_a_url_s_query() {
    let whole = serving_dump();
    let withdrawn = Oracle::serving(dump_bytes()).not_found_after(1).start();
    for (oracle, succeeds) in [(&whole, true), (&withdrawn, false)] {
        let dir = tempfile::tempdir().unwrap();
        let out = common::pgdt()
            .current_dir(&dir)
            .env("PGDT_LOG", "trace")
            .args(["parse", "--source", &signed(oracle)])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), succeeds, "{}", stderr_of(&out));
        assert!(stderr_of(&out).contains("TRACE"), "the transport's lines are in it");
        let said = common::stdout_of(&out) + &stderr_of(&out);
        assert!(!said.contains("deadbeef"), "{said}");
        if !succeeds {
            // `object_store`'s own wording, which states the URL it requested.
            // upstream: UF9
            let performing = format!("Error performing GET {}?… in", oracle.url());
            assert!(said.contains(&performing), "{said}");
            assert!(said.contains("no such object: /dump.sql?…"), "{said}");
        }
    }
}

/// `pgdt sql` spells the `pgdt parse` a dump without a cache needs, and
/// refuses a malformed `--source`, neither printing the query.
#[test]
fn the_shell_s_refusals_print_no_query() {
    let oracle = serving_dump();
    let dir = tempfile::tempdir().unwrap();
    let url = signed(&oracle);
    for (source, says) in [
        (url.clone(), format!("`pgdt parse --source {}?…`", oracle.url())),
        (format!("{url}:inheritance=all"), "--source :inheritance=all: ".to_string()),
    ] {
        let out = run_in(&dir, &["sql", "-q", "--source", &source, "-c", "SELECT 1"]);
        assert!(!out.status.success());
        let said = common::stdout_of(&out) + &stderr_of(&out);
        assert!(said.contains(&says), "{said}");
        assert!(!said.contains("deadbeef"), "{said}");
    }
}

// ---------------------------------------------------------------------------
// The precondition on every ranged GET (D21)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn every_ranged_get_after_the_probe_pins_the_object() {
    let oracle = serving_dump();
    let source = source_of(&oracle.url()).await;
    assert_eq!(
        source.dump().identity().in_flight_unchecked(),
        None,
        "a strong tag pins every read"
    );
    source.read_range(0, 32).await.unwrap();
    source.read_range(64, 32).await.unwrap();

    let requests = oracle.requests();
    assert_eq!(requests.len(), 3, "{requests:?}");
    // The probe establishes the baseline, so it carries none; every read after
    // it does, which is a cadence the local provider cannot afford.
    assert_eq!(requests[0].header("if-match"), None, "{requests:?}");
    for request in &requests[1..] {
        assert_eq!(request.header("if-match"), Some(oracle.etag()), "{request:?}");
    }
}

#[tokio::test]
async fn an_object_rewritten_under_a_read_is_refused_by_the_server() {
    let oracle = Oracle::serving(dump_bytes()).etag_changing_after(1).start();
    let source = source_of(&oracle.url()).await;
    let err = source.read_range(0, 32).await.unwrap_err();
    assert!(
        matches!(err, pgdt_core::Error::SourceChangedWhileRead { .. }),
        "a 412 is the remote analogue of an `fstat` that moved, not a network fault: {err:?}"
    );
    let said = err.to_string();
    assert!(said.contains("nothing more was saved and no cache was removed"), "{said}");
}

#[tokio::test]
async fn a_server_sending_no_entity_tag_is_pinned_by_its_modification_time() {
    let oracle = Oracle::serving(dump_bytes()).without_etag().start();
    let source = source_of(&oracle.url()).await;
    source.read_range(0, 32).await.unwrap();
    let requests = oracle.requests();
    assert_eq!(requests[0].header("if-unmodified-since"), None, "the probe is the baseline");
    assert!(requests[1].header("if-unmodified-since").is_some(), "{requests:?}");

    // And it refuses when the object moves on: the oracle serves a newer
    // `Last-Modified` from the moment its version changes.
    let oracle = Oracle::serving(dump_bytes()).without_etag().etag_changing_after(1).start();
    let source = source_of(&oracle.url()).await;
    let err = source.read_range(0, 32).await.unwrap_err();
    assert!(matches!(err, pgdt_core::Error::SourceChangedWhileRead { .. }), "{err:?}");
}

#[tokio::test]
async fn a_server_stating_a_weak_entity_tag_is_pinned_by_its_modification_time() {
    // `If-Match` compares strongly, so a weak tag carried there would be
    // refused on the first read after the probe, the object unchanged.
    let oracle = Oracle::serving(dump_bytes()).with_weak_etag().start();
    let source = source_of(&oracle.url()).await;
    assert_eq!(
        source.dump().identity().in_flight_unchecked(),
        None,
        "`Last-Modified` pins every read"
    );
    assert_eq!(source.read_range(0, 32).await.unwrap().len(), 32);
    let requests = oracle.requests();
    assert_eq!(requests[1].header("if-match"), None, "{requests:?}");
    assert!(requests[1].header("if-unmodified-since").is_some(), "{requests:?}");
    assert_eq!(
        source.dump().identity().remote_identity().unwrap().etag(),
        Some(oracle.etag()),
        "the tag is still what the server called this version, between runs"
    );

    let oracle = Oracle::serving(dump_bytes()).with_weak_etag().etag_changing_after(1).start();
    let source = source_of(&oracle.url()).await;
    let err = source.read_range(0, 32).await.unwrap_err();
    assert!(matches!(err, pgdt_core::Error::SourceChangedWhileRead { .. }), "{err:?}");
}

#[tokio::test]
async fn a_weak_entity_tag_with_no_modification_time_is_read_unpinned() {
    let oracle = Oracle::serving(dump_bytes()).with_weak_etag().without_last_modified().start();
    let source = source_of(&oracle.url()).await;
    let why = source
        .dump()
        .identity()
        .in_flight_unchecked()
        .expect("nothing pins a read, so nothing checks one");
    assert!(why.contains("only a weak entity tag"), "{why}");
    assert_eq!(source.read_range(0, 32).await.unwrap().len(), 32);
    for request in &oracle.requests() {
        assert_eq!(request.header("if-match"), None, "{request:?}");
        assert_eq!(request.header("if-unmodified-since"), None, "{request:?}");
    }
}

#[tokio::test]
async fn a_server_that_states_neither_validator_is_read_unpinned() {
    // `object_store` substitutes the epoch for an absent `Last-Modified`
    // (`docs/design/runtime-invariants.md`, "RT16"), so asking a server to
    // confirm nothing has changed since 1970 would refuse every read.
    let oracle = Oracle::serving(dump_bytes()).without_etag().without_last_modified().start();
    let source = source_of(&oracle.url()).await;
    let why = source
        .dump()
        .identity()
        .in_flight_unchecked()
        .expect("nothing pins a read, so nothing checks one");
    assert!(why.contains("neither an entity tag nor a `Last-Modified`"), "{why}");
    assert_eq!(source.read_range(0, 32).await.unwrap().len(), 32);
    for request in &oracle.requests() {
        assert_eq!(request.header("if-match"), None, "{request:?}");
        assert_eq!(request.header("if-unmodified-since"), None, "{request:?}");
    }
}

/// **A run nothing could check during it is refused unless `none` is
/// stated**, on every command that reads the dump and under every other
/// selection — before it reads, so nothing is saved — and `none` reads it,
/// as it reads a pinned one through a rewrite
/// (`docs/design/decisions.md`, "D21"). `pgdt sql` is refused as it
/// registers the dump, its cache complete. `info`, which reads none of it, is
/// not refused.
#[test]
fn a_remote_run_nothing_can_check_is_refused_unless_none_is_stated() {
    let unpinnable = || Oracle::serving(dump_bytes()).without_etag().without_last_modified();
    let oracle = unpinnable().start();
    let url = oracle.url();
    let dir = tempfile::tempdir().unwrap();
    for args in [
        vec!["parse", "--source", &url],
        vec!["parse", "--source", &url, "--strict-identity=time"],
        vec!["parse", "--source", &url, "--strict-identity"],
        vec!["parse", "--source", &url, "--preamble-only"],
        vec!["query", "--source", &url, "--table", "public.widgets", "--cache", "none"],
    ] {
        let refused = run_in(&dir, &args);
        let said = stderr_of(&refused);
        assert!(!refused.status.success(), "{args:?}: {said}");
        assert!(
            said.contains(&format!("{url}: nothing can tell whether the dump changes")),
            "{said}"
        );
        assert!(said.contains("neither an entity tag nor a `Last-Modified`"), "{said}");
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "no cache was written");

    run_ok_in(&dir, &["parse", "--source", &url, "--strict-identity=none"]);
    // `info` reads nothing of the dump past opening it, so no in-flight check
    // binds it, under any selection: it reports the cache that parse left.
    run_ok_in(&dir, &["info", "--source", &url]);
    run_ok_in(&dir, &["info", "--source", &url, "--strict-identity=location"]);
    // The fixture names no database, so its catalog is named here.
    let dump = format!("edge={url}");
    let sql = ["sql", "-q", "--source", &dump, "-c", "SELECT 1"];
    let refused = run_in(&dir, &sql);
    let said = stderr_of(&refused);
    assert!(!refused.status.success(), "{said}");
    assert!(said.contains("nothing can tell whether the dump changes"), "{said}");
    run_ok_in(&dir, &[&sql[..], &["--strict-identity=none"]].concat());

    let oracle = Oracle::serving(dump_bytes()).with_weak_etag().without_last_modified().start();
    let refused = run_in(&dir, &["parse", "--source", &oracle.url()]);
    assert!(stderr_of(&refused).contains("only a weak entity tag"), "{}", stderr_of(&refused));
}

#[test]
fn strict_identity_none_stops_pinning_the_object() {
    // The only opt-out, and the whole of what it buys: a scan whose object is
    // rewritten under it reads on instead of stopping.
    let oracle = Oracle::serving(dump_bytes()).etag_changing_after(1).start();
    let dir = tempfile::tempdir().unwrap();
    let bound = run_in(&dir, &["parse", "--source", &oracle.url()]);
    assert!(!bound.status.success(), "{}", stderr_of(&bound));
    assert!(stderr_of(&bound).contains("while it was being read"), "{}", stderr_of(&bound));

    let oracle = Oracle::serving(dump_bytes()).etag_changing_after(1).start();
    let dir = tempfile::tempdir().unwrap();
    run_ok_in(&dir, &["parse", "--source", &oracle.url(), "--strict-identity=none"]);
}

#[test]
fn an_interrupt_during_a_remote_read_is_answered_at_once_and_exits_by_signal() {
    // The whole of D26's cancellation from the outside: a remote read's wait is the retry
    // schedule, so a Ctrl-C that only set a flag would be answered minutes
    // later. The request is dropped instead, and `parse` reports what a local
    // interrupt reports.
    let oracle = Oracle::serving(dump_bytes()).stalling_request(FIRST_READ, STALL).start();
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(&dir);
    let child = common::pgdt()
        .args(["parse", "--source", &oracle.url(), "--cache", &cache])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the pgdt binary runs");

    // Wait until the scan's first read is the one being stalled, so the signal
    // lands inside a wait rather than before one.
    let deadline = Instant::now() + Duration::from_secs(20);
    while oracle.request_count() < FIRST_READ && Instant::now() < deadline {
        std::thread::sleep(ms(10));
    }
    assert_eq!(oracle.request_count(), FIRST_READ, "the stalled read arrived");

    let signalled = Instant::now();
    assert!(
        std::process::Command::new("kill")
            .args(["-INT", &child.id().to_string()])
            .status()
            .expect("`kill` runs")
            .success()
    );
    let out = child.wait_with_output().expect("pgdt exits");
    assert!(signalled.elapsed() < STALL, "the interrupt waited the request out");

    // Ended by SIGINT itself, which a shell reports as 130 and which is what
    // stops a calling script (`docs/design/decisions.md`, "D26").
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&out.status),
        Some(2),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let err = String::from_utf8_lossy(&out.stderr);
    // The words a *local* interrupt uses: the dropped read is the interrupt
    // arriving by another door, not a failure of its own
    // (`docs/design/decisions.md`, "D26"). The stall is the prepass's own
    // read, so this is the nothing-banked branch: no cache is written, so
    // none is named, and the re-run starts rather than continues.
    assert!(err.contains("interrupted at byte 0"), "{err}");
    assert!(err.contains("nothing was scanned or written"), "{err}");
    assert!(!err.contains(&cache), "no cache was written, so none is named: {err}");
    assert!(!std::path::Path::new(&cache).exists(), "and none is on disk");
    assert!(err.contains(&oracle.url()), "{err}");
}

#[tokio::test]
async fn a_cancelled_remote_read_is_an_interrupted_run_rather_than_an_error() {
    // The library half of the test above, which is the half an embedder sees:
    // `map_file` answers a dropped read with the run it banked, exactly as it
    // answers the polled flag, so the two providers differ in how fast a
    // cancellation is noticed and not in what a caller gets back.
    let oracle = Oracle::serving(dump_bytes()).stalling_request(FIRST_READ, STALL).start();
    let source = source_of(&oracle.url()).await;
    let dir = tempfile::tempdir().unwrap();
    let mode = CacheMode::enabled(dir.path().join("remote.pgdt"));
    let cancel = CancellationToken::new();

    // Cancel while the stalled read is in flight, so the flag lands inside a
    // wait rather than at a check point: the stall outlasts this sleep by two
    // orders of magnitude.
    let asking = cancel.clone();
    let asker = tokio::spawn(async move {
        tokio::time::sleep(ms(300)).await;
        asking.cancel();
    });

    let started = Instant::now();
    let run = pgdt_mapping::map_file(
        mode.open_source(source.clone()).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::METADATA,
        &cancel,
    )
    .await
    .expect("a cancelled read is not an error");
    asker.await.unwrap();

    assert_eq!(
        run.interrupted,
        Some(pgdt_mapping::StoppedIn::Mapping),
        "the run says it stopped short"
    );
    assert!(!run.index.is_complete(dump_bytes().len() as u64), "the map is short of the file");
    assert!(started.elapsed() < STALL, "the request was waited out rather than dropped");
}

#[test]
fn a_network_failure_names_the_url_and_the_command_exits_non_zero() {
    let oracle = Oracle::serving(dump_bytes()).not_found_after(1).start();
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(&dir);
    let out = run(&["parse", "--source", &oracle.url(), "--cache", &cache]);
    assert!(!out.status.success());
    let err = stderr_of(&out);
    assert!(err.contains(&oracle.url()), "{err}");
}

#[test]
fn a_scheme_this_build_does_not_read_is_refused_before_anything_is_fetched() {
    let out = run(&["info", "--source", "ftp://example.com/koji.dump", "--cache", "x.pgdt"]);
    assert!(!out.status.success());
    let err = stderr_of(&out);
    assert!(err.contains("`ftp:`"), "{err}");
}

// ---------------------------------------------------------------------------
// A remote `.xz`
// ---------------------------------------------------------------------------

/// One `.xz` stream over `bytes`, split into several blocks. `xz` is not
/// `mise`-pinned, so a missing binary fails loudly here rather than the test
/// silently skipping (`docs/design/roadmap.md`, "A test may assume the tools
/// `mise` pins").
fn xz_stream(bytes: &[u8]) -> Vec<u8> {
    let mut input = tempfile::NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut input, bytes).unwrap();
    std::io::Write::flush(&mut input).unwrap();
    let out = std::process::Command::new("xz")
        .args(["--block-size=512", "-c"])
        .arg(input.path())
        .output()
        .expect("`xz` is not runnable, so this test cannot build its fixture; install it.");
    assert!(out.status.success(), "xz failed: {}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

/// The dump every test above serves, compressed as **two concatenated
/// streams** of several blocks each. The
/// footer walk is a backward chain costing at least one round trip per
/// stream, so a file with more than one stream is what makes the walk's cost
/// visible at all.
fn xz_dump_bytes() -> Vec<u8> {
    let body = dump_bytes();
    let half = body.len() / 2;
    let mut out = xz_stream(&body[..half]);
    out.extend_from_slice(&xz_stream(&body[half..]));
    out
}

/// An oracle serving that, under a name whose last segment is what the
/// derived cache is called.
fn serving_xz_dump() -> Oracle {
    Oracle::serving(xz_dump_bytes()).start()
}

fn xz_url(oracle: &Oracle) -> String {
    oracle.url_for("dump.sql.xz")
}

#[tokio::test]
async fn a_remote_xz_source_reads_the_plain_bytes_the_file_holds() {
    let oracle = serving_xz_dump();
    let source = source_of(&xz_url(&oracle)).await;
    let plain = dump_bytes();

    let Some(CompressionIndex::Xz(table)) = source.dump().compression_index() else {
        panic!("a fetched `.xz` source carries its table")
    };
    assert_eq!(table.stream_count(), 2, "the fixture is two concatenated streams");
    assert!(table.block_count() > 2, "and several blocks: {table:?}");
    assert_eq!(
        source.extent().await.unwrap().exact().unwrap(),
        plain.len() as u64,
        "the uncompressed length"
    );
    assert_eq!(
        source.dump().identity().stored_size().await.unwrap(),
        oracle.body().len() as u64,
        "and the stored length is the compressed object's",
    );
    assert_eq!(&source.read_range(0, 64).await.unwrap()[..], &plain[..64]);
    assert_eq!(&source.read_range(900, 700).await.unwrap()[..], &plain[900..1_600]);
    assert_eq!(&source.read_range(0, plain.len()).await.unwrap()[..], &plain[..]);
}

#[tokio::test]
async fn a_remote_xz_read_with_no_room_for_a_block_answers_the_same_bytes() {
    // The piecewise arm over a real transport: the budget holds no decoded
    // block, so each one is fetched, skipped into and completed through
    // `pgdt_xz_seek::BlockRead` (D15).
    let oracle = serving_xz_dump();
    let source = source_of(&xz_url(&oracle)).await;
    let _run = ReadingRun::new(Parallelism::Serial { memory_bytes: Some(1) }).register(&source);
    let plain = dump_bytes();
    assert_eq!(&source.read_range(900, 700).await.unwrap()[..], &plain[900..1_600]);
}

#[tokio::test]
async fn a_fetched_piecewise_scan_inside_one_block_fetches_it_once() {
    // The piecewise arm keeps the block it is reading — the window it fetched
    // and the handle decoding out of it — so a forward scan inside one block
    // costs one ranged GET rather than one per read; both are dropped when the
    // scan leaves the block, and nothing is cached behind them, so a read
    // going back re-fetches (D15). That a block is decoded once as well as
    // fetched once is counted in `source/compressed/fetched/tests.rs` under `introspect`, this oracle
    // seeing only the request stream.
    let oracle = serving_xz_dump();
    let source = source_of(&xz_url(&oracle)).await;
    let _run = ReadingRun::new(Parallelism::Serial { memory_bytes: Some(1) }).register(&source);
    let plain = dump_bytes();
    let Some(CompressionIndex::Xz(table)) = source.dump().compression_index() else {
        panic!("a fetched `.xz` source carries its table")
    };
    let blocks: Vec<_> = table.block_ranges().collect();
    let first = (blocks[0].end - blocks[0].start) as usize;
    let step = first / 8;
    assert!(step > 0, "the fixture's blocks hold several reads apiece: {first} byte(s)");

    let fetches = |from: usize| oracle.requests().len() - from;
    let mark = oracle.requests().len();
    for read in 0..4usize {
        let at = read * step;
        assert_eq!(&source.read_range(at as u64, step).await.unwrap()[..], &plain[at..at + step]);
    }
    assert_eq!(fetches(mark), 1, "four reads inside one block, one fetch: {:?}", oracle.requests());

    // Moving on fetches the next block, which is also what proves the window
    // is released rather than accumulated.
    let mark = oracle.requests().len();
    let second = blocks[1].start as usize;
    assert_eq!(
        &source.read_range(second as u64, step).await.unwrap()[..],
        &plain[second..second + step]
    );
    assert_eq!(fetches(mark), 1, "the next block is one more fetch");

    // And this is the piecewise arm rather than the parcel cache: going back
    // fetches block 0 again, where a retained *block* would answer for free.
    let mark = oracle.requests().len();
    assert_eq!(&source.read_range(0, step).await.unwrap()[..], &plain[..step]);
    assert_eq!(fetches(mark), 1, "nothing is retained behind the last block");
}

#[tokio::test]
async fn every_fetch_a_footer_walk_makes_is_pinned_to_the_probes_version() {
    // The precondition rides on the fetch, so the walk inherits it without
    // knowing it exists (D21).
    let oracle = serving_xz_dump();
    let source = source_of(&xz_url(&oracle)).await;
    assert!(source.dump().compression_index().is_some());

    let requests = oracle.requests();
    assert!(requests.len() > 2, "the walk fetched more than the probe: {requests:?}");
    assert_eq!(requests[0].header("if-match"), None, "the probe establishes the baseline");
    for request in &requests[1..] {
        assert_eq!(request.header("if-match"), Some(oracle.etag()), "{request:?}");
    }
}

#[test]
fn parse_over_a_remote_xz_announces_the_walk_before_paying_for_it() {
    let oracle = serving_xz_dump();
    let dir = tempfile::tempdir().unwrap();
    let out = run_in(&dir, &["parse", "--source", &xz_url(&oracle)]);
    assert!(out.status.success(), "{}", stderr_of(&out));
    let said = stderr_of(&out);

    // What it is about to cost, and both ways out of it — never a refusal.
    assert!(said.contains("seek table build started"), "{said}");
    assert!(said.contains("several round trips per stream"), "{said}");
    assert!(said.contains("keep the cache"), "{said}");
    assert!(said.contains("parse a local copy"), "{said}");
    // And it lands before the walk's own fetches, not after them.
    let announced = said.find("seek table build started").unwrap();
    let finished = said.find("seek table build complete").expect("the walk reports what it cost");
    assert!(announced < finished, "{said}");
}

#[test]
fn a_cached_seek_table_spares_a_remote_xz_the_walk_entirely() {
    // The warm case: with the table in the cache, `info` costs the
    // origin probe and nothing else — no walk, no scan
    // (`docs/design/decisions.md`, "D18").
    let oracle = serving_xz_dump();
    let dir = tempfile::tempdir().unwrap();
    let said = run_in(&dir, &["parse", "--source", &xz_url(&oracle)]);
    assert!(said.status.success(), "{}", stderr_of(&said));
    assert!(
        String::from_utf8_lossy(&said.stdout).contains("wrote cache to dump.sql.xz.pgdt"),
        "{}",
        String::from_utf8_lossy(&said.stdout),
    );
    let after_parse = oracle.request_count();
    assert!(after_parse > 2, "the cold run walked and scanned: {after_parse}");

    let report = run_ok_in(&dir, &["info", "--source", &xz_url(&oracle)]);
    assert!(report.contains("public.widgets"), "{report}");
    assert_eq!(oracle.request_count() - after_parse, 1, "the origin probe, and nothing else");
}

#[test]
fn query_over_a_remote_xz_streams_the_same_rows_the_plain_dump_streams() {
    let oracle = serving_xz_dump();
    let dump = fixture(16, "edge_cases", "default");
    let remote = run_ok(&[
        "query",
        "--source",
        &xz_url(&oracle),
        "--table",
        "public.widgets",
        "--cache",
        "none",
        "--no-columns",
    ]);
    let local = run_ok(&[
        "query",
        "--source",
        dump.to_str().unwrap(),
        "--table",
        "public.widgets",
        "--cache",
        "none",
        "--no-columns",
    ]);
    assert_eq!(remote, local);
}

#[tokio::test]
async fn open_remote_reports_a_compression_claim_the_object_contradicts() {
    // Both directions of "the cache describes a different file" reach a remote
    // object now that a compressed one can be opened, and each is
    // `Recognized::Mismatch` rather than a silent fallback — exactly as
    // `open_local` reads them (`docs/design/decisions.md`, "D18").
    let compressed = serving_xz_dump();
    let origin = Origin::resolve(&xz_url(&compressed)).unwrap();
    assert!(
        matches!(
            open(&origin, KnownCompression::Plain, &pgdt_io::WindowStore::default()).await.unwrap(),
            Recognized::Mismatch
        ),
        "a plain claim over `.xz` bytes",
    );

    let mut file = tempfile::NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut file, &xz_dump_bytes()).unwrap();
    std::io::Write::flush(&mut file).unwrap();
    let index =
        pgdt_io::CompressedFileSource::open(file.path()).unwrap().dump().compression_index();

    let plain = serving_dump();
    let origin = Origin::resolve(&plain.url()).unwrap();
    assert!(
        matches!(
            open(
                &origin,
                KnownCompression::Compressed(index.unwrap()),
                &pgdt_io::WindowStore::default()
            )
            .await
            .unwrap(),
            Recognized::Mismatch
        ),
        "a compression index over plain bytes",
    );
}

// ---------------------------------------------------------------------------
// A remote gzip member, read by its first pass (D6, D18)
// ---------------------------------------------------------------------------

/// `pg_dump -Fp --compress`'s own output, one gzip member.
fn gzip_dump_bytes() -> Vec<u8> {
    std::fs::read(common::gzip_fixture(16, "edge_cases", "compress")).unwrap()
}

/// An oracle serving the gzip dump, and its URL.
fn serving_gzip_dump() -> (Oracle, String) {
    let oracle = Oracle::serving(gzip_dump_bytes()).start();
    let url = oracle.url_for("dump.sql.gz");
    (oracle, url)
}

#[tokio::test]
async fn a_remote_gzip_member_reads_by_its_first_pass_and_then_by_its_index() {
    // The fetched arm's genericity: a single member's first pass is a serial
    // ranged read of the object, open until it meets the end, which then
    // reads as the indexed source whose index a cache would hold
    // (`docs/design/decisions.md`, "D15").
    let (_oracle, url) = serving_gzip_dump();
    let source = source_of(&url).await;
    assert_eq!(source.extent().await.unwrap(), Extent::Open { at_least: 0 });
    let mut plaintext = Vec::new();
    loop {
        let read = source.read_at_most(plaintext.len() as u64, 1000).await.unwrap();
        plaintext.extend_from_slice(&read);
        if read.len() < 1000 {
            break;
        }
    }
    let mut expected = Vec::new();
    std::io::Read::read_to_end(
        &mut flate2::read::GzDecoder::new(&gzip_dump_bytes()[..]),
        &mut expected,
    )
    .unwrap();
    assert_eq!(plaintext, expected);
    assert_eq!(source.extent().await.unwrap(), Extent::Exact(expected.len() as u64));
    let Some(CompressionIndex::Gzip(index)) = source.dump().compression_index() else {
        panic!("a fetched gzip source answers its index");
    };
    assert!(index.is_complete() && index.has_windows());
    assert_eq!(&source.read_range(100, 50).await.unwrap()[..], &expected[100..150]);
}

#[test]
fn parse_and_query_over_a_remote_gzip_answer_what_the_local_file_answers() {
    // A cold `query` over the URL runs the first pass through ranged GETs,
    // and a `parse` leaves a cache from which `info` costs the origin probe
    // alone, as a remote `.xz`'s does.
    let (oracle, url) = serving_gzip_dump();
    let local_dir = tempfile::tempdir().unwrap();
    let local = local_dir.path().join("dump.sql.gz");
    std::fs::write(&local, gzip_dump_bytes()).unwrap();
    let query = |source: &str| {
        run_ok(&[
            "query",
            "--source",
            source,
            "--table",
            "public.widgets",
            "--cache",
            "none",
            "--no-columns",
        ])
    };
    assert_eq!(query(&url), query(local.to_str().unwrap()));

    let dir = tempfile::tempdir().unwrap();
    run_ok_in(&dir, &["parse", "--source", &url]);
    let after_parse = oracle.request_count();
    let report = run_ok_in(&dir, &["info", "--source", &url]);
    assert!(report.contains("public.widgets"), "{report}");
    assert_eq!(oracle.request_count() - after_parse, 1, "the origin probe, and nothing else");
}

// ---------------------------------------------------------------------------
// A remote BGZF file, read by a first pass (D64, D116)
// ---------------------------------------------------------------------------

/// The gzip dump's plaintext as BGZF, by `noodles-bgzf`'s writer.
fn bgzf_dump_bytes() -> Vec<u8> {
    use std::io::Write as _;
    let mut writer = noodles_bgzf::io::Writer::new(Vec::new());
    writer.write_all(&gzip_dump_plaintext()).unwrap();
    writer.finish().unwrap()
}

/// The gzip dump's plaintext.
fn gzip_dump_plaintext() -> Vec<u8> {
    let mut plaintext = Vec::new();
    std::io::Read::read_to_end(
        &mut flate2::read::GzDecoder::new(&gzip_dump_bytes()[..]),
        &mut plaintext,
    )
    .unwrap();
    plaintext
}

/// How many bytes the ranged GETs after the first asked for.
fn bytes_ranged_after_the_probe(oracle: &Oracle) -> u64 {
    oracle.requests()[1..]
        .iter()
        .map(|request| {
            let range = request.range().expect("every read after the probe is ranged");
            let (from, to) = range.trim_start_matches("bytes=").split_once('-').unwrap();
            to.parse::<u64>().unwrap() - from.parse::<u64>().unwrap() + 1
        })
        .sum()
}

#[tokio::test]
async fn a_remote_bgzf_file_is_read_once_by_a_first_pass_that_builds_the_walk_s_index() {
    // A fetched source recommends one reader, so walking a BGZF object's
    // members at open would download it once for parallelism the run does not
    // take before the scan downloads it again: the first pass reads it once,
    // open until it meets the end, and builds the index a local walk reads
    // off the same file's headers.
    let bytes = bgzf_dump_bytes();
    let oracle = Oracle::serving(bytes.clone()).start();
    let url = oracle.url_for("dump.sql.bgz");
    let source = source_of(&url).await;
    assert_eq!(oracle.request_count(), 1, "the probe, and no walk");
    assert_eq!(source.extent().await.unwrap(), Extent::Open { at_least: 0 });
    let expected = gzip_dump_plaintext();
    let plaintext = source.read_at_most(0, expected.len() + 1).await.unwrap();
    assert!(plaintext[..] == expected[..]);
    assert_eq!(source.extent().await.unwrap(), Extent::Exact(expected.len() as u64));
    assert!(
        bytes_ranged_after_the_probe(&oracle) <= bytes.len() as u64,
        "the object is downloaded once: {:?}",
        oracle.requests()
    );

    let local_dir = tempfile::tempdir().unwrap();
    let local = local_dir.path().join("dump.sql.bgz");
    std::fs::write(&local, &bytes).unwrap();
    let Some(CompressionIndex::Gzip(index)) = source.dump().compression_index() else {
        panic!("a fetched BGZF source answers its index");
    };
    let walked = pgdt_io::CompressedFileSource::open(&local).unwrap().dump().compression_index();
    assert_eq!(Some(CompressionIndex::Gzip(index.clone())), walked, "the walk's index");
    assert!(index.member_count() > index.pallet_count(), "{} members", index.member_count());
    assert_eq!(&source.read_range(100, 50).await.unwrap()[..], &expected[100..150]);

    let query = |source: &str| {
        run_ok(&["query", "--source", source, "--table", "public.widgets", "--cache", "none"])
    };
    assert_eq!(query(&url), query(local.to_str().unwrap()));
}

#[test]
fn parse_over_a_remote_bgzf_file_announces_its_first_pass_and_no_walk() {
    // The pass is the scan's own cost, so it is announced at `info` as any
    // first pass is, and the walk a local file pays is neither run nor said.
    let oracle = Oracle::serving(bgzf_dump_bytes()).start();
    let dir = tempfile::tempdir().unwrap();
    let out = run_in(&dir, &["parse", "--source", &oracle.url_for("dump.sql.bgz")]);
    assert!(out.status.success(), "{}", stderr_of(&out));
    let said = stderr_of(&out);
    let line = |what: &str| said.lines().filter(|line| line.contains(what)).collect::<Vec<_>>();
    let (started, complete) = (line("first pass started"), line("first pass complete"));
    assert_eq!((started.len(), complete.len()), (1, 1), "{said}");
    assert!(started[0].contains("INFO") && complete[0].contains("INFO"), "{said}");
    assert!(!said.contains("BGZF member walk"), "{said}");
}

// ---------------------------------------------------------------------------
// A remote gzip member inflated ahead of its first pass (D2, D117)
// ---------------------------------------------------------------------------

/// A dump of `tables` tables of about `table_bytes` each, its rows' values
/// scattered so the member compresses to several of the pass's reaches,
/// compressed as one gzip member flushed every 256 KiB, so its deflate blocks
/// end whatever backend `flate2` is built over.
fn scattered_gzip_dump(tables: usize, table_bytes: usize) -> Vec<u8> {
    use std::io::Write as _;
    let mut plain = String::from("SET client_encoding = 'UTF8';\n\n");
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    for t in 0..tables {
        plain.push_str(&format!(
            "CREATE TABLE public.t{t} (\n    id integer,\n    name text\n);\n\n\
             COPY public.t{t} (id, name) FROM stdin;\n"
        ));
        let start = plain.len();
        let mut id: u64 = 1;
        while plain.len() - start < table_bytes {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            plain.push_str(&format!("{id}\t{state:016x}\n"));
            id += 1;
        }
        plain.push_str("\\.\n\n");
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    for piece in plain.as_bytes().chunks(256 * 1024) {
        encoder.write_all(piece).unwrap();
        encoder.flush().unwrap();
    }
    encoder.finish().unwrap()
}

/// Every range the ranged GETs after the probe asked for, in object order.
fn ranges_after_the_probe(oracle: &Oracle) -> Vec<(u64, u64)> {
    let mut ranges: Vec<(u64, u64)> = oracle.requests()[1..]
        .iter()
        .map(|request| {
            let range = request.range().expect("every read after the probe is ranged");
            let (from, to) = range.trim_start_matches("bytes=").split_once('-').unwrap();
            (from.parse().unwrap(), to.parse::<u64>().unwrap() + 1)
        })
        .collect();
    ranges.sort_unstable();
    ranges
}

#[tokio::test]
async fn a_remote_gzip_member_is_downloaded_once_by_a_first_pass_inflating_ahead() {
    // A fetched first pass recommends one worker (D2), and under a stated
    // count runs reaches of the member ahead of its frontier on the workers
    // its parallelism affords, every one of them and the frontier reading one
    // download, so the ranged GETs after the probe tile the object once.
    let bytes = scattered_gzip_dump(3, 12 << 20);
    assert!(bytes.len() > 12 << 20, "{} bytes, a few of the pass's reaches", bytes.len());
    let oracle = Oracle::serving(bytes.clone()).start();
    let source = source_of(&oracle.url_for("dump.sql.gz")).await;
    assert_eq!(
        source.default_workers(pgdt_io::RowWork::Passed),
        pgdt_io::Recommendation::Workers(1)
    );
    let _run = ReadingRun::new(Parallelism::workers(4, 4 << 30)).register(&source);
    let mut plaintext = 0;
    loop {
        let read = source.read_at_most(plaintext, 1 << 20).await.unwrap();
        plaintext += read.len() as u64;
        if read.len() < 1 << 20 {
            break;
        }
    }
    assert_eq!(source.extent().await.unwrap(), Extent::Exact(plaintext));
    let mut next = 0;
    for (from, to) in ranges_after_the_probe(&oracle) {
        assert_eq!(from, next, "{:?}", ranges_after_the_probe(&oracle));
        next = to;
    }
    assert_eq!(next, bytes.len() as u64, "the object, once");
}

/// **A fetched first pass is left to one reader where a local one is, and says the
/// same of it** (`docs/design/decisions.md`, "D64"): shared under a stated count its
/// allowance pays for, and otherwise the budget's; and nothing said of a table a run
/// gathering others passes by, as nothing would widen that.
#[test]
fn a_remote_first_pass_says_what_a_local_one_does_of_its_readers() {
    // Longer than its preamble's read, which would otherwise be the whole pass.
    let oracle = Oracle::serving(scattered_gzip_dump(1, 4 << 20)).start();
    let url = oracle.url_for("dump.sql.gz");
    let short = "scan arrangement jobs=1 asked=4 bound_by=\"budget\" would_hold_bytes=";
    for (level, memory, says) in [
        ("data", "4GiB", None),
        ("data", "800MiB", Some(short)),
        ("metadata,public.nosuch=data", "4GiB", None),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let args = ["parse", "--source", &url, "--jobs", "4", "--statistics-level", level];
        let out = run_in(&dir, &[&args[..], &["--memory", memory]].concat());
        assert!(out.status.success(), "{level}, {memory}: {}", stderr_of(&out));
        let said = stderr_of(&out);
        let line = said.lines().find(|line| line.contains("scan arrangement"));
        let holds = says.is_none_or(|says| line.is_some_and(|line| line.contains(says)));
        assert!(holds && line.is_some() == says.is_some(), "{level}, {memory}: {said}");
    }
}

#[test]
fn parse_and_query_over_a_remote_gzip_member_inflate_ahead_and_answer_what_the_local_file_does() {
    // A `parse` stating its workers says its first pass inflates ahead on
    // them, one stating none that it reads serially, and a cold `query`, at
    // the one worker a fetched pass recommends, answers what the local file
    // answers.
    let bytes = scattered_gzip_dump(3, 12 << 20);
    assert!(bytes.len() > 12 << 20, "{} bytes, a reach for each worker", bytes.len());
    let oracle = Oracle::serving(bytes.clone()).start();
    let url = oracle.url_for("dump.sql.gz");
    let dir = tempfile::tempdir().unwrap();
    let out = run_in(&dir, &["parse", "--source", &url, "--jobs", "4"]);
    assert!(out.status.success(), "{}", stderr_of(&out));
    let said = stderr_of(&out);
    let started: Vec<_> = said.lines().filter(|line| line.contains("first pass started")).collect();
    assert_eq!(started.len(), 1, "{said}");
    assert!(started[0].contains("inflating in parallel") && started[0].contains("workers=4"));
    let unstated = tempfile::tempdir().unwrap();
    let out = run_in(&unstated, &["parse", "--source", &url]);
    assert!(out.status.success(), "{}", stderr_of(&out));
    let said = stderr_of(&out);
    assert!(said.contains("first pass started, decoding serially"), "{said}");

    let local_dir = tempfile::tempdir().unwrap();
    let local = local_dir.path().join("dump.sql.gz");
    std::fs::write(&local, &bytes).unwrap();
    let query = |source: &str| {
        run_ok(&["query", "--source", source, "--table", "public.t1", "--cache", "none"])
    };
    assert_eq!(query(&url), query(local.to_str().unwrap()));
}

// ---------------------------------------------------------------------------
// A remote lz4 frame, read by its serial first pass (D6, D18)
// ---------------------------------------------------------------------------

/// `pg_dump -Fp --compress=lz4`'s own output, one lz4 frame.
fn lz4_dump_bytes() -> Vec<u8> {
    std::fs::read(common::lz4_fixture(16, "edge_cases", "compress-lz4")).unwrap()
}

#[tokio::test]
async fn a_remote_lz4_frame_reads_by_its_first_pass_and_then_by_its_index() {
    // The fetched arm's genericity, as a gzip member's: the serial pass is a
    // ranged read of the object, open until it meets the end, which then
    // reads as the indexed source whose index a cache would hold — behind a
    // leading skippable frame too, which the probe reads past and the pass
    // reads again from the object's start (`docs/design/decisions.md`,
    // "D15").
    let mut behind = 0x184D_2A53u32.to_le_bytes().to_vec();
    behind.extend(5u32.to_le_bytes());
    behind.extend(b"hello");
    behind.extend(lz4_dump_bytes());
    let expected = common::lz4_plaintext(&lz4_dump_bytes());
    // The probe's reads: its first, and one a skippable frame's head.
    let cases = [("framed", lz4_dump_bytes(), 1), ("behind a skippable frame", behind, 2)];
    for (name, bytes, probe_reads) in cases {
        let oracle = Oracle::serving(bytes.clone()).start();
        let source = source_of(&oracle.url_for("dump.sql.lz4")).await;
        assert_eq!(source.extent().await.unwrap(), Extent::Open { at_least: 0 }, "{name}");
        let mut plaintext = Vec::new();
        loop {
            let read = source.read_at_most(plaintext.len() as u64, 1000).await.unwrap();
            plaintext.extend_from_slice(&read);
            if read.len() < 1000 {
                break;
            }
        }
        assert!(plaintext == expected, "{name}");
        let requests = oracle.requests();
        let passed = &requests[probe_reads..];
        let range = |r: &common::oracle::Request| {
            let range = r.range().expect("every read after the probe is ranged");
            let (from, to) = range.trim_start_matches("bytes=").split_once('-').unwrap();
            (from.parse::<u64>().unwrap(), to.parse::<u64>().unwrap() + 1)
        };
        let fetched: u64 = passed.iter().map(|r| range(r).1 - range(r).0).sum();
        assert_eq!(fetched, bytes.len() as u64, "{name}: the pass downloads it once: {requests:?}");
        assert_eq!(source.extent().await.unwrap(), Extent::Exact(expected.len() as u64));
        let Some(CompressionIndex::Lz4(index)) = source.dump().compression_index() else {
            panic!("{name}: a fetched lz4 source answers its index");
        };
        assert!(index.is_complete() && index.has_windows(), "{name}");
        assert_eq!(index.frame_count(), 1, "{name}");
        assert_eq!(&source.read_range(100, 50).await.unwrap()[..], &expected[100..150]);
    }
}

#[test]
fn parse_and_query_over_a_remote_lz4_answer_what_the_local_file_answers() {
    // A cold `query` over the URL runs the serial first pass through ranged
    // GETs, a `parse` says it ran, and leaves a cache from which `info` costs
    // the origin probe alone, as a remote gzip member's does.
    let oracle = Oracle::serving(lz4_dump_bytes()).start();
    let url = oracle.url_for("dump.sql.lz4");
    let local_dir = tempfile::tempdir().unwrap();
    let local = local_dir.path().join("dump.sql.lz4");
    std::fs::write(&local, lz4_dump_bytes()).unwrap();
    for table in ["public.widgets", "logs.events"] {
        let query = |source: &str| {
            run_ok(&["query", "--source", source, "--table", table, "--cache", "none"])
        };
        assert_eq!(query(&url), query(local.to_str().unwrap()), "{table}");
    }

    let dir = tempfile::tempdir().unwrap();
    let out = run_in(&dir, &["parse", "--source", &url]);
    assert!(out.status.success(), "{}", stderr_of(&out));
    let said = stderr_of(&out);
    let started: Vec<_> = said.lines().filter(|line| line.contains("first pass started")).collect();
    assert_eq!(started.len(), 1, "{said}");
    assert!(started[0].contains("codec=lz4") && started[0].contains("decoding serially"));
    let after_parse = oracle.request_count();
    let report = run_ok_in(&dir, &["info", "--source", &url, "--detail"]);
    assert!(report.contains("public.widgets"), "{report}");
    assert!(report.contains("compression: lz4 — 1 pallet(s) in 1 frame(s)"), "{report}");
    assert_eq!(oracle.request_count() - after_parse, 1, "the origin probe, and nothing else");
}

// ---------------------------------------------------------------------------
// A remote zstd frame, read by its serial first pass (D6, D18)
// ---------------------------------------------------------------------------

/// `pg_dump -Fp --compress=zstd`'s own output under `flag_set`, one zstd
/// frame.
fn zstd_dump_bytes(flag_set: &str) -> Vec<u8> {
    std::fs::read(common::zstd_fixture(16, "edge_cases", flag_set)).unwrap()
}

#[tokio::test]
async fn a_remote_zstd_frame_reads_by_its_first_pass_and_then_by_its_index() {
    // As an lz4 frame's: the serial pass is a ranged read of the object, open
    // until it meets the end, which then reads as the indexed source whose
    // index a cache would hold — at the default level and in long mode, and
    // behind a leading skippable frame, which the probe reads past, reading
    // the longest zstd header behind it, and the pass reads again from the
    // object's start (`docs/design/decisions.md`, "D15") — once the open has
    // read the object's last bytes for a seek table's footer ("D292").
    let mut skippable = 0x184D_2A5Eu32.to_le_bytes().to_vec();
    skippable.extend(5u32.to_le_bytes());
    skippable.extend(b"hello");
    // The probe's reads: its first, and one a skippable frame's head; the
    // footer's follows them.
    let cases = [
        ("framed", "compress-zstd", &[][..], 1),
        ("long", "compress-zstd-long", &[][..], 1),
        ("behind a skippable frame", "compress-zstd", &skippable[..], 2),
    ];
    for (name, flag_set, ahead, probe_reads) in cases {
        let frame = zstd_dump_bytes(flag_set);
        let expected = common::zstd_plaintext(&frame);
        let bytes = [ahead, &frame[..]].concat();
        let oracle = Oracle::serving(bytes.clone()).start();
        let source = source_of(&oracle.url_for("dump.sql.zst")).await;
        assert_eq!(source.extent().await.unwrap(), Extent::Open { at_least: 0 }, "{name}");
        let mut plaintext = Vec::new();
        loop {
            let read = source.read_at_most(plaintext.len() as u64, 1000).await.unwrap();
            plaintext.extend_from_slice(&read);
            if read.len() < 1000 {
                break;
            }
        }
        assert!(plaintext == expected, "{name}");
        let requests = oracle.requests();
        let range = |r: &common::oracle::Request| {
            let range = r.range().expect("every read after the probe is ranged");
            let (from, to) = range.trim_start_matches("bytes=").split_once('-').unwrap();
            (from.parse::<u64>().unwrap(), to.parse::<u64>().unwrap() + 1)
        };
        let footer = (bytes.len() as u64 - 9, bytes.len() as u64);
        assert_eq!(range(&requests[probe_reads]), footer, "{name}: the footer: {requests:?}");
        let passed = &requests[probe_reads + 1..];
        let fetched: u64 = passed.iter().map(|r| range(r).1 - range(r).0).sum();
        assert_eq!(fetched, bytes.len() as u64, "{name}: the pass downloads it once: {requests:?}");
        assert_eq!(source.extent().await.unwrap(), Extent::Exact(expected.len() as u64));
        let Some(CompressionIndex::Zstd(index)) = source.dump().compression_index() else {
            panic!("{name}: a fetched zstd source answers its index");
        };
        assert!(index.is_complete() && index.has_windows(), "{name}");
        assert_eq!(index.frame_count(), 1, "{name}");
        assert_eq!(&source.read_range(100, 50).await.unwrap()[..], &expected[100..150]);
    }
}

#[test]
fn parse_and_query_over_a_remote_zstd_answer_what_the_local_file_answers() {
    // A cold `query` over the URL runs the serial first pass through ranged
    // GETs, a `parse` says it ran, and leaves a cache from which `info` costs
    // the origin probe alone, as a remote lz4 frame's does.
    let oracle = Oracle::serving(zstd_dump_bytes("compress-zstd")).start();
    let url = oracle.url_for("dump.sql.zst");
    let local_dir = tempfile::tempdir().unwrap();
    let local = local_dir.path().join("dump.sql.zst");
    std::fs::write(&local, zstd_dump_bytes("compress-zstd")).unwrap();
    for table in ["public.widgets", "logs.events"] {
        let query = |source: &str| {
            run_ok(&["query", "--source", source, "--table", table, "--cache", "none"])
        };
        assert_eq!(query(&url), query(local.to_str().unwrap()), "{table}");
    }

    let dir = tempfile::tempdir().unwrap();
    let out = run_in(&dir, &["parse", "--source", &url]);
    assert!(out.status.success(), "{}", stderr_of(&out));
    let said = stderr_of(&out);
    let started: Vec<_> = said.lines().filter(|line| line.contains("first pass started")).collect();
    assert_eq!(started.len(), 1, "{said}");
    assert!(started[0].contains("codec=zstd") && started[0].contains("decoding serially"));
    let after_parse = oracle.request_count();
    let report = run_ok_in(&dir, &["info", "--source", &url, "--detail"]);
    assert!(report.contains("public.widgets"), "{report}");
    assert!(report.contains("compression: zstd — 1 pallet(s) in 1 frame(s)"), "{report}");
    assert_eq!(oracle.request_count() - after_parse, 1, "the origin probe, and nothing else");
}

// ---------------------------------------------------------------------------
// A remote seekable zstd file, read by its first pass (D291), held to its
// table where it lists checksums (D292)
// ---------------------------------------------------------------------------

#[test]
fn a_remote_seekable_zstd_file_is_passed_and_answers_what_its_table_read_answers() {
    // A fetched source recommends one reader, so reading a seekable object's
    // table and every frame's head at open buys parallelism the run does not
    // take: its first pass reads the frames once, skipping the table as any
    // skippable frame — `zeekstd`'s lists no checksum to hold the pass to, so
    // only its footer is read before — and answers what the local file, indexed off its table,
    // answers — one pallet of the same frames either way at this size, though
    // the two indexes need not agree where a spacing falls inside a frame.
    let plaintext = common::zstd_plaintext(&zstd_dump_bytes("compress-zstd"));
    let bytes = common::zstd_seekable(&plaintext, 1024, None);
    let frames = common::zstd_seekable_frames(&bytes);
    let oracle = Oracle::serving(bytes.clone()).start();
    let url = oracle.url_for("dump.sql.zst");
    let local_dir = tempfile::tempdir().unwrap();
    let local = local_dir.path().join("dump.sql.zst");
    std::fs::write(&local, &bytes).unwrap();
    let local_arg = local.to_str().unwrap();
    for table in ["public.widgets", "logs.events"] {
        let query = |source: &str| {
            run_ok(&["query", "--source", source, "--table", table, "--cache", "none"])
        };
        assert_eq!(query(&url), query(local_arg), "{table}");
    }

    let dir = tempfile::tempdir().unwrap();
    let out = run_in(&dir, &["parse", "--source", &url]);
    assert!(out.status.success(), "{}", stderr_of(&out));
    let said = stderr_of(&out);
    let started: Vec<_> = said.lines().filter(|line| line.contains("first pass started")).collect();
    assert_eq!(started.len(), 1, "{said}");
    assert!(started[0].contains("codec=zstd") && started[0].contains("decoding serially"));
    assert!(!said.contains("zstd seek table"), "a table listing no checksum is not read: {said}");
    let out = run(&["parse", "--source", local_arg]);
    let said = stderr_of(&out);
    assert!(out.status.success() && said.contains("zstd seek table read complete"), "{said}");
    assert!(!said.contains("first pass"), "{said}");

    let shape = format!("compression: zstd — 1 pallet(s) in {frames} frame(s)");
    let remote = run_ok_in(&dir, &["info", "--source", &url, "--detail"]);
    assert!(remote.contains(&shape), "{remote}");
    let local = run_ok(&["info", "--source", local_arg, "--detail"]);
    assert!(local.contains(&shape), "{local}");
}

#[test]
fn a_remote_seekable_zstd_file_s_pass_is_held_to_the_checksums_its_table_lists() {
    // A table listing checksums is read before the pass, which says so and
    // checks each frame as it ends: the run answers what the local file
    // answers; a frame failing its listed checksum fails the parse, naming
    // it; and a table whose lengths the pass contradicts is set aside,
    // warned, the parse reading every frame unchecked.
    let plaintext = common::zstd_plaintext(&zstd_dump_bytes("compress-zstd"));
    let bytes =
        common::zstd_seekable_listing(&common::zstd_seekable(&plaintext, 1024, None), &plaintext);
    let frames = common::zstd_seekable_frames(&bytes) as usize;
    let entry = |k: usize, field: usize| bytes.len() - 9 - (frames - k) * 12 + field;
    let parse = |bytes: Vec<u8>| {
        let oracle = Oracle::serving(bytes).start();
        let dir = tempfile::tempdir().unwrap();
        run_in(&dir, &["parse", "--source", &oracle.url_for("dump.sql.zst")])
    };

    let oracle = Oracle::serving(bytes.clone()).start();
    let url = oracle.url_for("dump.sql.zst");
    let local_dir = tempfile::tempdir().unwrap();
    let local = local_dir.path().join("dump.sql.zst");
    std::fs::write(&local, &bytes).unwrap();
    let query = |source: &str| {
        run_ok(&["query", "--source", source, "--table", "public.widgets", "--cache", "none"])
    };
    assert_eq!(query(&url), query(local.to_str().unwrap()));
    let out = parse(bytes.clone());
    let said = stderr_of(&out);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("its first pass holds each frame to its listed checksum"), "{said}");
    assert!(!said.contains("set aside"), "{said}");

    let mut flipped = bytes.clone();
    flipped[entry(frames / 2, 8)] ^= 1;
    let out = parse(flipped);
    let said = stderr_of(&out);
    assert!(!out.status.success() && said.contains("fails its seek table's checksum"), "{said}");

    let mut moved = bytes.clone();
    for (k, by) in [(1, 1i64), (2, -1)] {
        let at = entry(k, 4);
        let length = u32::from_le_bytes(moved[at..at + 4].try_into().unwrap());
        moved[at..at + 4].copy_from_slice(&((i64::from(length) + by) as u32).to_le_bytes());
    }
    moved[entry(frames / 2, 8)] ^= 1;
    let out = parse(moved);
    let said = stderr_of(&out);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("zstd seek table set aside: the first pass contradicts it"), "{said}");
}
