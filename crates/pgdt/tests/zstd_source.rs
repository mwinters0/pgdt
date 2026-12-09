//! `pgdt` against zstd input, end to end: what the binary does with the file
//! `pg_dump -Fp --compress=zstd` writes, at its default level and in long
//! mode.

use std::path::{Path, PathBuf};

mod common;
use common::{
    COMPRESS_METHOD_VERSIONS, least_allowance, run, run_ok, stderr_of, zstd_fixture, zstd_frame,
    zstd_plaintext,
};

/// The flag sets `pg_dump` writes a zstd dump under: the default level, and
/// long mode, whose frame declares a 128 MiB window.
const FLAG_SETS: [&str; 2] = ["compress-zstd", "compress-zstd-long"];

/// `zstd` decompressed beside itself as `<name>.sql`, by a reader not ours.
fn plaintext_beside(zstd: &Path) -> PathBuf {
    let path = zstd.with_extension("");
    std::fs::write(&path, zstd_plaintext(&std::fs::read(zstd).unwrap())).unwrap();
    path
}

/// **A zstd dump reads as its plaintext reads**, at every major whose
/// `pg_dump` writes one and under both its flag sets: a cold `query` runs the
/// first pass and answers what the decompressed file answers, saving a map
/// that tiles what it covers, a `parse` writes the cache beside the dump, a
/// `query` through that cache answers the same again, and `info` describes
/// what it describes — the container in zstd's words, and never warned
/// non-seekable, a long frame's wide spacing holding the small dump in one
/// unit.
#[test]
fn a_zstd_dump_reads_as_its_plaintext() {
    for version in COMPRESS_METHOD_VERSIONS {
        for flag_set in FLAG_SETS {
            let at = format!("{version} {flag_set}");
            let dir = tempfile::tempdir().unwrap();
            let zstd = dir.path().join("dump.sql.zst");
            std::fs::copy(zstd_fixture(version, "edge_cases", flag_set), &zstd).unwrap();
            let plain = plaintext_beside(&zstd);
            let (zstd_arg, plain_arg) = (zstd.to_str().unwrap(), plain.to_str().unwrap());
            let cache = dir.path().join("dump.sql.zst.pgdt");

            for table in ["public.widgets", "logs.events", "public.escapes"] {
                let expected = run_ok(&["query", "--source", plain_arg, "--table", table]);
                let cold = run_ok(&["query", "--source", zstd_arg, "--table", table]);
                assert_eq!(cold, expected, "{at}: {table}, cold");
                assert!(cache.exists(), "{at}: a cold query saves the map it built");
                let info = run_ok(&["info", "--source", zstd_arg]);
                assert!(!info.contains("does not tile"), "{at}: {table}: {info}");
                std::fs::remove_file(&cache).unwrap();
                run_ok(&["parse", "--source", zstd_arg]);
                let warm = run_ok(&["query", "--source", zstd_arg, "--table", table]);
                assert_eq!(warm, expected, "{at}: {table}, through the cache");
            }
            run_ok(&["parse", "--source", plain_arg]);
            let described = |source: &str| {
                let info = run_ok(&["info", "--source", source, "--json"]);
                let info: serde_json::Value = serde_json::from_str(&info).unwrap();
                assert!(info["metadata"].is_object(), "{at}: {source} describes its tables");
                (info["metadata"].clone(), info["scanned_through"].clone())
            };
            assert_eq!(described(zstd_arg), described(plain_arg), "{at}: what info describes");

            let info: serde_json::Value =
                serde_json::from_str(&run_ok(&["info", "--source", zstd_arg, "--json"])).unwrap();
            let diagnostics = info["diagnostics"].as_array().expect("diagnostics is an array");
            assert!(
                !diagnostics.iter().any(|d| d["kind"].get("NonSeekableCompressedSource").is_some()),
                "{at}: {diagnostics:?}"
            );
            assert_eq!(info["compression"]["container"], "zstd", "{at}: {}", info["compression"]);
            let detail = run_ok(&["info", "--source", zstd_arg, "--detail"]);
            assert!(
                detail.contains("compression: zstd — 1 unit(s) in 1 frame(s), largest unit "),
                "{at}: {detail}"
            );
        }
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

/// **A zstd first pass says it ran, once, and that it reads serially**,
/// however many workers are stated, its pass having no decode to run ahead
/// (`docs/design/decisions.md`, "D64"): a cold `parse` says it started,
/// naming the codec, and that it completed, naming the units and frames the
/// index holds; a `parse` and an `info` over the complete cache it saved say
/// nothing of it.
#[test]
fn a_zstd_first_pass_is_announced_once_started_and_complete() {
    let dir = tempfile::tempdir().unwrap();
    let zstd = dir.path().join("dump.sql.zst");
    std::fs::copy(zstd_fixture(16, "edge_cases", "compress-zstd"), &zstd).unwrap();
    let zstd_arg = zstd.to_str().unwrap();

    for jobs in ["1", "3"] {
        let cache = dir.path().join(format!("at-{jobs}.pgdt"));
        let cache_arg = cache.to_str().unwrap();
        let stderr =
            stderr_ok(&["parse", "--source", zstd_arg, "--jobs", jobs, "--cache", cache_arg]);
        let (started, complete) = first_pass_lines(&stderr);
        assert_eq!((started.len(), complete.len()), (1, 1), "{jobs}: {stderr}");
        assert!(started[0].contains("codec=zstd"), "{jobs}: {stderr}");
        assert!(started[0].contains("reading serially while it builds the index"), "{stderr}");
        assert!(!started[0].contains("resum"), "a fresh pass resumes nothing: {stderr}");
        assert!(complete[0].contains("units=1 frames=1"), "{jobs}: {stderr}");
        assert!(stderr.find("first pass started") < stderr.find("first pass complete"));

        for args in [["parse", "--source", zstd_arg], ["info", "--source", zstd_arg]] {
            let args = [&args[..], &["--cache", cache_arg]].concat();
            let stderr = stderr_ok(&args);
            assert!(!stderr.contains("first pass"), "{args:?}: {stderr}");
        }
    }
}

/// A dump of two tables, `small` then `large` of `rows` rows, as one zstd
/// frame of `pg_dump`'s shape ([`zstd_frame`]).
fn two_table_zstd(dir: &Path, rows: u64) -> PathBuf {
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
    let path = dir.join("dump.sql.zst");
    std::fs::write(&path, zstd_frame(plain.as_bytes())).unwrap();
    path
}

/// **A resumed zstd first pass names the checkpoint it resumes from**: a
/// cold `query` stopped at a small table ahead of a large one saves an index
/// reaching only as far as its pass got, saying it started and not that it
/// completed, and the `parse` that resumes it says from which checkpoint,
/// then that it completed; the table the cold query stopped at reads the
/// same through the finished cache.
#[test]
fn a_resumed_zstd_first_pass_names_its_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let zstd = two_table_zstd(dir.path(), 200_000);
    let zstd_arg = zstd.to_str().unwrap();

    let output = run(&["query", "--source", zstd_arg, "--table", "public.small"]);
    let stderr = stderr_of(&output);
    assert!(output.status.success(), "{stderr}");
    let cold = String::from_utf8(output.stdout).unwrap();
    let (started, complete) = first_pass_lines(&stderr);
    assert_eq!((started.len(), complete.len()), (1, 0), "stopped short of the end: {stderr}");

    let stderr = stderr_ok(&["parse", "--source", zstd_arg]);
    let (started, complete) = first_pass_lines(&stderr);
    assert_eq!((started.len(), complete.len()), (1, 1), "{stderr}");
    assert!(started[0].contains("resuming from a saved checkpoint"), "{stderr}");
    assert!(started[0].contains("checkpoint=0 plaintext=0"), "{stderr}");
    assert!(complete[0].contains("frames=1"), "{stderr}");
    assert_eq!(run_ok(&["query", "--source", zstd_arg, "--table", "public.small"]), cold);
}

/// **A long frame's decode one reader cannot hold under a stated allowance is
/// refused before a byte is read**, by `parse` and by a cold `query` alike,
/// naming the `--memory` that reads it and writing no cache; the default
/// level's decode is read under the same allowance
/// (`docs/design/decisions.md`, "D288").
#[test]
fn a_long_frame_s_decode_past_one_reader_s_allowance_is_refused() {
    let version = COMPRESS_METHOD_VERSIONS[0];
    for flag_set in FLAG_SETS {
        let dir = tempfile::tempdir().unwrap();
        let zstd = dir.path().join("dump.sql.zst");
        std::fs::copy(zstd_fixture(version, "edge_cases", flag_set), &zstd).unwrap();
        let zstd_arg = zstd.to_str().unwrap();
        let parse = ["parse", "--source", zstd_arg, "--memory", "1g"];
        let query = ["query", "--source", zstd_arg, "--memory", "1g", "--table", "public.widgets"];
        if flag_set == "compress-zstd" {
            run_ok(&parse);
            continue;
        }
        for args in [&parse[..], &query[..]] {
            let output = run(args);
            let stderr = stderr_of(&output);
            assert!(!output.status.success(), "{flag_set} {}: {stderr}", args[0]);
            assert!(
                stderr.contains("not enough memory to decode this compressed input"),
                "{stderr}"
            );
            assert!(stderr.contains("--memory"), "{flag_set} {}: {stderr}", args[0]);
            assert!(!dir.path().join("dump.sql.zst.pgdt").exists(), "{}: no cache", args[0]);
        }
    }
}

/// **A later frame whose decode the run's floor cannot hold beside the first
/// frame's is refused where the first pass reaches it**, by `parse` and by a
/// cold `query` alike: a dump whose first frame is `pg_dump`'s default level
/// and whose rest is one `long` frame is planned under the first frame's
/// charge, so the least `--memory` its planning names starts the pass, which
/// refuses the long frame naming a larger one, and that reads the dump as
/// its plaintext reads (`docs/design/decisions.md`, "D288", "D289").
#[test]
fn a_later_long_frame_past_the_runs_floor_is_refused_where_the_pass_reaches_it() {
    let version = COMPRESS_METHOD_VERSIONS[0];
    let fixture = std::fs::read(zstd_fixture(version, "edge_cases", "compress-zstd")).unwrap();
    let plaintext = zstd_plaintext(&fixture);
    let mut long = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
    long.long_distance_matching(true).unwrap();
    std::io::Write::write_all(&mut long, &plaintext[100..]).unwrap();
    let mut bytes = zstd_frame(&plaintext[..100]);
    bytes.extend(long.finish().unwrap());

    let dir = tempfile::tempdir().unwrap();
    let zstd = dir.path().join("dump.sql.zst");
    std::fs::write(&zstd, &bytes).unwrap();
    let plain = dir.path().join("dump.sql");
    std::fs::write(&plain, &plaintext).unwrap();
    let (zstd_arg, plain_arg) = (zstd.to_str().unwrap(), plain.to_str().unwrap());
    let cache = dir.path().join("dump.sql.zst.pgdt");
    let table = "public.widgets";
    let parse = |memory: &str| run(&["parse", "--source", zstd_arg, "--memory", memory]);
    let query =
        |memory: &str| run(&["query", "--source", zstd_arg, "--memory", memory, "--table", table]);
    const REFUSED: &str = "not enough memory to decode this compressed input";

    let planned = stderr_of(&parse("400"));
    assert!(planned.contains(REFUSED) && !planned.contains("first pass started"), "{planned}");
    let first = least_allowance(&planned);
    let mut later = None;
    for cold in [false, true] {
        let _ = std::fs::remove_file(&cache);
        let output = if cold { query(&first) } else { parse(&first) };
        let stderr = stderr_of(&output);
        assert!(!output.status.success(), "{first}: {stderr}");
        assert!(stderr.contains("first pass started"), "{first}: planned, {stderr}");
        assert!(stderr.contains(REFUSED) && stderr.contains("(`--memory`)"), "{stderr}");
        later = Some(least_allowance(&stderr));
    }
    let later = later.unwrap();
    let _ = std::fs::remove_file(&cache);
    let read = query(&later);
    assert!(read.status.success(), "{later}: {}", stderr_of(&read));
    let expected = run_ok(&["query", "--source", plain_arg, "--table", table]);
    assert_eq!(String::from_utf8(read.stdout).unwrap(), expected, "{later}");
    let _ = std::fs::remove_file(&cache);
    assert!(parse(&later).status.success(), "{later}");
}
