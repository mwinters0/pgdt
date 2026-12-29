//! `pgdt` against lz4 input, end to end: what the binary does with the file
//! `pg_dump -Fp --compress=lz4` writes.

use std::path::{Path, PathBuf};

mod common;
use common::{
    COMPRESS_METHOD_VERSIONS, lz4_fixture, lz4_frame, lz4_plaintext, remove_cache, run, run_ok,
    stderr_of,
};

/// `lz4` decompressed beside itself as `<name>.sql`, by a reader not ours.
fn plaintext_beside(lz4: &Path) -> PathBuf {
    let path = lz4.with_extension("");
    std::fs::write(&path, lz4_plaintext(&std::fs::read(lz4).unwrap())).unwrap();
    path
}

/// **An lz4 dump reads as its plaintext reads**, at every major whose
/// `pg_dump` writes one: a cold `query` runs the first pass and answers what
/// the decompressed file answers, saving a map that tiles what it covers, a
/// `parse` writes the cache beside the dump, a `query` through that cache
/// answers the same again, and `info` describes what it describes — the
/// container in lz4's words, and never warned non-seekable.
#[test]
fn an_lz4_dump_reads_as_its_plaintext() {
    for version in COMPRESS_METHOD_VERSIONS {
        let dir = tempfile::tempdir().unwrap();
        let lz4 = dir.path().join("dump.sql.lz4");
        std::fs::copy(lz4_fixture(version, "edge_cases", "compress-lz4"), &lz4).unwrap();
        let plain = plaintext_beside(&lz4);
        let (lz4_arg, plain_arg) = (lz4.to_str().unwrap(), plain.to_str().unwrap());
        let cache = dir.path().join("dump.sql.lz4.pgdt");

        for table in ["public.widgets", "logs.events", "public.escapes"] {
            let expected = run_ok(&["query", "--source", plain_arg, "--table", table]);
            let cold = run_ok(&["query", "--source", lz4_arg, "--table", table]);
            assert_eq!(cold, expected, "{version}: {table}, cold");
            assert!(cache.exists(), "{version}: a cold query saves the map it built");
            let info = run_ok(&["info", "--source", lz4_arg]);
            assert!(!info.contains("does not tile"), "{version}: {table}: {info}");
            remove_cache(&cache);
            run_ok(&["parse", "--source", lz4_arg]);
            let warm = run_ok(&["query", "--source", lz4_arg, "--table", table]);
            assert_eq!(warm, expected, "{version}: {table}, through the cache");
        }
        run_ok(&["parse", "--source", plain_arg]);
        let described = |source: &str| {
            let info = run_ok(&["info", "--source", source, "--json"]);
            let info: serde_json::Value = serde_json::from_str(&info).unwrap();
            assert!(info["metadata"].is_object(), "{version}: {source} describes its tables");
            (info["metadata"].clone(), info["scanned_through"].clone())
        };
        assert_eq!(described(lz4_arg), described(plain_arg), "{version}: what info describes");

        let info: serde_json::Value =
            serde_json::from_str(&run_ok(&["info", "--source", lz4_arg, "--json"])).unwrap();
        let diagnostics = info["diagnostics"].as_array().expect("diagnostics is an array");
        assert!(
            !diagnostics.iter().any(|d| d["kind"].get("NonSeekableCompressedSource").is_some()),
            "{version}: {diagnostics:?}"
        );
        assert_eq!(info["compression"]["container"], "lz4", "{version}: {}", info["compression"]);
        let detail = run_ok(&["info", "--source", lz4_arg, "--detail"]);
        assert!(
            detail.contains("compression: lz4 — 1 pallet(s) in 1 frame(s), largest pallet "),
            "{version}: {detail}"
        );
    }
}

/// The status lines naming a first pass in `stderr`: those saying it
/// started, and those saying it completed.
fn first_pass_lines(stderr: &str) -> (Vec<&str>, Vec<&str>) {
    let lines = |what: &str| stderr.lines().filter(|l| l.contains(what)).collect::<Vec<_>>();
    (lines("first pass started"), lines("first pass complete"))
}

/// `args` run to success, and what it wrote to stderr.
fn stderr_ok(args: &[&str]) -> String {
    let output = run(args);
    let stderr = stderr_of(&output);
    assert!(output.status.success(), "{args:?}: {stderr}");
    stderr
}

