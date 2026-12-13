//! `pgdt` over a `--format=custom` archive: `info` answering from its table of
//! contents with no cache, and what refuses one
//! (`docs/design/decisions.md`, "D303"). What its map holds is
//! `pgdt-mapping`'s `tests/archive.rs`.

use std::io::Write;
use std::path::Path;

use common::oracle::Oracle;
use common::{lz4_frame, run, run_in, run_ok, stderr_of, stdout_of, zstd_frame};
use pgdt_fixtures::{archive_fixture, sandboxed};

mod common;

/// `info` over the archive `flag_set` of `schema` at v16, with no cache and
/// `flags` beside it.
fn info(schema: &str, flag_set: &str, flags: &[&str]) -> String {
    let path = archive_fixture(16, schema, flag_set).0;
    let args = [&["info", "--source", path.to_str().unwrap()], flags].concat();
    run_ok(&args)
}

/// **`info` states what the table of contents does**, decompressing nothing:
/// the completion by table and stored byte, the archive's own line, the schema
/// and the objects, and each table, not read.
#[test]
fn info_answers_from_the_table_of_contents() {
    insta::assert_snapshot!(info("edge_cases", "custom", &[]));
}

/// `--map` leads each entry's line by the dump ID `pg_restore -l` does.
#[test]
fn info_map_lists_the_entries_by_dump_id() {
    insta::assert_snapshot!(info("edge_cases", "custom", &["--map"]));
}

/// **An archive whose places are missing says so**, and counts no byte; one
/// uncompressed, and one of no rows, say what they are.
#[test]
fn info_says_where_the_places_are_missing() {
    for (flag_set, completion, method, missing) in [
        ("custom-pipe", "Scan completion: 0 of 6 table(s) read\n", "gzip", true),
        ("custom-cut", "Scan completion: 0 of 6 table(s) read\n", "gzip", true),
        ("custom-schema-only", "Scan completion: 0 of 0 table(s) read\n", "gzip", false),
        (
            "custom-uncompressed",
            "Scan completion: 0 of 6 table(s) read (0 of ",
            "uncompressed",
            false,
        ),
        ("custom-inserts", "Scan completion: 0 of 6 table(s) read (0 of ", "gzip", false),
    ] {
        let said = info("edge_cases", flag_set, &[]);
        assert!(said.contains(completion), "{flag_set}: {said}");
        let line = said.lines().find(|line| line.starts_with("archive: ")).unwrap();
        assert!(line.contains(&format!("version 1.15, {method}, created ")), "{flag_set}: {line}");
        assert_eq!(line.contains("does not say where"), missing, "{flag_set}: {line}");
        assert_eq!(said.contains("written as: INSERT"), flag_set == "custom-inserts", "{flag_set}");
    }
}

/// `--json` carries the archive's facts and entries, and each block's place as
/// the entry it is in, where a plain dump's is a number.
#[test]
fn info_json_names_each_block_s_entry() {
    let document: serde_json::Value =
        serde_json::from_str(&info("edge_cases", "custom", &["--json"])).unwrap();
    assert_eq!(document["container_kind"], "Custom");
    assert_eq!(document["archive"]["method"], "Gzip");
    let entries = document["archive"]["entries"].as_array().unwrap();
    let resolution = document["resolution"].as_array().unwrap();
    assert_eq!(resolution.len(), 6);
    for block in resolution {
        let entry = &block["header_offset"]["entry"];
        let place = entry["place"].as_u64().unwrap() as usize;
        assert_eq!(entries[place]["name"], *entry);
        assert_eq!(entry["table"], block["table"]);
    }
}

/// `info` over an archive writes no cache, and a parse of one holding no row
/// leaves one a later `info` answers from with the file gone.
#[test]
fn a_parse_of_no_rows_leaves_a_cache_and_info_none() {
    let (dir, path) =
        sandboxed(&archive_fixture(17, "edge_cases", "custom-schema-only").0, "a.dump");
    let source = path.to_str().unwrap();
    let cache = dir.path().join("a.dump.pgdt");
    let before = run_ok(&["info", "--source", source]);
    assert!(!cache.exists());
    let parsed = run_ok(&["parse", "--source", source]);
    assert!(parsed.contains("wrote cache to"), "{parsed}");
    assert!(!parsed.contains("already covers"), "{parsed}");
    assert_eq!(run_ok(&["info", "--source", source]), before);
    std::fs::remove_file(&path).unwrap();
    let offline = run_ok(&["info", "--cache", cache.to_str().unwrap()]);
    assert!(offline.contains("archive: --format=custom"), "{offline}");
}

/// What `args` is refused with, on stderr.
fn refused(args: &[&str]) -> String {
    let output = run(args);
    assert!(!output.status.success(), "{args:?}: {}", stdout_of(&output));
    stderr_of(&output)
}

/// **Rows are refused by the entry holding them**, by a `parse` and, naming the
/// table, by a `query`, and neither leaves a cache.
#[test]
fn an_archive_s_rows_are_refused_by_name() {
    let (dir, path) = sandboxed(&archive_fixture(16, "edge_cases", "custom").0, "a.dump");
    let source = path.to_str().unwrap();
    let parse = refused(&["parse", "--source", source]);
    assert!(parse.contains("a.dump: the rows of entry 3449 (TABLE DATA logs.events)"), "{parse}");
    let query = refused(&["query", "--source", source, "--table", "public.widgets"]);
    assert!(query.contains("`public.widgets` needs 1 block(s)"), "{query}");
    assert!(!dir.path().join("a.dump.pgdt").exists());
}

/// **An archive wrapped in a compression of the whole file, or fetched, is
/// refused as what it is**, under every codec and every command that reads, and
/// never scanned as text; as is another format's table of contents.
#[test]
fn an_archive_elsewhere_is_refused_by_name() {
    let archive = std::fs::read(archive_fixture(16, "edge_cases", "custom").0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&archive).unwrap();
    let wrapped = [
        write("a.gz", &gz.finish().unwrap()),
        write("a.lz4", &lz4_frame(&archive)),
        write("a.zst", &zstd_frame(&archive)),
    ];
    for source in &wrapped {
        for command in [
            &["parse", "--source", source][..],
            &["parse", "--preamble-only", "--source", source],
            &["query", "--source", source, "--table", "public.widgets"],
        ] {
            let said = refused(command);
            assert!(said.contains("the compressed file holds a `pg_dump` archive"), "{said}");
            assert!(said.contains(Path::new(source).file_name().unwrap().to_str().unwrap()));
        }
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), wrapped.len(), "no cache");

    let oracle = Oracle::serving(archive.clone()).start();
    let output = run_in(dir.path(), &["parse", "--source", &oracle.url()]);
    assert!(!output.status.success());
    let said = stderr_of(&output);
    assert!(said.contains("a `pg_dump` archive is not read from a server"), "{said}");

    let mut toc_dat = archive;
    toc_dat[10] = 3;
    let said = refused(&["info", "--source", &write("toc.dat", &toc_dat)]);
    assert!(said.contains("toc.dat: "), "{said}");
    assert!(said.contains("only a `--format=custom` file is"), "{said}");
}
