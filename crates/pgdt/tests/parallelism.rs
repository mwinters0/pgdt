//! `pgdt parse|query --jobs / --memory` — the CLI surface a caller
//! states its concurrency and its memory budget in
//! (`docs/design/decisions.md`, "I/O, memory and parallelism").
//!
//! The library holds what the two numbers *mean*: `pgdt-io`'s pool tests drive
//! the budget's split between a source's two read units, its floor, and the
//! block-decode line it draws. What only the binary can say is that the flags
//! reach `ScanOptions`/`QueryOptions` at all — a flag parsed and dropped on
//! the floor leaves every one of those passing — and that neither number can
//! change an answer.
//!
//! **`.xz` is where the budget actually decides something**, so the parity
//! assertion here runs against a compressed source as well as a plain one,
//! and an allowance whose floor cannot hold the file's decode is refused
//! before a pass reads a byte (`docs/design/decisions.md`, "D288").

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

mod common;
use common::{fixture, least_allowance, run, stderr_of, stdout_of};

/// The same hand-written dump `xz_source.rs` builds its fixtures from — no
/// `CREATE TABLE` DDL, so every column resolves `Utf8View` and a byte-for-byte
/// comparison is exactly what parity means here.
fn edge_cases_sql() -> PathBuf {
    common::edge_cases()
}

/// A seekable multi-block `.xz` copy of it, in a directory of its own.
/// `xz` is not `mise`-pinned, so a missing binary fails loudly rather than
/// skipping (`docs/design/roadmap.md`, "A test may assume the tools `mise`
/// pins").
fn seekable_xz() -> (tempfile::TempDir, PathBuf) {
    let out = Command::new("xz")
        .args(["--block-size=512", "-c"])
        .arg(edge_cases_sql())
        .output()
        .expect("`xz` is not runnable, so this test cannot build its fixture; install it.");
    assert!(out.status.success(), "xz failed: {}", String::from_utf8_lossy(&out.stderr));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edge_cases.sql.xz");
    std::fs::write(&path, &out.stdout).unwrap();
    (dir, path)
}

fn query(dump: &Path, table: &str, extra: &[&str]) -> Output {
    let mut args =
        vec!["query", "--source", dump.to_str().unwrap(), "--table", table, "--cache", "none"];
    args.extend_from_slice(extra);
    run(&args)
}

/// Every setting of the two flags answers the same rows on a plain file. The
/// budgets bracket the read chunk: 1 MiB is below the reserve, so it carves to
/// no budget and the pool's one-slot floor, and 512 MiB is more than anything
/// here can use.
///
/// **The reference is `--jobs 1` stated, not the default**, since `--jobs` cuts
/// the replay. The default is 1 today, so the two coincide — but a reference
/// that inherited it would follow the default wherever it goes next, and a
/// parallel one would compare one partitioned run against another and pass
/// however the merge ordered them.
#[test]
fn a_query_reads_the_same_rows_at_any_stated_parallelism() {
    let dump = fixture(16, "edge_cases", "default");
    let reference = query(&dump, "public.widgets", &["--jobs", "1"]);
    assert!(reference.status.success(), "{}", stderr_of(&reference));
    for extra in [
        vec!["--jobs", "1"],
        vec!["--jobs", "8"],
        vec!["--memory", "1048576"],
        vec!["--jobs", "8", "--memory", "536870912"],
        vec!["--jobs", "2", "--memory", "1048576"],
    ] {
        let out = query(&dump, "public.widgets", &extra);
        assert!(out.status.success(), "{extra:?}: {}", stderr_of(&out));
        assert_eq!(stdout_of(&out), stdout_of(&reference), "{extra:?} changed the rows");
    }
}

/// **No allowance that reads a compressed file changes its answer.** Each
/// answers the plain file's rows byte for byte. Which read path a budget sends
/// it down, a whole block or the streaming decoder, is the library's to pin
/// at the budgets that reach each (`crates/pgdt-query/tests/partitioned_replay.rs`),
/// this fixture's small blocks declining only in a sliver of allowances past
/// the one that refuses its decode (below; `docs/design/decisions.md`, "D288").
#[test]
fn a_compressed_query_agrees_at_every_allowance_that_reads_it() {
    let (_xz_dir, compressed) = seekable_xz();
    let plain_dir = tempfile::tempdir().unwrap();
    let plain = plain_dir.path().join("edge_cases.sql");
    std::fs::copy(edge_cases_sql(), &plain).unwrap();

    // As above: the serial path is the oracle, named rather than defaulted to.
    let reference = query(&plain, "public.widgets", &["--jobs", "1"]);
    assert!(reference.status.success(), "{}", stderr_of(&reference));
    for extra in [vec![], vec!["--memory", "1g"], vec!["--jobs", "8", "--memory", "2g"]] {
        let out = query(&compressed, "public.widgets", &extra);
        assert!(out.status.success(), "{extra:?}: {}", stderr_of(&out));
        assert_eq!(stdout_of(&out), stdout_of(&reference), "{extra:?} changed the rows");
    }
}

