//! The plan surface, across a process boundary: `--dry-run`, `--robot`, and
//! the third of the assertions that stand in for a figure — a budget too
//! small for one worker clamps and reports rather than refusing the run. The
//! arithmetic and the two pure functions it is built from
//! (`plan::resolve_workers`, `Cli::resolved_budget`, and the second
//! assertion, about a 128 MiB-block file) are unit-tested in `src/plan.rs`
//! and `src/cli.rs`; this file is only what needs a real process — exit
//! status and what actually reaches stdout.

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn xz_seek_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_xz-seek"))
}

fn fixture(name: &str) -> PathBuf {
    pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds").join(name)
}

/// `--seektable none` unless `args` already names `--seektable`, the same
/// discipline every other test file in this crate keeps: this file's
/// question is the plan surface, not the sidecar's persistence, and a run must not
/// leave a sidecar in the shared corpus for a later test to read back against
/// a fixture a regeneration has since changed.
fn run(args: &[&str]) -> Output {
    let mut full: Vec<&str> = args.to_vec();
    if !args.contains(&"--seektable") {
        full.extend(["--seektable", "none"]);
    }
    Command::new(xz_seek_bin()).args(&full).stdin(Stdio::null()).output().expect("the binary runs")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `--dry-run` reports the plan and reads no bytes of the range.
#[test]
fn dry_run_reports_and_delivers_no_range_bytes() {
    let path = fixture("many-blocks.xz");
    let out = run(&[path.to_str().unwrap(), "0", "1", "--dry-run"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {:?}", stdout(&out));
    let text = stdout(&out);
    assert!(text.contains("worker"), "stdout was {text:?}");
}

/// The report names the ceiling on the dictionary the footprint charges:
/// `-M` times the admitted worker count, which bounds a term already inside
/// the reported figure rather than sitting on top of it — rather than leaving
/// that arithmetic to the manual.
#[test]
fn dry_run_names_the_dictionary_ceiling() {
    let path = fixture("many-blocks.xz");
    let out = run(&[path.to_str().unwrap(), "0", "1", "--dry-run", "-M", "1MiB"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {:?}", stdout(&out));
    let text = stdout(&out);
    assert!(text.contains("dictionary"), "stdout was {text:?}");
    assert!(text.contains("cannot exceed"), "stdout was {text:?}");
    // One block, one worker, so the ceiling is exactly one `-M`: 1 MiB.
    assert!(text.contains("1048576"), "stdout was {text:?}");
}

/// `--robot` reports the same plan machine-parsably: the same underlying
/// numbers, in a shape a script can pull apart.
#[test]
fn robot_reports_the_plan_machine_parsably() {
    let path = fixture("many-blocks.xz");
    let out = run(&[path.to_str().unwrap(), "0", "1", "--dry-run", "--robot"]);
    assert_eq!(out.status.code(), Some(0));
    let text = stdout(&out);
    for key in [
        "workers=",
        "requested_workers=",
        "blocks=",
        "budget=",
        "footprint=",
        "fits=",
        "dictionary_ceiling=",
    ] {
        assert!(text.contains(key), "stdout was {text:?}");
    }
}

/// The `--robot` `dictionary_ceiling` key is the same `-M` × workers
/// arithmetic as the human report, at a non-default `-M` — and the
/// `dictionary` key it replaced is gone, since a script summing that against
/// `footprint` now double-counts.
#[test]
fn robot_dictionary_ceiling_key_is_memlimit_times_admitted_workers() {
    let path = fixture("many-blocks.xz");
    let out = run(&[path.to_str().unwrap(), "0", "1", "--dry-run", "--robot", "-M", "2MiB"]);
    assert_eq!(out.status.code(), Some(0));
    let text = stdout(&out);
    // One block, one worker, at `-M 2MiB`.
    assert!(text.contains("dictionary_ceiling=2097152"), "stdout was {text:?}");
    assert!(!text.contains("\tdictionary="), "stdout was {text:?}");
}

/// `--index --dry-run` is refused rather than silently doing nothing —
/// `--index` has no range to plan.
#[test]
fn dry_run_and_index_together_are_refused() {
    let path = fixture("many-blocks.xz");
    let table = std::env::temp_dir()
        .join(format!("xz-seek-cli-test-dry-run-index-{}.json", std::process::id()));
    let out = Command::new(xz_seek_bin())
        .arg(&path)
        .arg("--index")
        .arg("--dry-run")
        .arg("--seektable")
        .arg(&table)
        .stdin(Stdio::null())
        .output()
        .expect("the binary runs");
    assert_eq!(out.status.code(), Some(1));
    let _ = std::fs::remove_file(&table);
}

/// The third assertion: a budget too small for even one worker clamps to
/// one and reports `fits=false` — never a refusal.
#[test]
fn a_budget_too_small_for_one_worker_clamps_and_reports() {
    let path = fixture("many-blocks.xz");
    let out = run(&[path.to_str().unwrap(), "0", "1", "--dry-run", "--robot", "--budget", "1"]);
    assert_eq!(out.status.code(), Some(0));
    let text = stdout(&out);
    assert!(text.contains("workers=1"), "stdout was {text:?}");
    assert!(text.contains("fits=false"), "stdout was {text:?}");
}

/// The same tiny budget does not refuse a *real* read: it still delivers
/// exactly the oracle's bytes, clamped to one worker rather than erroring.
#[test]
fn a_tiny_budget_still_delivers_the_right_bytes() {
    let path = fixture("many-blocks.xz");
    let want =
        pgdt_xz_seek_harness::sweep::pipeline_bytes(&path, 0, 65_536).expect("`xz -dc | dd` runs");
    let out = run(&[path.to_str().unwrap(), "0", "65536", "--budget", "1"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {:?}", stdout(&out));
    assert_eq!(out.stdout, want);
}

/// `0` means unbounded, `-M`'s own idiom, and changes nothing about the
/// bytes delivered.
#[test]
fn budget_zero_is_unbounded_and_the_bytes_still_agree() {
    let path = fixture("many-blocks.xz");
    let want =
        pgdt_xz_seek_harness::sweep::pipeline_bytes(&path, 0, 65_536).expect("`xz -dc | dd` runs");
    let out = run(&[path.to_str().unwrap(), "0", "65536", "--budget", "0"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout, want);
}
