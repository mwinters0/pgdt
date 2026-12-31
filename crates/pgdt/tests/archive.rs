//! `pgdt` over an archive: `info` answering from its table of
//! contents with no cache, or inside a compression of the whole file after a
//! `--preamble-only` parse, what
//! refuses one (`docs/design/decisions.md`, "D303"), and a custom one's tables
//! queried as a plain dump's are ("D304"). What its
//! map holds is `pgdt-mapping`'s `tests/archive.rs`, and every table's rows
//! `pgdt-query`'s.

use std::io::Write;
use std::path::Path;

use common::oracle::Oracle;
use common::{lz4_frame, run, run_in, run_ok, stderr_of, stdout_of, zstd_frame};
use pgdt_fixtures::{
    WHOLE_FILE_SUFFIXES, archive_fixture, compressed_as, compressed_directory,
    decompressed_directory, directory_fixture, edge_cases_fixture, sandboxed, sandboxed_directory,
    tar_fixture, tar_members, tar_of,
};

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
        assert_eq!(entries[place]["method"], "Gzip");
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

/// `info` over the directory archive `flag_set` of `schema` at `version`, with
/// no cache and `flags` beside it.
fn info_directory(version: u32, schema: &str, flag_set: &str, flags: &[&str]) -> String {
    let path = directory_fixture(version, schema, flag_set);
    run_ok(&[&["info", "--source", path.to_str().unwrap()], flags].concat())
}

/// **`info` over a directory states what it does over a custom archive**, its
/// line naming the format and how its files of rows are compressed.
#[test]
fn info_answers_for_a_directory() {
    insta::assert_snapshot!(info_directory(16, "edge_cases", "directory", &[]));
}

/// `--map` gives each span its file's name and its place in that file.
#[test]
fn info_map_places_each_span_in_its_file() {
    insta::assert_snapshot!(info_directory(18, "objects", "directory", &["--map"]));
}

/// **`--json` gives a directory's spans their files, with `--detail` and
/// without**, and its entries the names their files were looked for and found
/// under.
#[test]
fn info_json_names_each_span_s_file() {
    for flags in [&["--json"][..], &["--json", "--detail"]] {
        let said = info_directory(16, "edge_cases", "directory", flags);
        let document: serde_json::Value = serde_json::from_str(&said).unwrap();
        assert_eq!(document["container_kind"], "Directory");
        assert_eq!(document["archive"]["format"], "Directory");
        let entries = document["archive"]["entries"].as_array().unwrap();
        let mut blocks = 0;
        for span in document["spans"].as_array().unwrap() {
            let (file, unread) = (&span["file"], &span["body"]["Data"]["Unread"]);
            let Some(place) = unread["start"]["entry"]["place"].as_u64() else {
                assert_eq!(file["name"], "toc.dat", "{span}");
                assert_eq!((&file["start"], &file["end"]), (&span["start"], &span["end"]));
                continue;
            };
            let entry = &entries[place as usize];
            assert_eq!(file["name"], entry["file"]["found"]);
            let stated = entry["file"]["stated"].as_str().unwrap();
            assert_eq!(file["name"], format!("{stated}.gz"));
            assert_eq!(file["start"], 0);
            let stored = span["end"].as_u64().unwrap() - span["start"].as_u64().unwrap();
            assert_eq!(file["end"], stored);
            blocks += 1;
        }
        assert_eq!(blocks, 6);
    }
}

