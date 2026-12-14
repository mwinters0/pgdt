//! `scripts/row_density.py` reads what `pgdt info --json` writes: each of its
//! commands run over an export of the built binary's, where
//! `scripts/test_row_density.py` holds their arithmetic to synthetic documents.

use std::process::Command;

use serde_json::Value;

mod common;
mod scripts;
use common::{fixture, run_ok, sandboxed};
use scripts::{require_uv, scripts_dir};

/// The recipe the script states, over a dump naming its database: a
/// selection made from the preamble alone, the `parse` gathering under it,
/// and each block's density read back, named by its database and none
/// untracked.
#[test]
fn a_selection_and_each_block_s_density_are_read_off_the_binary_s_export() {
    require_uv("what reads `info --json` for a dump's row density");
    let (dir, dump) = sandboxed(&fixture(16, "edge_cases", "create"), "dump.sql");
    let dump = dump.to_str().unwrap();
    let export = dir.path().join("info.json");

    run_ok(&["parse", "--source", dump, "--preamble-only"]);
    std::fs::write(&export, run_ok(&["info", "--source", dump, "--json"])).unwrap();
    let selection = row_density(&["select", export.to_str().unwrap()]);
    let selection = selection.trim_end();
    assert_eq!(
        selection,
        "metadata,logs.events.widget_id=data,public.dropped_column.also_keep=data,\
         public.empty_table.id=data,public.escapes.codepoint=data,\
         public.generated_column.id=data,public.widgets.is_active=data"
    );

    run_ok(&[
        "parse",
        "--source",
        dump,
        "--statistics-level",
        selection,
        "--row-group-min-rows",
        "0",
    ]);
    std::fs::write(&export, run_ok(&["info", "--source", dump, "--json", "--detail"])).unwrap();
    let distributions = dir.path().join("density.json");
    row_density(&["density", export.to_str().unwrap(), "--out", distributions.to_str().unwrap()]);
    let written: Value = serde_json::from_slice(&std::fs::read(&distributions).unwrap()).unwrap();
    let density = &written[export.to_str().unwrap()];
    let blocks: Vec<(&str, u64)> = density["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| (block["table"].as_str().unwrap(), block["rows"].as_u64().unwrap()))
        .collect();
    assert_eq!(
        blocks,
        [
            ("pgdt_fixture:logs.events", 3),
            ("pgdt_fixture:public.dropped_column", 2),
            ("pgdt_fixture:public.escapes", 132),
            ("pgdt_fixture:public.generated_column", 2),
            ("pgdt_fixture:public.widgets", 5),
        ]
    );
    assert_eq!(density["untracked"], Value::Array(vec![]));
}

/// `row_density.py` under `args`, its stdout once it succeeds.
fn row_density(args: &[&str]) -> String {
    let out = Command::new("uv")
        .current_dir(scripts_dir())
        .args(["run", "row_density.py"])
        .args(args)
        .output()
        .expect("uv runs");
    assert!(
        out.status.success(),
        "row_density.py {args:?} failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("the script prints UTF-8")
}
