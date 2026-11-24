//! What `pgdt info` reports of an `INSERT` run: each listed as its table's
//! `COPY` block is, saying how its rows are written, each statement a query
//! does not take as written named by its line in the listing and in
//! `--json`, and a run's longest hold and checkpoints under `--detail`
//! (`docs/design/roadmap-P8-inserts.md`, "A run is a block").

use std::path::Path;

use serde_json::Value;

mod common;
use common::{INSERT_FLAG_SETS, fixture, inserts, run, run_ok, sandboxed, stderr_of, stdout_of};

/// `parse` of a private copy of `source`, then `info` with `extra` over the
/// cache it wrote.
fn info(source: &Path, extra: &[&str]) -> String {
    let (_dir, dump) = sandboxed(source, "dump.sql");
    let dump = dump.to_str().unwrap();
    run_ok(&["parse", "--source", dump]);
    run_ok(&[&["info", "--source", dump][..], extra].concat())
}

/// The listing's table lines, `<table> (<rows> rows)`, in its order.
fn table_lines(listing: &str) -> Vec<&str> {
    listing.lines().filter(|line| !line.starts_with(' ') && line.ends_with(" rows)")).collect()
}

/// **Every run is listed as its `COPY` block is**: each generated `INSERT`
/// set of `types` lists the tables its `COPY` reference lists, with their
/// rows, each saying its rows are `INSERT` statements, and counts its runs
/// apart.
#[test]
fn info_lists_each_run_as_its_copy_block() {
    let reference = info(&fixture(16, "types", "default"), &[]);
    let expected = table_lines(&reference);
    assert!(!expected.is_empty(), "{reference}");
    for flag_set in INSERT_FLAG_SETS {
        let listing = info(&fixture(16, "types", flag_set), &[]);
        assert_eq!(table_lines(&listing), expected, "{flag_set}: {listing}");
        let written = listing.lines().filter(|l| *l == "    written as: INSERT statements");
        assert_eq!(written.count(), expected.len(), "{flag_set}: {listing}");
        let totals = format!("\n0 COPY block(s), {} INSERT run(s), ", expected.len());
        assert!(listing.contains(&totals), "{flag_set}: {listing}");
    }
}

/// The listing's lines for `table`, from its table line to the next.
fn section<'a>(listing: &'a str, table: &str) -> &'a str {
    let at = listing.find(&format!("\n{table} (")).unwrap_or_else(|| panic!("{listing}"));
    let rest = &listing[at + 1..];
    let end = rest.find("\npublic.").or_else(|| rest.find("\n\n")).unwrap_or(rest.len());
    &rest[..end]
}

/// The line `needle` begins in `text`, as psql numbers it.
fn line_of(text: &str, needle: &str) -> u64 {
    let at = text.find(needle).unwrap_or_else(|| panic!("{needle}"));
    text[..at].matches('\n').count() as u64 + 1
}

/// **A statement a query does not take as written is named by its line**,
/// in the listing and in `--json`, as a read refusing its table names it
/// (`docs/design/decisions.md`, "D177"): the hand-written `refused` dump's
/// `cast` table, at its first statement; and `--detail` states each run's
/// longest hold and checkpoints.
#[test]
fn info_names_a_run_s_unread_statement_by_its_line() {
    let (path, _) = inserts("refused");
    let text = std::fs::read_to_string(&path).unwrap();
    let first = "INSERT INTO public.\"cast\"";
    let (line, offset) = (line_of(&text, first), text.find(first).unwrap());

    let listing = info(&path, &[]);
    let unread =
        format!("    unread by a query: the statement on line {line}, at offset {offset}: ");
    let cast = section(&listing, "public.cast");
    assert!(cast.contains(&unread), "{cast}");
    let readable = section(&listing, "public.readable");
    assert!(!readable.contains("unread by a query"), "{readable}");

    let json: Value = serde_json::from_str(&info(&path, &["--json"])).unwrap();
    let resolution = json["resolution"].as_array().unwrap();
    let cast = resolution.iter().find(|r| r["table"] == "public.cast").unwrap();
    assert_eq!(cast["unread"][0]["line"], line, "{cast}");
    assert_eq!(cast["unread"][0]["offset"], offset, "{cast}");
    let readable = resolution.iter().find(|r| r["table"] == "public.readable").unwrap();
    assert_eq!(readable["unread"], Value::Array(Vec::new()), "{readable}");

    let detail = info(&path, &["--detail"]);
    assert!(detail.contains("\n    longest hold:  "), "{detail}");
    assert!(detail.contains("\n    checkpoints:   "), "{detail}");
    assert!(!detail.contains("\n    longest line:  "), "{detail}");
}