/// **How a directory's files are compressed is what `info` finds their names to
/// say**, not its header, and one missing is said to be.
#[test]
fn info_says_what_a_directory_s_files_were_found_to_be() {
    let source = directory_fixture(18, "edge_cases", "directory-uncompressed");
    let (_dir, path) = sandboxed_directory(&source, "mydb.dir");
    let line = |path: &Path| {
        let said = run_ok(&["info", "--source", path.to_str().unwrap()]);
        said.lines().find(|line| line.starts_with("archive: ")).unwrap().to_owned()
    };
    assert!(line(&path).starts_with("archive: --format=directory, version 1.16, uncompressed, "));
    let files = std::fs::read_dir(&path).unwrap().map(|file| file.unwrap().path());
    let mut files: Vec<_> = files
        .filter(|file| file.extension().unwrap() == "dat" && !file.ends_with("toc.dat"))
        .collect();
    files.sort();
    std::fs::rename(&files[0], files[0].with_extension("dat.gz")).unwrap();
    assert!(line(&path).contains(", gzip and uncompressed, "), "{}", line(&path));
    let name = |file: &Path| file.file_name().unwrap().to_str().unwrap().to_owned();
    std::fs::remove_file(&files[1]).unwrap();
    let missing = format!("; not whole, its file `{}` missing", name(&files[1]));
    assert!(line(&path).ends_with(&missing), "{}", line(&path));
    std::fs::remove_file(&files[2]).unwrap();
    let two = "; not whole, 2 of its files missing or short, `";
    assert!(line(&path).contains(two), "{}", line(&path));
    let map = run_ok(&["info", "--map", "--source", path.to_str().unwrap()]);
    assert!(map.contains(&format!("\n{} (missing) ", name(&files[1]))), "{map}");
}

/// **A file of rows cut short is found so by the read of it**, its rows' end
/// missing or its gzip stream's alone, which a `parse` is refused by, naming the
/// file and saying what is true of either, once it has read every other; `info`
/// then says so, and a `query` of another table answers.
#[test]
fn a_short_file_is_refused_by_name_and_said_by_info() {
    for flag_set in ["directory-uncompressed", "directory"] {
        let source = directory_fixture(18, "edge_cases", flag_set);
        let (_dir, path) = sandboxed_directory(&source, "mydb.dir");
        let spelled = path.to_str().unwrap();
        let document: serde_json::Value =
            serde_json::from_str(&run_ok(&["info", "--source", spelled, "--json"])).unwrap();
        let entries = document["archive"]["entries"].as_array().unwrap();
        let widgets =
            entries.iter().find(|entry| entry["name"]["table"] == "public.widgets").unwrap();
        let name = widgets["file"]["found"].as_str().unwrap();
        let bytes = std::fs::read(path.join(name)).unwrap();
        let end = match flag_set {
            "directory" => {
                assert!(name.ends_with(".gz"), "{name}");
                // The last 4 bytes are the length its trailer states, so every
                // row and the `\.` still decode.
                bytes.len() - 4
            }
            _ => bytes.windows(3).rposition(|w| w == b"\\.\n").unwrap(),
        };
        std::fs::write(path.join(name), &bytes[..end]).unwrap();
        let said = refused(&["parse", "--source", spelled]);
        assert!(said.contains(&format!("`{name}`, holding the data of entry ")), "{said}");
        let how = "is cut short, ending before the end of its rows is marked or inside the \
                   compressed stream holding them, and only the tables";
        assert!(said.contains(how), "{said}");
        let info = run_ok(&["info", "--source", spelled]);
        assert!(info.contains(&format!("; not whole, its file `{name}` cut short\n")), "{info}");
        assert!(info.starts_with("Scan completion: 5 of 6 table(s) read ("), "{info}");
        run_ok(&["query", "--source", spelled, "--table", "logs.events"]);
    }
}

/// **A directory's compressed files are read**, by a `parse` and by a `query`,
/// which leave no file in it, the query printing what it does over the same
/// files decompressed; and so is one compressed by hand, `toc.dat` and all,
/// which `info` answers for before any parse.
#[test]
fn a_compressed_file_is_read() {
    let source = directory_fixture(16, "edge_cases", "directory");
    let (_dir, path) = sandboxed_directory(&source, "mydb.dir");
    let (_plain_dir, plain) = decompressed_directory(&source, "plain.dir");
    let held = || std::fs::read_dir(&path).unwrap().count();
    let files = held();
    let spelled = format!("{}/", path.to_str().unwrap());
    run_ok(&["parse", "--source", &spelled, "--jobs", "4"]);
    let query = |source: &str| run_ok(&["query", "--source", source, "--table", "public.widgets"]);
    assert_eq!(query(&spelled), query(plain.to_str().unwrap()));
    assert_eq!(held(), files);
    let (_hand_dir, hand) = compressed_directory(&plain, "hand.dir", ".zst");
    let hand = hand.to_str().unwrap();
    let said = run_ok(&["info", "--source", hand]);
    assert!(said.contains("archive: --format=directory, version "), "{said}");
    assert!(said.contains(", zstd, "), "{said}");
    assert_eq!(query(hand), query(plain.to_str().unwrap()));
}

