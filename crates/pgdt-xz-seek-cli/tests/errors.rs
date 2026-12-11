//! What the tool says when it cannot: the exit codes, a command line
//! refused, the unsupported-check warning and its `2`, `-Q`/`-q`/`-v`, and
//! `Error`'s `Display` reaching stderr — a process-boundary check, since the
//! exit code and stderr are only observable across one.
//!
//! The terminal refusal is **not** here: it needs stdout to actually be a
//! terminal, which a test harness's piped output never is. `report::refuses_terminal`
//! is the pure decision the refusal reduces to, and it is unit-tested in
//! `src/report.rs` instead.

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn xz_seek_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_xz-seek"))
}

fn fixture(name: &str) -> PathBuf {
    pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds").join(name)
}

/// `--seektable none` unless `args` already names `--seektable`: this file's
/// question is failure reporting, not the sidecar's persistence, and a run that
/// opens successfully (`reserved-check.xz` under any `--verify`, `full`
/// refusing it only at the first read, after the sidecar is written) must not
/// leave a sidecar in the shared corpus for a later test to read back against
/// a fixture a regeneration has since changed.
fn run(args: &[&str]) -> Output {
    let mut full: Vec<&str> = args.to_vec();
    if !args.contains(&"--seektable") {
        full.extend(["--seektable", "none"]);
    }
    Command::new(xz_seek_bin()).args(&full).stdin(Stdio::null()).output().expect("the binary runs")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// A path this test run does not create, so `std::fs::File::open` fails and
/// the CLI reports an ordinary `io::Error` rather than a library one.
fn missing_path() -> PathBuf {
    std::env::temp_dir().join(format!("xz-seek-cli-test-missing-{}.xz", std::process::id()))
}

/// A nonexistent input is an ordinary error, exit `1`, named on
/// stderr.
#[test]
fn a_missing_file_exits_1_and_names_itself() {
    let path = missing_path();
    let out = run(&[path.to_str().unwrap(), "0"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(!stderr(&out).is_empty());
}

/// Every one of the library's variants exits `1`, whichever one it
/// was, and `Display` names it on stderr — checked over a representative
/// handful (`tests/taxonomy.rs`'s fixture-to-variant map already holds the
/// exhaustive one at the library level).
#[test]
fn library_errors_exit_1_with_display_on_stderr() {
    let cases: &[(&str, &str)] = &[
        ("not-xz.bin", "not an xz file"),
        ("truncated-block.xz", "truncated xz file"),
        ("corrupt-index.xz", "stream index disagrees"),
    ];
    for (name, expect) in cases {
        let path = fixture(name);
        let out = run(&[path.to_str().unwrap(), "0"]);
        assert_eq!(out.status.code(), Some(1), "{name}: {}", stderr(&out));
        assert!(out.stdout.is_empty(), "{name}");
        let err = stderr(&out);
        assert!(err.contains(expect), "{name}: stderr was {err:?}");
    }
}

/// XZ2: a reserved check id is a warning under the default
/// (`Streaming`) verify, not a refusal — the bytes are still exactly right,
/// and the exit status is `2`.
#[test]
fn a_reserved_check_warns_and_still_delivers_the_bytes() {
    let path = fixture("reserved-check.xz");
    let want =
        pgdt_xz_seek_harness::sweep::pipeline_bytes(&path, 0, 65_536).expect("`xz -dc | dd` runs");

    let out = run(&[path.to_str().unwrap(), "0"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(out.stdout, want);
    let err = stderr(&out);
    assert!(err.contains("warning"), "stderr was {err:?}");
    assert!(err.contains("0x5"), "stderr was {err:?}");
}

/// `--verify full` cannot deliver on a reserved check id, so it
/// refuses instead of warning — `Error::UnsupportedCheck`, before a byte
/// decodes.
#[test]
fn a_reserved_check_refuses_under_verify_full() {
    let path = fixture("reserved-check.xz");
    let out = run(&[path.to_str().unwrap(), "0", "--verify", "full"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let err = stderr(&out);
    assert!(err.contains("unsupported"), "stderr was {err:?}");
}

/// `-Q`/`--no-warn`: the exit status drops to `0`, and the warning still
/// prints — `-Q` "opts out of the exit status without losing the
/// warning".
#[test]
fn no_warn_keeps_the_message_and_drops_the_exit_status() {
    let path = fixture("reserved-check.xz");
    let out = run(&[path.to_str().unwrap(), "0", "-Q"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(!stderr(&out).is_empty());
}

/// `-q`: the warning stops printing, but the exit status is untouched —
/// `-Q` and `-q` are independent axes.
#[test]
fn quiet_once_silences_the_warning_but_not_the_exit_status() {
    let path = fixture("reserved-check.xz");
    let out = run(&[path.to_str().unwrap(), "0", "-q"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).is_empty());
}

/// `-qq`: an error report is suppressed too, but the exit status is still
/// `1` — quiet governs what prints, never what a run returns to the shell.
#[test]
fn quiet_twice_silences_an_error_report_but_not_its_exit_status() {
    let path = fixture("not-xz.bin");
    let out = run(&[path.to_str().unwrap(), "0", "-q", "-q"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).is_empty());
}

/// `-v`: an error report gains one extra detail — the input path, appended to
/// the same line — beyond the terse default.
#[test]
fn verbose_adds_the_file_to_an_error_report() {
    let path = fixture("not-xz.bin");
    let terse = stderr(&run(&[path.to_str().unwrap(), "0"]));
    let verbose = stderr(&run(&[path.to_str().unwrap(), "0", "-v"]));
    assert!(verbose.len() > terse.len(), "verbose was {verbose:?}");
    assert!(
        verbose.contains(path.file_name().unwrap().to_str().unwrap()),
        "verbose was {verbose:?}"
    );
}

/// `-Q` opts out of a *warning's* exit status only — an actual error still
/// exits `1`, by `xz`'s monotonicity: a warning flag never downgrades an
/// error.
#[test]
fn no_warn_does_not_touch_an_actual_error() {
    let path = fixture("not-xz.bin");
    let out = run(&[path.to_str().unwrap(), "0", "-Q"]);
    assert_eq!(out.status.code(), Some(1));
}

/// A command line `clap` refuses exits `1`, as `xz`'s bad usage does
/// (`docs/design/xz-invariants.md`, XZ21), never `2`, the warning's status;
/// so does one `Cli::validate` refuses, and help and version exit `0`.
#[test]
fn a_command_line_that_does_not_parse_exits_1() {
    let path = fixture("one-block.xz");
    let path = path.to_str().unwrap();
    for args in [
        &[path, "0", "--no-such-flag"][..],
        &[],
        &[path, "not-a-size"],
        &[path, "0", "--verify", "bogus"],
        &[path, "0", "--robot"],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {}", stderr(&out));
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(!stderr(&out).is_empty(), "{args:?}");
    }
    for flag in ["--help", "--version"] {
        let out = run(&[flag]);
        assert_eq!(out.status.code(), Some(0), "{flag}: {}", stderr(&out));
        assert!(!out.stdout.is_empty(), "{flag}");
    }
}
