//! The byte oracle, with a process boundary around it:
//!
//! > `xz-seek f START STOP` must equal `xz -dc f | dd
//! > iflag=skip_bytes,count_bytes skip=START count=STOP-START`
//!
//! run against the *compiled binary* rather than against the library
//! directly — the harness's own byte-sweep property, with `xz-seek` itself
//! standing in for `read_at`/`read_range`.
//!
//! **Scope.** This is not a second byte sweep: `tests/sweep.rs` already runs
//! the exhaustive `(offset, len)` property over `read_at`, gated. What is
//! under test here is the CLI's own wiring — that `START`/`STOP` become the
//! right `read_range` call, that `-T`/`-M`/`--verify`/`--ignore-check` reach
//! the reader without changing the bytes, and that both `stdout` and `-o`
//! deliver them — so a handful of ranges per fixture is enough, and the
//! fixtures are [`pgdt_xz_seek_harness::sweep::swept_fixtures`]'s list: every intact one
//! but `reserved-check.xz` (needs the unsupported-check warning and the exit
//! codes, which are `tests/errors.rs`'s) and `bulk-blocks.xz` (256 restarts asking
//! `many-blocks.xz`'s question, excluded there for the same cost reason).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use pgdt_xz_seek_harness::sweep::pipeline_bytes;

fn xz_seek_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_xz-seek"))
}

fn fixture(name: &str) -> PathBuf {
    pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds").join(name)
}

/// A fixture's uncompressed size, read through the library — the same value
/// `reader.index().uncompressed_size()` gives the CLI itself.
fn uncompressed_size(path: &Path) -> u64 {
    pgdt_xz_seek::Reader::new(std::fs::File::open(path).expect("the fixture opens"))
        .expect("the fixture walks")
        .index()
        .uncompressed_size()
}

/// Run `xz-seek FILE START [STOP] [extra...]` and return its stdout. Panics on
/// a nonzero exit — every case this file builds is a range the tool must
/// serve.
///
/// `--seektable none` unless `extra` already names `--seektable`: this file's
/// question is the byte oracle, not the sidecar's persistence, and it must not leave
/// a sidecar in the shared corpus for some later test to read back against a
/// fixture a regeneration has since changed.
fn xz_seek_read(path: &Path, start: u64, stop: Option<u64>, extra: &[&str]) -> Vec<u8> {
    let mut cmd = Command::new(xz_seek_bin());
    cmd.arg(path).arg(start.to_string());
    if let Some(stop) = stop {
        cmd.arg(stop.to_string());
    }
    cmd.args(extra);
    if !extra.contains(&"--seektable") {
        cmd.args(["--seektable", "none"]);
    }
    let out = cmd.stdin(Stdio::null()).output().expect("the binary runs");
    assert!(
        out.status.success(),
        "{path:?} {start}..{stop:?} {extra:?}: exit {:?}, stderr {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// The ranges to check for one fixture, from its uncompressed size alone: the
/// whole file, the first and last byte, a span across the middle third, an
/// empty range, and runs at and past the end — the shapes a positioned read
/// can be wrong about that do not require knowing the file's block layout
/// (`tests/sweep.rs`'s structured pairs already cover those, under
/// `read_at`).
fn ranges_for(size: u64) -> Vec<(u64, Option<u64>)> {
    let mut out = vec![(0, None), (0, Some(1))];
    if size > 0 {
        out.push((size - 1, Some(size)));
    }
    // A span across the middle third. Guarded to `size >= 3` so `2 * size /
    // 3` is never zero — a literal `0` STOP reads as "end of file",
    // not as zero, so a computed stop of `0` here would silently test the
    // whole-file case a second time instead of a mid-file span.
    if size >= 3 {
        out.push((size / 3, Some(2 * size / 3)));
    }
    if size > 1 {
        out.push((size / 2, Some(size / 2))); // empty, mid-file
    }
    out.push((size, Some(size + 4_096))); // starts exactly at EOF
    out.push((size + 10, Some(size + 20))); // wholly past EOF
    out
}

/// What the oracle answers for one range: `stop = None` means "to EOF", which
/// is `size - start` bytes of the literal pipeline — [`pipeline_bytes`] with
/// `len = 0` returns an empty vector without spawning anything, so an empty
/// range costs nothing extra.
fn oracle(path: &Path, start: u64, stop: Option<u64>, size: u64) -> Vec<u8> {
    let len = match stop {
        Some(stop) => stop.saturating_sub(start),
        None => size.saturating_sub(start),
    };
    pipeline_bytes(path, start, len as usize).expect("`xz -dc | dd` runs")
}

#[test]
fn the_read_path_agrees_with_the_literal_pipeline_over_the_corpus() {
    for name in pgdt_xz_seek_harness::sweep::swept_fixtures() {
        let path = fixture(name);
        let size = uncompressed_size(&path);
        for (start, stop) in ranges_for(size) {
            let got = xz_seek_read(&path, start, stop, &[]);
            let want = oracle(&path, start, stop, size);
            assert_eq!(got, want, "{name} at {start}..{stop:?}");
        }
    }
}

/// `-o` writes the same bytes a default invocation sends to stdout.
#[test]
fn minus_o_writes_what_stdout_would_have() {
    let path = fixture("many-blocks.xz");
    let size = uncompressed_size(&path);
    let via_stdout = xz_seek_read(&path, 0, Some(size), &[]);

    let out_path =
        std::env::temp_dir().join(format!("xz-seek-cli-test-minus-o-{}.out", std::process::id()));
    let status = Command::new(xz_seek_bin())
        .arg(&path)
        .arg("0")
        .arg(size.to_string())
        .arg("-o")
        .arg(&out_path)
        .arg("--seektable")
        .arg("none")
        .status()
        .expect("the binary runs");
    assert!(status.success());
    let via_file = std::fs::read(&out_path).expect("the output file exists");
    let _ = std::fs::remove_file(&out_path);
    assert_eq!(via_file, via_stdout);
}

/// `--verify`'s three states and `--ignore-check` all agree on an intact
/// file: on the `read_range` path they cannot disagree on the bytes,
/// only on what a reserved check id does, and that is not this fixture.
#[test]
fn every_verify_state_agrees_on_an_intact_fixture() {
    let path = fixture("check-crc64.xz");
    let size = uncompressed_size(&path);
    let baseline = xz_seek_read(&path, 0, Some(size), &[]);

    for flag in ["full", "streaming", "off"] {
        let got = xz_seek_read(&path, 0, Some(size), &["--verify", flag]);
        assert_eq!(got, baseline, "--verify {flag}");
    }
    let got = xz_seek_read(&path, 0, Some(size), &["--ignore-check"]);
    assert_eq!(got, baseline, "--ignore-check");
}

/// `-T`'s worker count changes nothing about the bytes, over a fixture with
/// enough blocks for more than one worker to matter.
#[test]
fn thread_count_does_not_change_the_bytes() {
    let path = fixture("many-blocks.xz");
    let size = uncompressed_size(&path);
    let baseline = xz_seek_read(&path, 0, Some(size), &[]);

    for threads in ["1", "0", "4"] {
        let got = xz_seek_read(&path, 0, Some(size), &["-T", threads]);
        assert_eq!(got, baseline, "-T {threads}");
    }
}