/// What `args` is refused with, on stderr.
fn refused(args: &[&str]) -> String {
    let output = run(args);
    assert!(!output.status.success(), "{args:?}: {}", stdout_of(&output));
    stderr_of(&output)
}

/// **An entry whose stream does not match the check its writer left is refused
/// by its ID**, by a `parse` and by a `query`, though every row of it reads,
/// and what either read of it is not saved.
#[test]
fn an_entry_failing_its_check_is_refused_and_not_saved() {
    let (_dir, path) = sandboxed(&archive_fixture(16, "edge_cases", "custom").0, "a.dump");
    let source = path.to_str().unwrap();
    let document: serde_json::Value =
        serde_json::from_str(&run_ok(&["info", "--source", source, "--json"])).unwrap();
    let entries = document["archive"]["entries"].as_array().unwrap();
    // The archive's last entry ends in its chunk's, the stream's trailer, and
    // the length of 0 that ends it.
    let last = entries.iter().rfind(|entry| entry["data"]["At"].is_u64()).unwrap();
    assert_eq!(last["name"]["kind"], "TABLE DATA");
    let table = last["name"]["table"].as_str().unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    let at = bytes.len() - 6;
    bytes[at] ^= 1;
    std::fs::write(&path, bytes).unwrap();
    let names =
        format!("a.dump: the data of entry {} is damaged: in its gzip", last["name"]["dump_id"]);
    for args in [&["parse"][..], &["query", "--table", table]] {
        let said = refused(&[args, &["--source", source]].concat());
        assert!(said.contains(&names) && said.contains("Adler-32"), "{said}");
    }
    let held = run_ok(&["info", "--source", source]);
    assert!(held.contains(&format!("{table} (not read)")), "{held}");
}

/// **`query` and `sql` over an archive print what they print over
/// its plain twin**, a directory's among them, whatever compresses it, a filtered read and an aggregate
/// among them, with no parse before the one and one before the other; and
/// `info` counts what each read.
#[test]
fn an_archive_answers_as_its_plain_twin() {
    for (version, flag_set) in [
        (13, "custom"),
        (13, "custom-uncompressed"),
        (18, "custom"),
        (18, "custom-uncompressed"),
        (18, "custom-lz4"),
        (18, "custom-zstd"),
        (13, "directory-uncompressed"),
        (18, "directory-uncompressed"),
    ] {
        let (dir, path) = match flag_set.strip_prefix("directory") {
            Some(_) => {
                sandboxed_directory(&directory_fixture(version, "edge_cases", flag_set), "a.dir")
            }
            None => sandboxed(&archive_fixture(version, "edge_cases", flag_set).0, "a.dump"),
        };
        let plain = dir.path().join("a.sql");
        std::fs::copy(edge_cases_fixture(version, "default"), &plain).unwrap();
        let [archive, plain] = [&path, &plain].map(|path| path.to_str().unwrap());
        for flags in [
            &["--table", "public.widgets"][..],
            &["--table", "escapes", "--filter", "codepoint>100"],
            &["--table", "public.empty_table"],
        ] {
            let query = |source| run_ok(&[&["query", "--source", source][..], flags].concat());
            assert_eq!(query(archive), query(plain), "{version}: {flags:?}");
        }
        let said = run_ok(&["info", "--source", archive]);
        assert!(said.starts_with("Scan completion: 3 of 6 table(s) read ("), "{said}");
        // A table no query read is the provider's to refuse until a parse.
        let events = "SELECT count(*), max(logged_at) FROM a.logs.events";
        let sql = |source: &str, statement| {
            let name = format!("a={source}");
            run(&["sql", "--format", "csv", "-q", "--source", &name, "-c", statement])
        };
        let unread = sql(archive, events);
        let said = stdout_of(&unread) + &stderr_of(&unread);
        assert!(said.contains("needs 1 block(s) the map lists and no pass has read"), "{said}");
        let refused: Vec<_> = said.lines().filter(|line| line.starts_with("error: ")).collect();
        let counted = format!("error: {archive}: 3 tables are not listed, ");
        assert!(
            matches!(refused[..], [line] if line.starts_with(&counted)
                && line.ends_with(" (`pgdt parse`)")),
            "{said}"
        );
        for source in [archive, plain] {
            run_ok(&["parse", "--source", source]);
        }
        let said = run_ok(&["info", "--source", archive]);
        assert!(said.starts_with("Scan completion: 6 of 6 table(s) read ("), "{said}");
        assert!(!said.contains("not read"), "{said}");
        for statement in [
            events,
            "SELECT * FROM a.public.widgets ORDER BY id DESC",
            "SELECT count(*) FROM a.public.escapes WHERE codepoint BETWEEN 9 AND 99",
        ] {
            let [own, theirs] = [archive, plain].map(|source| sql(source, statement));
            assert!(own.status.success(), "{}", stderr_of(&own));
            assert_eq!(stdout_of(&own), stdout_of(&theirs), "{version}: {statement}");
        }
    }
}