/// The refusal a decode one reader cannot hold raises (`pgdt_core::Holding::Decoder`).
const DECODE_REFUSED: &str = "not enough memory to decode this compressed input";

/// **A compressed file whose one decode the allowance cannot leave one reader
/// is refused before a pass reads a byte**, once, naming the `--memory` that reads
/// it, and that allowance does read it: the decode is sized by the file's
/// header, so no floor shrinks it (`docs/design/decisions.md`, "D288"). A
/// plain file decodes nothing, so the same allowance reads it at its floors.
#[test]
fn a_decode_one_reader_cannot_hold_is_refused_naming_the_allowance_that_reads_it() {
    let (_xz_dir, compressed) = seekable_xz();

    // A 400-byte allowance is swallowed whole by the reserve, so it leaves one
    // reader nothing to decode in.
    let refused = query(&compressed, "public.widgets", &["--jobs", "2", "--memory", "400"]);
    let err = stderr_of(&refused);
    assert!(!refused.status.success(), "{err}");
    assert_eq!(err.matches(DECODE_REFUSED).count(), 1, "refused once, at planning: {err}");
    assert!(err.contains("the 400 B allowance stated"), "the allowance it refused: {err}");
    assert!(err.contains("(`--memory`)"), "named in this front end's flag: {err}");
    assert!(stdout_of(&refused).is_empty(), "nothing is read: {}", stdout_of(&refused));

    // The allowance it names reads the file, with the rows a larger one reads.
    let least = least_allowance(&err);
    let read = query(&compressed, "public.widgets", &["--jobs", "2", "--memory", &least]);
    assert!(read.status.success(), "{least}: {}", stderr_of(&read));
    let roomy = query(&compressed, "public.widgets", &["--jobs", "2", "--memory", "1g"]);
    assert!(roomy.status.success(), "{}", stderr_of(&roomy));
    assert_eq!(stdout_of(&read), stdout_of(&roomy), "{least} changed the rows");

    // A plain file has no decode to refuse.
    let plain_dir = tempfile::tempdir().unwrap();
    let plain = plain_dir.path().join("edge_cases.sql");
    std::fs::copy(edge_cases_sql(), &plain).unwrap();
    let plain_out = query(&plain, "public.widgets", &["--jobs", "2", "--memory", "400"]);
    assert!(plain_out.status.success(), "{}", stderr_of(&plain_out));
    assert!(!stderr_of(&plain_out).contains(DECODE_REFUSED), "{}", stderr_of(&plain_out));
}

/// **The origin clause follows the budget a note quotes, not the severity it
/// is printed at.** A narrowed batch span is a `note:` and no fault
/// (`docs/design/decisions.md`, "D84"), and it still names the carved budget
/// with the allowance it came from beside it — the only thing that says the
/// two are different numbers (`docs/design/decisions.md`, "D83").
///
/// **And the remedies it names are ones reachable there**: the sub-stream
/// count, which `--jobs` states and the plan divides the budget by, and the
/// read chunk, of which a plain reader's charge is a multiple. Asserted
/// through the CLI because the clause is this layer's and the sentence is the
/// library's, and nothing else joins them.
#[test]
fn a_narrowed_span_is_a_note_and_still_says_where_its_budget_came_from() {
    let dump = fixture(16, "edge_cases", "default");
    // The reserve, the margin and what the allocator keeps spend the whole
    // allowance, so the budget is zero, the span is narrowed to its one-chunk
    // floor and the note fires, naming the allowance and not the budget.
    let out = query(&dump, "public.widgets", &["--jobs", "8", "--memory", "536870912"]);
    assert!(out.status.success(), "{}", stderr_of(&out));
    let err = stderr_of(&out);
    let narrowed = err
        .lines()
        .find(|line| line.contains("cannot seat the sub-streams asked for"))
        .unwrap_or_else(|| panic!("no narrowing note: {err}"));
    assert!(narrowed.starts_with("note: "), "a narrowing is no fault: {narrowed}");
    assert!(
        narrowed.contains("--memory allows 536870912 resident byte(s)"),
        "a note quoting a budget says where it came from: {narrowed}"
    );
    for lever in ["fewer sub-streams", "a smaller read chunk"] {
        assert!(narrowed.contains(lever), "and names a lever this source has: {narrowed}");
    }
}

