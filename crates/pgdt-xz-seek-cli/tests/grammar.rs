//! The size-suffix grammar's own evidence requirement: a table of inputs
//! pins acceptance against the reference rather than against our reading of
//! `util.c`.
//!
//! The reference is `xz -T1 --block-size=<S> -c </dev/null`, which parses
//! every value through the same `str_to_uint64` this grammar is a strict
//! superset of (`docs/design/xz-invariants.md`, XZ20). `--block-size`'s own
//! range is `[0, LZMA_VLI_MAX]` (`xz/src/xz/args.c`), wide enough that every
//! shared-grammar input below lands well inside it — a value that landed
//! outside would fail for a range reason, not a grammar one, and muddy the
//! comparison.
//!
//! This is a process-boundary differential, the byte oracle's own shape
//! applied to the grammar rather than to bytes: it runs the compiled
//! `xz-seek` binary and the system `xz`, and compares accept/reject, never
//! an exit value or the wording of an error (`docs/design/decisions.md`,
//! "D264": what only a process boundary shows is asserted here, not in
//! `src/`).
//!
//! The `max`, `-T`, `-M`, `--index` and `--verify` cases are no differential,
//! `xz` having no range, no `--index` and no `--verify`: they are wiring,
//! asserting across the process what `src/cli.rs` parses (`parse_start`,
//! `parse_plain_size`, `parse_memlimit`, `Cli::validate`, clap's conflict),
//! `-M 1`'s refusal being the library's, of a dictionary over the limit.

use std::path::PathBuf;
use std::process::{Command, Stdio};

/// A real, intact fixture: every acceptance here but `--index`'s walks this
/// file, and reads it where START falls inside. Any small intact fixture works — these tests never look past
/// accept-vs-reject, and the byte-level property is `tests/read.rs`'s.
fn file() -> PathBuf {
    pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds").join("one-block.xz")
}

fn xz_seek_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_xz-seek"))
}

/// Whether `xz-seek FILE <args>` accepts the command line.
///
/// Defaults to `--seektable none` unless `args` already names `--seektable`
/// itself: every case here but `--index`'s own grammar opens the shared
/// `file()` fixture — a syntactically valid command line actually walks it,
/// and reads it where START falls inside — and this is a grammar check, not a sidecar
/// one: it must not leave a sidecar in the corpus for a later test to read
/// back against a fixture a regeneration has since changed.
fn xz_seek_accepts(args: &[&str]) -> bool {
    let mut full: Vec<&str> = args.to_vec();
    if !args.contains(&"--seektable") {
        full.extend(["--seektable", "none"]);
    }
    Command::new(xz_seek_bin())
        .arg(file())
        .args(&full)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the xz-seek binary runs")
        .success()
}