/// **An archive written to a pipe answers as its plain twin does**, saying once
/// that it says where nothing is and that the file is read to find it; one read
/// past the walk says nothing, and a parse leaves nothing to find.
#[test]
fn a_piped_archive_is_walked_once_and_says_so() {
    let (dir, path) = sandboxed(&archive_fixture(18, "edge_cases", "custom-pipe").0, "a.dump");
    let plain = dir.path().join("a.sql");
    std::fs::copy(edge_cases_fixture(18, "default"), &plain).unwrap();
    let [archive, plain] = [&path, &plain].map(|path| path.to_str().unwrap());
    let walks = "the archive does not say where each entry's data is";
    for (table, walked) in
        [("public.escapes", true), ("public.escapes", false), ("public.empty_table", false)]
    {
        let query = |source| run(&["query", "--source", source, "--table", table]);
        let own = query(archive);
        assert_eq!(stdout_of(&own), stdout_of(&query(plain)), "{table}");
        let said = stderr_of(&own);
        assert_eq!(said.matches(walks).count(), usize::from(walked), "{table}: {said}");
    }
    let said = run_ok(&["info", "--source", archive]);
    assert!(said.contains("; it does not say where"), "{said}");
    assert!(stderr_of(&run(&["parse", "--source", archive])).contains(walks));
    let said = run_ok(&["info", "--source", archive]);
    assert!(said.starts_with("Scan completion: 6 of 6 table(s) read ("), "{said}");
    assert!(!said.contains("does not say where"), "{said}");
}

/// **`info` over a tar says what it says of an archive written to a pipe**:
/// no stored size and no place, until a parse reads them, and then each.
#[test]
fn info_answers_for_a_tar() {
    let (_dir, path) = sandboxed(&tar_fixture(16, "edge_cases", "tar"), "a.tar");
    let source = path.to_str().unwrap();
    insta::assert_snapshot!(run_ok(&["info", "--source", source]));
    let said = stderr_of(&run(&["parse", "--source", source]));
    assert!(said.contains("a tar does not say where each entry's data is"), "{said}");
    let said = run_ok(&["info", "--source", source]);
    assert!(said.starts_with("Scan completion: 6 of 6 table(s) read ("), "{said}");
    assert!(!said.contains("does not say where"), "{said}");
    assert!(said.contains("archive: --format=tar, version 1.15, uncompressed, "), "{said}");
}