/// **The budget is stated with no `--jobs` beside it**, which is the whole
/// of what a caller who does not want to think about workers can ask for: the
/// worker count is filled in from the source and the stated bytes ride through
/// whatever it comes back as, so the same refusal and the same reading
/// follow from `--memory` alone, with no `--jobs` typed
/// (`docs/design/decisions.md`, "I/O, memory and parallelism").
///
/// Driven through the CLI rather than through the value, because what this
/// pins is that the flag reaches `ScanOptions`/`QueryOptions` and the
/// arrangement carved for the source: a budget carried in the value and
/// dropped on the way down would leave the unit tests passing.
#[test]
fn a_stated_budget_reaches_the_source_with_no_jobs_flag() {
    let (_xz_dir, compressed) = seekable_xz();

    let refused = query(&compressed, "public.widgets", &["--memory", "400"]);
    let err = stderr_of(&refused);
    assert!(!refused.status.success(), "{err}");
    assert!(err.contains(DECODE_REFUSED), "the stated allowance refused it: {err}");
    assert!(err.contains("the 400 B allowance stated"), "{err}");

    // And raising it alone reads the file a block at a time, with nothing
    // else stated beside it.
    let quiet = query(&compressed, "public.widgets", &["--memory", "1g"]);
    assert!(quiet.status.success(), "{}", stderr_of(&quiet));
    assert!(!stderr_of(&quiet).contains("streaming decoder"), "{}", stderr_of(&quiet));
}

/// **The merge prints file order, not arrival order.** `pgdt query` holds one
/// batch per sub-stream and emits the one that begins earliest in the file
/// (`docs/design/decisions.md`, "D51"), so the `id` column
/// of a table written 1..5 reads 1..5 at every job count — where a printer
/// that emitted whatever finished first would interleave them.
///
/// Asserted against the file's own order rather than against another run, so
/// it fails on a merge that is consistently wrong as well as on one that is
/// unstable. `public.widgets` is five rows in a 371-byte data region, which
/// eight workers cut into eight pieces, so the ids really do come from
/// different sub-streams.
#[test]
fn the_merge_prints_file_order_at_every_job_count() {
    let dump = fixture(16, "edge_cases", "default");
    for jobs in ["1", "2", "3", "5", "8", "24"] {
        let out = query(&dump, "public.widgets", &["--jobs", jobs, "--column", "id"]);
        assert!(out.status.success(), "--jobs {jobs}: {}", stderr_of(&out));
        let printed = stdout_of(&out);
        let ids: Vec<&str> = printed.lines().skip(1).collect();
        assert_eq!(ids, ["1", "2", "3", "4", "5"], "--jobs {jobs} printed out of file order");
    }
}

/// A dump whose one table holds `rows` integers, with two values that are not
/// integers at all: `zzzEARLY` at row `early` and `zzzLATE` at row `late`.
///
/// Row counts rather than byte offsets, because what the test needs is only
/// that one bad value is earlier in the file than the other and that they land
/// in **different** sub-streams at a low job count — 40,000 rows split in two
/// puts the byte midpoint near row 20,900, so 18,000 and 22,000 sit either side
/// of it with a margin of a thousand rows each, and 18,000 is past the
/// 8,192-row batch that sub-stream 0 fills first.
fn dump_with_two_bad_rows(dir: &Path, rows: u32, early: u32, late: u32) -> PathBuf {
    let mut file = String::from("SET client_encoding = 'UTF8';\n\n");
    file.push_str("CREATE TABLE public.t_bad (\n    id integer\n);\n\n");
    file.push_str("COPY public.t_bad (id) FROM stdin;\n");
    for i in 1..=rows {
        match i {
            _ if i == early => file.push_str("zzzEARLY\n"),
            _ if i == late => file.push_str("zzzLATE\n"),
            _ => file.push_str(&format!("{i}\n")),
        }
    }
    file.push_str("\\.\n\n");
    let path = dir.join("two_bad_rows.sql");
    std::fs::write(&path, file).unwrap();
    path
}