/// Whether `xz -T1 --block-size=<value>` accepts the string as a size.
fn xz_block_size_accepts(value: &str) -> bool {
    Command::new("xz")
        .args(["-T1", "--block-size", value, "-c"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the system xz runs")
        .success()
}

/// Strings in the grammar `xz` and this tool share: plain digits, the
/// base-2 `k`/`m`/`g` suffixes with their `i`/`iB`/`B` tails, a leading
/// blank, and the forms that are invalid in both.
const SHARED_GRAMMAR: &[&str] = &[
    "0", "5", "1k", "1K", "1Ki", "1KiB", "1kB", "1KB", "1m", "1M", "1Mi", "1MiB", "1MB", "1g",
    "1G", "1Gi", "1GiB", "1GB", "1ki",
    // Accepted by both: a leading blank, which each skips.
    " 5",
    // Invalid in both: wrong case in the tail, a stray letter, punctuation,
    // a sign, a trailing blank.
    "", "1kb", "1KIB", "1Kib", "+5", "-5", "5.0", "0x5", "5 ", "max9", "9max",
];

/// This tool's own extension over `xz`'s grammar: `t`/`T` (2^40) and `p`/`P`
/// (2^50), which `xz`'s suffix chain does not have at all.
const EXTENSION_SUFFIXES: &[&str] = &["1t", "1T", "1TiB", "1p", "1P", "1PiB"];

#[test]
fn the_shared_grammar_agrees_with_xz_block_size() {
    for &input in SHARED_GRAMMAR {
        let ours = xz_seek_accepts(&[input]);
        let xzs = xz_block_size_accepts(input);
        assert_eq!(ours, xzs, "{input:?}: xz-seek accepted={ours}, xz --block-size accepted={xzs}");
    }
}

#[test]
fn the_added_suffixes_are_accepted_here_and_nowhere_in_xz() {
    for &input in EXTENSION_SUFFIXES {
        assert!(xz_seek_accepts(&[input]), "{input:?} should be accepted here");
        assert!(!xz_block_size_accepts(input), "{input:?} should still be beyond xz's own grammar");
    }
}

#[test]
fn max_is_refused_for_start_and_means_end_of_file_for_stop() {
    assert!(!xz_seek_accepts(&["max"]), "'max' must be refused as START");
    assert!(xz_seek_accepts(&["0", "max"]), "'max' must be accepted as STOP");
}

#[test]
fn start_reaches_the_full_u64_range_xz_block_size_does_not() {
    let u64_max = "18446744073709551615";
    assert!(xz_seek_accepts(&[u64_max]));
    assert!(!xz_block_size_accepts(u64_max));
}

#[test]
fn start_is_required_unless_index() {
    assert!(!xz_seek_accepts(&[]), "START is required");

    // `--index` needs a sidecar path to write; a scratch path, not
    // the default, so this grammar check leaves the shared corpus untouched.
    let table =
        std::env::temp_dir().join(format!("xz-seek-cli-grammar-index-{}.json", std::process::id()));
    let table = table.to_str().unwrap();
    assert!(xz_seek_accepts(&["--index", "--seektable", table]), "--index takes no range");
    assert!(
        !xz_seek_accepts(&["--index", "0", "--seektable", table]),
        "--index refuses a range rather than ignoring it"
    );
    assert!(
        !xz_seek_accepts(&["--index", "0", "100", "--seektable", table]),
        "--index refuses a range rather than ignoring it"
    );
    let _ = std::fs::remove_file(table);
}

#[test]
fn ignore_check_and_verify_conflict() {
    assert!(!xz_seek_accepts(&["0", "--ignore-check", "--verify", "off"]));
    assert!(xz_seek_accepts(&["0", "--ignore-check"]));
    assert!(xz_seek_accepts(&["0", "--verify", "off"]));
    assert!(xz_seek_accepts(&["0", "--verify", "full"]));
    assert!(xz_seek_accepts(&["0", "--verify", "streaming"]));
    assert!(!xz_seek_accepts(&["0", "--verify", "bogus"]));
}

#[test]
fn threads_refuse_max_and_memlimit_takes_xz_s_special_values() {
    assert!(xz_seek_accepts(&["0", "-T", "4"]));
    assert!(xz_seek_accepts(&["0", "-T", "0"]));
    assert!(!xz_seek_accepts(&["0", "-T", "max"]));
    assert!(xz_seek_accepts(&["0", "-M", "128MiB"]));
    assert!(!xz_seek_accepts(&["0", "-M", "not-a-size"]));
    // A limit under the fixture's dictionary refuses its block; `0` is the
    // default, which admits it, and `max` admits every block.
    assert!(!xz_seek_accepts(&["0", "-M", "1"]));
    assert!(xz_seek_accepts(&["0", "-M", "0"]));
    assert!(xz_seek_accepts(&["0", "-M", "max"]));
}

#[test]
fn version_reports_the_build_configuration() {
    let output =
        Command::new(xz_seek_bin()).arg("--version").output().expect("the xz-seek binary runs");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("xz-seek"));
    assert!(stdout.contains("backends: "));
    assert!(stdout.contains("check implementation: "));
}

#[test]
fn help_and_version_need_no_file_argument() {
    // `--help` and `--version` are `clap`'s built-in early-exit actions, so
    // they short-circuit before the otherwise-required `FILE`/`START` are
    // checked at all — the same property `xz --version` and `xz --help`
    // have.
    assert!(
        Command::new(xz_seek_bin())
            .arg("--help")
            .stdout(Stdio::null())
            .status()
            .expect("runs")
            .success()
    );
    assert!(
        Command::new(xz_seek_bin())
            .arg("--version")
            .stdout(Stdio::null())
            .status()
            .expect("runs")
            .success()
    );
}