/// **An lz4 first pass says it ran, once, and that it reads serially**,
/// however many workers are stated, its pass having no decode to run ahead
/// (`docs/design/decisions.md`, "D64"): a cold `parse` says it started,
/// naming the codec, and that it completed, naming the pallets and frames the
/// index holds; a `parse` and an `info` over the complete cache it saved say
/// nothing of it.
#[test]
fn an_lz4_first_pass_is_announced_once_started_and_complete() {
    let dir = tempfile::tempdir().unwrap();
    let lz4 = dir.path().join("dump.sql.lz4");
    std::fs::copy(lz4_fixture(16, "edge_cases", "compress-lz4"), &lz4).unwrap();
    let lz4_arg = lz4.to_str().unwrap();

    for jobs in ["1", "3"] {
        let cache = dir.path().join(format!("at-{jobs}.pgdt"));
        let cache_arg = cache.to_str().unwrap();
        let stderr =
            stderr_ok(&["parse", "--source", lz4_arg, "--jobs", jobs, "--cache", cache_arg]);
        let (started, complete) = first_pass_lines(&stderr);
        assert_eq!((started.len(), complete.len()), (1, 1), "{jobs}: {stderr}");
        assert!(started[0].contains("codec=lz4"), "{jobs}: {stderr}");
        assert!(started[0].contains("decoding serially while it builds the index"), "{stderr}");
        assert!(!started[0].contains("resum"), "a fresh pass resumes nothing: {stderr}");
        assert!(complete[0].contains("pallets=1 frames=1"), "{jobs}: {stderr}");
        assert!(stderr.find("first pass started") < stderr.find("first pass complete"));

        for args in [["parse", "--source", lz4_arg], ["info", "--source", lz4_arg]] {
            let args = [&args[..], &["--cache", cache_arg]].concat();
            let stderr = stderr_ok(&args);
            assert!(!stderr.contains("first pass"), "{args:?}: {stderr}");
        }
    }
}

/// A dump of two tables, `small` then `large` of `rows` rows, as one lz4
/// frame of `pg_dump`'s shape ([`lz4_frame`]).
fn two_table_lz4(dir: &Path, rows: u64) -> PathBuf {
    let mut plain = String::from("SET client_encoding = 'UTF8';\n\n");
    for (table, rows) in [("small", 50u64), ("large", rows)] {
        plain.push_str(&format!(
            "CREATE TABLE public.{table} (\n    id integer,\n    name text\n);\n\n\
             COPY public.{table} (id, name) FROM stdin;\n"
        ));
        for id in 1..=rows {
            plain.push_str(&format!(
                "{id}\trow {id} of {table}, {}\n",
                id.wrapping_mul(7919) % 10_007
            ));
        }
        plain.push_str("\\.\n\n");
    }
    let path = dir.join("dump.sql.lz4");
    std::fs::write(&path, lz4_frame(plain.as_bytes())).unwrap();
    path
}

/// **A resumed lz4 first pass names the checkpoint it resumes from**: a cold
/// `query` stopped at a small table ahead of a large one saves an index
/// reaching only as far as its pass got, saying it started and not that it
/// completed, and the `parse` that resumes it says from which checkpoint,
/// then that it completed; the table the cold query stopped at reads the
/// same through the finished cache.
#[test]
fn a_resumed_lz4_first_pass_names_its_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let lz4 = two_table_lz4(dir.path(), 200_000);
    let lz4_arg = lz4.to_str().unwrap();

    let output = run(&["query", "--source", lz4_arg, "--table", "public.small"]);
    let stderr = stderr_of(&output);
    assert!(output.status.success(), "{stderr}");
    let cold = String::from_utf8(output.stdout).unwrap();
    let (started, complete) = first_pass_lines(&stderr);
    assert_eq!((started.len(), complete.len()), (1, 0), "stopped short of the end: {stderr}");

    let stderr = stderr_ok(&["parse", "--source", lz4_arg]);
    let (started, complete) = first_pass_lines(&stderr);
    assert_eq!((started.len(), complete.len()), (1, 1), "{stderr}");
    assert!(started[0].contains("resuming from a saved checkpoint"), "{stderr}");
    assert!(started[0].contains("checkpoint=0 plaintext=0"), "{stderr}");
    assert!(complete[0].contains("frames=1"), "{stderr}");
    assert_eq!(run_ok(&["query", "--source", lz4_arg, "--table", "public.small"]), cold);
}