/// **The lowest-offset error is the one raised, at every job count**
/// (`docs/design/decisions.md`, "D52"). Two rows fail to decode; the later one is in a sub-stream that
/// reaches it in its very first batch, while the earlier one is three batches
/// into the sub-stream before it. A merge that raised whichever failure arrived
/// first would name `zzzLATE` at `--jobs 2` and `zzzEARLY` serially, so a user
/// re-running to confirm the failure would be told about a different row.
///
/// The serial run is the reference, named rather than defaulted to, and the
/// assertion is on the *value* rather than the offset so a failure says which
/// row was reported.
#[test]
fn the_lowest_offset_error_is_the_one_the_merge_raises() {
    let dir = tempfile::tempdir().unwrap();
    let dump = dump_with_two_bad_rows(dir.path(), 40_000, 18_000, 22_000);
    for jobs in ["1", "2", "3", "4", "8"] {
        let out = query(&dump, "public.t_bad", &["--jobs", jobs]);
        assert!(!out.status.success(), "--jobs {jobs}: the bad rows must fail the query");
        let err = stderr_of(&out);
        assert!(err.contains("zzzEARLY"), "--jobs {jobs} named the wrong row: {err}");
        assert!(!err.contains("zzzLATE"), "--jobs {jobs} named the later row: {err}");
        // And nothing past the error prints. Every sub-stream is filled in the
        // first round, so the ones after the failing one are holding a batch
        // when it fails; left in their slots those batches would print as soon
        // as the sub-streams before them drained, which is rows a serial
        // replay never reached.
        let printed = stdout_of(&out);
        for line in printed.lines().skip(1) {
            let id: u32 = line.trim().parse().unwrap_or_else(|_| panic!("--jobs {jobs}: {line}"));
            assert!(id < 18_000, "--jobs {jobs} printed row {id}, past the error at 18000");
        }
    }
}

/// A `parse` under a stated budget writes the cache a default one writes: the
/// listing does not depend on which read path the budget chose.
#[test]
fn a_parse_reports_the_same_listing_at_any_stated_parallelism() {
    let mut reference: Option<String> = None;
    for extra in [vec![], vec!["--jobs", "8"], vec!["--memory", "1048576"]] {
        let dir = tempfile::tempdir().unwrap();
        let dump = dir.path().join("parallel.sql");
        std::fs::copy(fixture(16, "edge_cases", "default"), &dump).unwrap();
        let mut args = vec!["parse", "--source", dump.to_str().unwrap()];
        args.extend_from_slice(&extra);
        let out = run(&args);
        assert!(out.status.success(), "{extra:?}: {}", stderr_of(&out));
        // Everything but the trailing `wrote cache to <path>`, which names
        // this run's own tempdir.
        let printed = stdout_of(&out);
        let got = printed
            .lines()
            .filter(|line| !line.starts_with("wrote cache to "))
            .collect::<Vec<_>>()
            .join("\n");
        match &reference {
            None => reference = Some(got),
            Some(want) => assert_eq!(&got, want, "{extra:?} changed the listing"),
        }
    }
}

/// **A `parse` under a budget below one reader says so, once, before the
/// pass**, as a query's replay does, naming the allowance stated; one that
/// holds a reader says nothing. A plain file's reader is a read chunk, which a
/// 1 MiB allowance, under the reserve, leaves no budget for.
#[test]
fn a_parse_below_one_reader_says_so() {
    for (memory, warned) in [("1048576", true), ("1g", false)] {
        let dir = tempfile::tempdir().unwrap();
        let dump = dir.path().join("below.sql");
        std::fs::copy(fixture(16, "edge_cases", "default"), &dump).unwrap();
        let out = run(&["parse", "--source", dump.to_str().unwrap(), "--memory", memory]);
        let err = stderr_of(&out);
        assert!(out.status.success(), "--memory {memory}: {err}");
        let below: Vec<&str> = err.lines().filter(|line| line.contains("one-slot floor")).collect();
        if warned {
            assert_eq!(below.len(), 1, "said once: {err}");
            assert!(below[0].starts_with("warning: a memory budget of 0 byte(s)"), "{err}");
            assert!(below[0].contains("--memory allows 1048576 resident byte(s)"), "{err}");
        } else {
            assert!(below.is_empty(), "--memory {memory}: {err}");
        }
    }
}

/// Zero is refused for both, before the file is opened: `--jobs 0` would read
/// as the serial path through `Parallelism::workers`, which is a surprise
/// rather than an answer, and an allowance of zero is not one a process can run
/// inside at all. A *small* allowance is accepted and carves to a budget of
/// zero, which is the arm above.
#[test]
fn zero_is_refused_for_both_flags() {
    let dump = fixture(16, "edge_cases", "default");
    let jobs = query(&dump, "public.widgets", &["--jobs", "0"]);
    assert!(!jobs.status.success());
    assert!(stderr_of(&jobs).contains("--jobs 1 is the serial path"), "{}", stderr_of(&jobs));

    let memory = query(&dump, "public.widgets", &["--memory", "0"]);
    assert!(!memory.status.success());
    assert!(stderr_of(&memory).contains("no room to run in"), "{}", stderr_of(&memory));
}