/// **A tar `pg_restore` would not read is refused by name**, saying to
/// extract it.
#[test]
fn another_tar_is_refused_by_name() {
    let members = tar_members(&std::fs::read(tar_fixture(16, "edge_cases", "tar")).unwrap());
    let members: Vec<_> =
        members.into_iter().map(|(name, data)| (format!("mydb.dir/{name}"), data)).collect();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mydb.tar");
    std::fs::write(&path, tar_of(&members, true)).unwrap();
    let said = refused(&["info", "--source", path.to_str().unwrap()]);
    assert!(said.contains("this tar opens with `mydb.dir/toc.dat`"), "{said}");
    assert!(said.contains("extract it and give the directory holding `toc.dat`"), "{said}");
}

/// **An archive cut short is refused by the entry it ends inside**, what is
/// whole ahead of it parsed, and `info` says where it ends once a read has
/// found it.
#[test]
fn a_cut_archive_is_read_as_far_as_it_is_whole() {
    let (_dir, path) = sandboxed(&archive_fixture(16, "edge_cases", "custom-cut").0, "a.dump");
    let source = path.to_str().unwrap();
    for _ in 0..2 {
        let said = refused(&["parse", "--source", source]);
        assert!(said.contains("a.dump: the archive is cut short: the file ends before"), "{said}");
    }
    insta::assert_snapshot!(run_ok(&["info", "--source", source]));
}

/// **A tar, and a custom archive of uncompressed entries, inside a compression
/// of the whole file answer as their plain twin does**, under gzip, `.xz`, zstd
/// and lz4: `info` before any parse finding no cache, as over a compressed
/// plain dump, and after a preamble-only parse naming the archive and reading
/// no table, `query` over that, and `info` after a parse counting every table
/// read (`docs/design/decisions.md`, "D316").
#[test]
fn a_wrapped_archive_answers_as_its_plain_twin() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("a.sql");
    std::fs::copy(edge_cases_fixture(16, "default"), &plain).unwrap();
    let plain = plain.to_str().unwrap();
    for (name, archive, format) in [
        ("a.tar", tar_fixture(16, "edge_cases", "tar"), "tar"),
        ("a.dump", archive_fixture(16, "edge_cases", "custom-uncompressed").0, "custom"),
    ] {
        let bytes = std::fs::read(archive).unwrap();
        for suffix in WHOLE_FILE_SUFFIXES {
            let path = dir.path().join(format!("{name}{suffix}"));
            std::fs::write(&path, compressed_as(&bytes, suffix)).unwrap();
            let source = path.to_str().unwrap();
            let said = stderr_of(&run(&["info", "--source", source]));
            assert!(said.contains("no cache at") && said.contains("pgdt parse"), "{said}");
            run_ok(&["parse", "--preamble-only", "--source", source]);
            let said = run_ok(&["info", "--source", source]);
            assert!(said.starts_with("Scan completion: 0 of 6 table(s) read"), "{source}: {said}");
            assert!(said.contains(&format!("archive: --format={format}, ")), "{source}: {said}");
            for flags in [&["--table", "public.widgets"][..], &["--table", "public.empty_table"]] {
                let query = |source| run_ok(&[&["query", "--source", source][..], flags].concat());
                assert_eq!(query(source), query(plain), "{source}: {flags:?}");
            }
            run_ok(&["parse", "--source", source]);
            let said = run_ok(&["info", "--source", source]);
            assert!(said.starts_with("Scan completion: 6 of 6 table(s) read ("), "{said}");
            assert!(said.contains(&format!("archive: --format={format}, ")), "{source}: {said}");
        }
    }
}

/// **An archive whose data is compressed inside a compression of the whole
/// file, or one fetched, is refused as what it is**, under gzip, lz4 and zstd
/// by `parse` and `query`, and never scanned as text; as is another format's
/// table of contents.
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
            let compressed = "the compressed file holds a `pg_dump` archive whose data is \
                              compressed too";
            assert!(said.contains(compressed), "{said}");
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
    let directory = format!("give the directory itself, `{}`", dir.path().display());
    assert!(said.contains(&directory), "{said}");
}