/// **A field PostgreSQL refuses in a run's statement holding a `\v` is
/// listed apart from those an ignoring parse went past**, by its statement's
/// `;` line and its tuple, a default parse having gone past it
/// (`docs/design/decisions.md`, "D182").
#[test]
fn info_names_a_field_refused_in_a_statement_holding_a_vertical_tab() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vt.sql");
    let text = "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
                INSERT INTO public.t VALUES (1, 'a');\n\
                INSERT INTO public.t VALUES ('x', E'\\v');\n";
    std::fs::write(&path, text).unwrap();
    let listing = info(&path, &[]);
    let expected = format!(
        "    refused by PostgreSQL: column a, 1 field(s) in a statement holding a `\\v`, read as \
         PostgreSQL 17 reads it, the first in the statement ending on line 7, tuple 1: `x` as \
         `integer`, at offset {}",
        text.find("'x'").unwrap()
    );
    let section = section(&listing, "public.t");
    assert!(section.lines().any(|line| line == expected), "{section}");
    assert!(!section.contains("--postgres-invalid-values ignore went past"), "{section}");
}

/// **A run's `\v` statement is named with the floor that reads it, and read
/// under it** (`docs/design/decisions.md`, "D186"): `info` says a query
/// under `--restoring-major-floor 17` reads it, `query` refuses the table by
/// the statement's line and spells that flag, reads its rows under it, and
/// `pgdt sql` does both under its `--source` suffix.
#[test]
fn a_vertical_tab_run_reads_under_the_floor() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vt.sql");
    let text = "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
                INSERT INTO public.t VALUES (1, 'a');\n\
                INSERT INTO public.t VALUES (2, E'x\\vy');\n";
    std::fs::write(&path, text).unwrap();
    let dump = path.to_str().unwrap();
    run_ok(&["parse", "--source", dump]);
    let (line, offset) = (7, text.find("INSERT INTO public.t VALUES (2").unwrap());

    let listing = run_ok(&["info", "--source", dump]);
    let unread = format!(
        "    unread by a query: the statement on line {line}, at offset {offset}: an escape \
         string's `\\v`, which PostgreSQL 17 reads as a vertical tab and 13 to 16 as `v`; a \
         query under --restoring-major-floor 17 reads it"
    );
    let section = section(&listing, "public.t");
    assert!(section.lines().any(|l| l == unread), "{section}");
    let json: Value = serde_json::from_str(&run_ok(&["info", "--source", dump, "--json"])).unwrap();
    let resolution = json["resolution"].as_array().unwrap();
    let t = resolution.iter().find(|r| r["table"] == "public.t").unwrap();
    assert_eq!((&t["unread"][0]["line"], &t["unread"][0]["floor"]), (&line.into(), &17.into()));

    let refused = run(&["query", "--source", dump, "--table", "t"]);
    let said = stderr_of(&refused);
    assert!(!refused.status.success(), "{said}");
    assert!(said.contains(&format!("beginning on line {line}")), "{said}");
    assert!(said.contains("(`--restoring-major-floor 17`)"), "{said}");
    let read =
        run_ok(&["query", "--source", dump, "--table", "t", "--restoring-major-floor", "17"]);
    assert_eq!(read.lines().count(), 3, "a header and two rows: {read}");
    let out = run(&["query", "--source", dump, "--table", "t", "--restoring-major-floor", "12"]);
    assert!(!out.status.success(), "{}", stdout_of(&out));

    let sql = "SELECT count(*) AS n FROM d.public.t WHERE b = 'x' || chr(11) || 'y'";
    let source = format!("d={dump}:restoring-major-floor=17");
    let read = run(&["sql", "--format", "csv", "-q", "--source", &source, "-c", sql]);
    assert!(read.status.success(), "{}", stderr_of(&read));
    assert_eq!(stdout_of(&read).trim(), "n\n1");
    let source = format!("d={dump}");
    let refused = run(&["sql", "--format", "csv", "-q", "--source", &source, "-c", sql]);
    let said = stdout_of(&refused) + &stderr_of(&refused);
    assert!(said.contains("(`:restoring-major-floor=17`)"), "{said}");
}
