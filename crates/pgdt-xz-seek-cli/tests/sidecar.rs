//! The sidecar: "read if it exists, written if it does not", `--index`,
//! `--seektable`'s default path and its `none`, and the four cases for a
//! sidecar that is already there — all a process-boundary check, since the
//! exit code and stderr are only observable across one.
//!
//! The envelope's own shape and its round trip through JSON are unit-tested
//! in `src/sidecar.rs`, in-process against every intact fixture; this file is the CLI's wiring around it.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn xz_seek_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_xz-seek"))
}

fn fixture(name: &str) -> PathBuf {
    pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds").join(name)
}

/// A private scratch directory for one test, under the process's own temp
/// dir plus the test's name — so no two tests, and no two runs, fight over a
/// sidecar path. Never the shared fixture corpus: `--index` and a fresh
/// `--seektable` both write, and the corpus is read by every other test file
/// too.
fn scratch_dir(test_name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join(format!("xz-seek-cli-sidecar-test-{test_name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the scratch dir creates");
    dir
}

/// A private copy of `name`, in `dir` — for the tests that need `FILE` itself
/// to live somewhere this process may write beside it (the default
/// `<FILE>.seektable` path).
fn copy_fixture(dir: &Path, name: &str) -> PathBuf {
    let dest = dir.join(name);
    std::fs::copy(fixture(name), &dest).expect("the fixture copies");
    dest
}

fn run(args: &[&str]) -> Output {
    Command::new(xz_seek_bin()).args(args).stdin(Stdio::null()).output().expect("the binary runs")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The whole plaintext, straight from `xz -dc` — the oracle for the
/// whole-file reads this file's tests make, with no `dd` count to size.
fn oracle_whole_file(path: &Path) -> Vec<u8> {
    Command::new("xz").args(["-dc", "--"]).arg(path).output().expect("xz runs").stdout
}

/// The first half: the path does not exist, so a read walks the file and
/// writes the sidecar — checked by reading it back through `--seektable` on a
/// second invocation and getting the same bytes.
#[test]
fn a_missing_sidecar_is_walked_and_then_written() {
    let dir = scratch_dir("missing-then-read");
    let path = copy_fixture(&dir, "many-blocks.xz");
    let table_path = dir.join("table.json");
    assert!(!table_path.exists());

    let first = run(&[path.to_str().unwrap(), "0", "--seektable", table_path.to_str().unwrap()]);
    assert!(first.status.success(), "{}", stderr(&first));
    assert!(table_path.exists(), "the walk should have written the sidecar");
    assert_eq!(first.stdout, oracle_whole_file(&path));

    let second = run(&[path.to_str().unwrap(), "0", "--seektable", table_path.to_str().unwrap()]);
    assert!(second.status.success(), "{}", stderr(&second));
    assert_eq!(second.stdout, first.stdout);
}

/// The default: `--seektable` omitted means `<FILE>.seektable`, which a plain
/// read writes.
#[test]
fn the_default_sidecar_path_is_file_dot_seektable() {
    let dir = scratch_dir("default-path");
    let path = copy_fixture(&dir, "one-block.xz");
    let default_path = PathBuf::from(format!("{}.seektable", path.display()));
    assert!(!default_path.exists());

    let out = run(&[path.to_str().unwrap(), "0"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        default_path.exists(),
        "a read with no --seektable should still write the default path"
    );
    assert_eq!(out.stdout, oracle_whole_file(&path));
}

/// `--seektable none`: neither read nor write.
#[test]
fn seektable_none_persists_nothing() {
    let dir = scratch_dir("none");
    let path = copy_fixture(&dir, "one-block.xz");
    let default_path = PathBuf::from(format!("{}.seektable", path.display()));

    let out = run(&[path.to_str().unwrap(), "0", "--seektable", "none"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(!default_path.exists(), "none must write nothing");
    assert_eq!(out.stdout, oracle_whole_file(&path));
}

/// `--index --seektable none` has nowhere to write, so `Cli::validate`
/// refuses it rather than silently doing nothing.
#[test]
fn index_with_seektable_none_is_refused() {
    let path = fixture("one-block.xz");
    let out = run(&[path.to_str().unwrap(), "--index", "--seektable", "none"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).to_lowercase().contains("sidecar"), "{}", stderr(&out));
}

/// `--index` builds the table and stops: no bytes to stdout, and the file it
/// writes reads back through an ordinary invocation with the same bytes a
/// walk-on-demand read would produce.
#[test]
fn index_mode_writes_a_table_a_later_read_uses() {
    let dir = scratch_dir("index-then-read");
    let path = copy_fixture(&dir, "many-blocks.xz");
    let table_path = dir.join("table.json");

    let indexed =
        run(&[path.to_str().unwrap(), "--index", "--seektable", table_path.to_str().unwrap()]);
    assert!(indexed.status.success(), "{}", stderr(&indexed));
    assert!(indexed.stdout.is_empty(), "--index decodes nothing");
    assert!(table_path.exists());

    let via_table_contents = std::fs::read_to_string(&table_path).expect("the sidecar is readable");
    let v: serde_json::Value =
        serde_json::from_str(&via_table_contents).expect("the sidecar is JSON");
    assert_eq!(v["version"], serde_json::json!(3));
    assert!(v["blocks"].as_array().unwrap().len() > 1, "many-blocks.xz has more than one block");

    let read = run(&[path.to_str().unwrap(), "0", "--seektable", table_path.to_str().unwrap()]);
    assert!(read.status.success(), "{}", stderr(&read));
    assert_eq!(read.stdout, oracle_whole_file(&path));
}

/// Case 2: a sidecar that is not valid JSON at all is an error, naming
/// the file, and it is left untouched rather than silently rewritten.
#[test]
fn an_unreadable_sidecar_is_an_error_and_the_file_is_left_alone() {
    let dir = scratch_dir("case-2-garbage");
    let path = copy_fixture(&dir, "one-block.xz");
    let table_path = dir.join("table.json");
    std::fs::write(&table_path, b"not json at all").unwrap();

    let out = run(&[path.to_str().unwrap(), "0", "--seektable", table_path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let err = stderr(&out);
    assert!(
        err.contains(table_path.to_str().unwrap()),
        "the message should name the sidecar: {err:?}"
    );

    let unchanged = std::fs::read(&table_path).unwrap();
    assert_eq!(unchanged, b"not json at all", "a bad sidecar is never silently rewritten");
}

/// Case 2, the version-mismatch flavor: valid JSON, wrong `version`
/// field.
#[test]
fn a_sidecar_with_the_wrong_version_is_an_error() {
    let dir = scratch_dir("case-2-version");
    let path = copy_fixture(&dir, "one-block.xz");
    let table_path = dir.join("table.json");
    std::fs::write(
        &table_path,
        br#"{"version":999,"compressed_file_size":0,"streams":[],"blocks":[]}"#,
    )
    .unwrap();

    let out = run(&[path.to_str().unwrap(), "0", "--seektable", table_path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

/// Case 3: the envelope parses, but describes a different file than the
/// one being read — `open_with_table`'s size cross-check refuses it, and the
/// message names the sidecar and says deleting it re-walks.
#[test]
fn a_table_for_the_wrong_file_names_the_sidecar_and_says_to_delete_it() {
    let dir = scratch_dir("case-3-mismatch");
    let a = copy_fixture(&dir, "one-block.xz");
    let b = copy_fixture(&dir, "many-blocks.xz");
    let table_path = dir.join("table.json");

    // A table that is internally valid for `b` cannot describe `a`, whose
    // compressed size differs — the exact fault `open_with_table`'s
    // `compressed_file_size` cross-check exists to catch.
    let indexed =
        run(&[b.to_str().unwrap(), "--index", "--seektable", table_path.to_str().unwrap()]);
    assert!(indexed.status.success(), "{}", stderr(&indexed));

    let out = run(&[a.to_str().unwrap(), "0", "--seektable", table_path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let err = stderr(&out);
    assert!(err.contains(table_path.to_str().unwrap()), "should name the sidecar: {err:?}");
    assert!(err.to_lowercase().contains("delete"), "should say deleting it re-walks: {err:?}");

    // Never silently rewritten, same as case 2.
    let untouched = std::fs::read_to_string(&table_path).unwrap();
    let v: serde_json::Value = serde_json::from_str(&untouched).unwrap();
    assert!(v["blocks"].as_array().unwrap().len() > 1, "still b's table, not rewritten to a's");
}

/// Case 4: a sidecar whose blocks tile the file but do not describe it opens,
/// and the read's failure names it, the file it may no longer match, and the
/// remedy; it is left untouched, and the remedy works.
#[test]
fn a_table_that_misdescribes_the_blocks_is_named_by_the_read_it_fails() {
    let dir = scratch_dir("case-4-misdescribes");
    let path = copy_fixture(&dir, "many-blocks.xz");
    let table_path = dir.join("table.json");
    let args = [path.to_str().unwrap(), "0", "--seektable", table_path.to_str().unwrap()];
    assert!(run(&args).status.success());

    // The boundary between the first two blocks, moved four bytes back.
    let mut v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&table_path).unwrap()).unwrap();
    let mut shift = |block: usize, field: &str, by: i64| {
        let n = v["blocks"][block][field].as_i64().unwrap();
        v["blocks"][block][field] = serde_json::json!(n + by);
    };
    shift(0, "unpadded_size", -4);
    shift(1, "compressed_offset", -4);
    shift(1, "unpadded_size", 4);
    let moved = serde_json::to_vec(&v).unwrap();
    std::fs::write(&table_path, &moved).unwrap();

    let out = run(&args);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    let hint = format!(
        "; the seek table came from {}; if {} has changed since it was written, delete it and \
         run again",
        table_path.display(),
        path.display()
    );
    assert!(err.trim_end().ends_with(&hint), "{err:?}");
    assert_eq!(std::fs::read(&table_path).unwrap(), moved, "never silently rewritten");

    std::fs::remove_file(&table_path).unwrap();
    let again = run(&args);
    assert!(again.status.success(), "{}", stderr(&again));
    assert_eq!(again.stdout, oracle_whole_file(&path));
}

/// A damaged file's read names no sidecar where the run walked the file
/// itself, though it wrote one, and names it once a later run reads it back.
#[test]
fn a_damaged_file_s_read_names_a_sidecar_only_where_it_read_one() {
    let dir = scratch_dir("damaged-file");
    let path = copy_fixture(&dir, "corrupt-payload-check.xz");
    let table_path = dir.join("table.json");
    let args = [path.to_str().unwrap(), "0", "--seektable", table_path.to_str().unwrap()];

    let walked = run(&args);
    assert_eq!(walked.status.code(), Some(1));
    assert!(table_path.exists(), "the walk should have written the sidecar");
    let walked = stderr(&walked);
    assert!(!walked.contains(table_path.to_str().unwrap()), "{walked:?}");

    let read_back = run(&args);
    assert_eq!(read_back.status.code(), Some(1));
    let read_back = stderr(&read_back);
    assert!(read_back.starts_with(walked.trim_end()), "{read_back:?}");
    assert!(read_back.contains(table_path.to_str().unwrap()), "{read_back:?}");
}

/// The atomic write: after a successful `--index`, only the final path
/// exists — no `.tmp.<pid>` sibling left behind.
#[test]
fn the_write_is_atomic_no_tmp_file_survives() {
    let dir = scratch_dir("atomic");
    let path = copy_fixture(&dir, "one-block.xz");
    let table_path = dir.join("table.json");

    let out =
        run(&[path.to_str().unwrap(), "--index", "--seektable", table_path.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));

    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp."))
        .collect();
    assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
}
