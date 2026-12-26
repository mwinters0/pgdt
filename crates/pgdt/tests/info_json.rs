//! `pgdt info --json` and `--json --detail`: one document, the first without
//! what grows with the dump's data (`docs/design/decisions.md`, "D67").

use std::path::Path;

use serde_json::Value;

mod common;
use common::{
    archive_fixture, directory_fixture, fixture, gzip_fixture, inserts, run, run_ok, sandboxed,
    sandboxed_directory, stderr_of,
};

/// **The export without `--detail` is the one with it, less four keys**: the
/// top-level `compression_index`, each block's `statistics` and `checkpoints`,
/// and each archive entry's `places`, absent rather than `null`. Over `COPY`
/// blocks, `INSERT` runs, large objects, TimescaleDB's recorded rows, a gzip
/// dump, and an archive in one file and in a directory, each omitted key
/// holding something in one of them, at a group size small enough that a run
/// places checkpoints.
#[test]
fn the_export_without_detail_omits_what_grows_with_the_data_alone() {
    let (mut statistics, mut checkpoints, mut indexes) = (0, 0, 0);
    let (mut places, mut recorded) = (0, 0);
    let dumps = [
        (fixture(16, "types", "default"), "dump.sql"),
        (fixture(16, "objects", "large-objects"), "dump.sql"),
        (fixture(16, "timescaledb", "default"), "dump.sql"),
        (inserts("refused").0, "dump.sql"),
        (fixture(16, "statistics", "inserts"), "dump.sql"),
        (gzip_fixture(16, "edge_cases", "compress"), "dump.sql.gz"),
        (archive_fixture(16, "edge_cases", "custom").0, "a.dump"),
        (directory_fixture(16, "edge_cases", "directory"), "a.dir"),
    ];
    for (source, name) in &dumps {
        let (_dir, dump) = match source.is_dir() {
            true => sandboxed_directory(source, name),
            false => sandboxed(source, name),
        };
        run_ok(&["parse", "--source", dump.to_str().unwrap(), "--row-group-size", "4096"]);
        let brief = export(&dump, &[]);
        let mut whole = export(&dump, &["--detail"]);

        let index = whole.as_object_mut().unwrap().remove("compression_index").unwrap();
        indexes += usize::from(!index.is_null());
        for span in whole["spans"].as_array_mut().unwrap() {
            let Some(record) = span.pointer_mut("/body/Data/Rows/record") else { continue };
            recorded += usize::from(!record["recorded_rows"].is_null());
            let record = record.as_object_mut().unwrap();
            statistics += usize::from(!record.remove("statistics").unwrap().is_null());
            checkpoints += record.remove("checkpoints").unwrap().as_array().unwrap().len();
        }
        for entry in whole
            .pointer_mut("/archive/entries")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let entry = entry.as_object_mut().unwrap();
            places += entry.remove("places").unwrap().as_array().unwrap().len();
        }
        assert_eq!(brief, whole, "{}", source.display());
    }
    assert!(
        statistics > 0 && checkpoints > 0 && indexes > 0 && places > 0,
        "each omitted key held something: {statistics}, {checkpoints}, {indexes}, {places}"
    );
    assert!(recorded > 0, "a catalog block's rows are in both");
}

/// `info --json` under `extra`, over the cache beside `dump`.
fn export(dump: &Path, extra: &[&str]) -> Value {
    let args = [&["info", "--source", dump.to_str().unwrap(), "--json"], extra].concat();
    serde_json::from_str(&run_ok(&args)).expect("--json emits JSON")
}

/// `--map` is a listing of the spans either export holds, so it is refused
/// beside `--json`.
#[test]
fn json_is_refused_beside_map() {
    let out = run(&["info", "--cache", "absent.pgdt", "--json", "--map"]);
    assert!(!out.status.success());
    assert!(stderr_of(&out).contains("already carries every span --map lists"));
}
