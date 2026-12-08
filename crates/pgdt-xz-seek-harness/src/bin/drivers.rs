//! The driver axis, printed: five fetch policies over one `Walk`.
//!
//! ```sh
//! (cd scripts && uv run release.py build --package pgdt-xz-seek-harness --bin drivers \
//!     --features pgdt-xz-seek/default --target x86_64-unknown-linux-gnu)
//! (cd scripts && uv run release.py run -- /state/target/x86_64-unknown-linux-gnu/release/drivers)
//! python3 scripts/contained.py -- target/release-image/target/x86_64-unknown-linux-gnu/release/drivers \
//!     <the koji multistream sample>   # CLAUDE.local.md names it
//! ```
//!
//! With no file named it runs over the generated fixture corpus plus two
//! many-stream files built in memory, in the image, whose tree holds the
//! corpus at the path the build compiled in: the shapes `pgdt-xz-seek`'s
//! `tests/drivers.rs` gates at its own copy counts; this binary is the report
//! over the same axis, and the place a file too big for a `#[test]` is named.
//!
//! Nothing here decodes a byte, so the run says nothing about which backend the
//! build resolved.
//!
//! # A named file gets three policies, not five
//!
//! **Whole-file**, **minimal** and **superset** are refused on a real corpus
//! file (`docs/design/decisions.md`, "D279"). None tells the axis anything
//! the fixture corpus has not already answered: what the real file is for is the
//! *scale* of the request sequence and whether a speculating policy can serve
//! it, so a named file gets the shipped driver as the reference table, the
//! straddling policy for the residual miss by kind, and the speculating one.
//!
//! # What the two tables say
//!
//! The first is the axis: per policy, what the machine asked it for, what it
//! answered out of bytes it held, what it paid, and whether the table it built
//! is the reference's. **Every `table` column must read `same`** — that is the
//! whole claim, and a policy that differs names itself.
//!
//! The second is the residual miss **by request kind**. The prediction it tests
//! is that a boundary costs one fetch whatever the machine emits, so the misses
//! are one a stream and concentrated in the request that first touches a new
//! boundary, with the footer and index kinds at zero. Materially more on the
//! index kind would be the index-sized fallback firing.

#![forbid(unsafe_code)]

use std::fmt::Write as _;
use std::fs::File;
use std::path::{Path, PathBuf};

use pgdt_xz_seek::{CompressedSource, SeekTable};
use pgdt_xz_seek_harness::drivers::{
    self, Breakdown, Cost, Fetch, Minimal, Speculating, Straddling, Superset, Trace, WholeFile,
};
use pgdt_xz_seek_harness::walklog;

/// How far the superset policy overshoots each request, at each end.
const OVERSHOOT: u64 = 37;
/// The speculating policy's depth and slack. The whole grid was measured over
/// the derived request sequence and nothing deeper or slacker paid, so the axis
/// runs the one shape a remote caller would ship — `docs/design/decisions.md`,
/// "D279".
const DEPTH: usize = 1;
const SLACK: u64 = 0;

/// The two in-memory inputs, as `walklog`'s binary builds them: `(name,
/// fixtures to concatenate, copies of each)`. One has a constant stride and the
/// other three sizes in rotation.
const CONCATENATED: &[(&str, &[&str], usize)] = &[
    ("concat-uniform", &["trailing-padding.xz"], 256),
    ("concat-mixed", &["trailing-padding.xz", "reserved-check.xz", "check-none.xz"], 85),
];

fn main() -> std::process::ExitCode {
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let mut out = String::new();
    let mut ok = true;

    if files.is_empty() {
        let dir = match pgdt_xz_seek_fixtures::ensure_corpus() {
            Ok(dir) => dir,
            Err(e) => {
                eprintln!("the corpus: {e}");
                return std::process::ExitCode::FAILURE;
            }
        };
        for f in pgdt_xz_seek_fixtures::FIXTURES {
            let path = dir.join(f.name);
            match File::open(&path) {
                Ok(file) => ok &= report(&mut out, f.name, &file, Scope::Every),
                Err(e) => {
                    eprintln!("{}: {e}", f.name);
                    ok = false;
                }
            }
        }
        for (name, parts, copies) in CONCATENATED {
            match concatenate(&dir, parts, *copies) {
                Ok(bytes) => {
                    let source: &[u8] = &bytes;
                    ok &= report(&mut out, name, &source, Scope::Every);
                }
                Err(e) => {
                    eprintln!("{name}: {e}");
                    ok = false;
                }
            }
        }
    } else {
        for path in &files {
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
            match File::open(path) {
                Ok(file) => ok &= report(&mut out, &name, &file, Scope::Cached),
                Err(e) => {
                    eprintln!("{name}: {e}");
                    ok = false;
                }
            }
        }
    }

    print!("{out}");
    if ok {
        println!("\nALL OK: every policy built the reference table");
        std::process::ExitCode::SUCCESS
    } else {
        println!("\nFAILED: see the lines above");
        std::process::ExitCode::FAILURE
    }
}

/// Which policies a file gets: everything, or the three a 40 GB file on a
/// spindle can afford — see the module docs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Every,
    Cached,
}

/// One policy's drive over one file.
struct Run {
    name: &'static str,
    table: Option<SeekTable>,
    failure: Option<String>,
    trace: Trace,
    cost: Cost,
}

impl Run {
    fn of<F: Fetch>(name: &'static str, size: u64, mut f: F) -> Run {
        let mut trace = Trace::default();
        let (table, failure) = match drivers::drive(size, &mut f, &mut trace) {
            Ok(t) => (Some(t), None),
            Err(e) => (None, Some(e.to_string())),
        };
        Run { name, table, failure, trace, cost: f.cost() }
    }
}

/// Drive every affordable policy over `source` and write the two tables.
///
/// The reference is [`pgdt_xz_seek::walk()`] — the shipped synchronous driver,
/// which is the straddling policy with the machine's own lookahead hint. Its own
/// failure is a reference too: a damaged file must fail the same way under every
/// policy.
fn report<S: CompressedSource>(out: &mut String, name: &str, source: &S, scope: Scope) -> bool {
    let size = match source.size() {
        Ok(size) => size,
        Err(e) => {
            let _ = writeln!(out, "{name}: {e}");
            return false;
        }
    };
    let reference = pgdt_xz_seek::walk(source);

    let mut runs = Vec::new();
    if scope == Scope::Every {
        runs.push(Run::of("minimal", size, Minimal::new(source)));
        runs.push(Run::of("superset", size, Superset::new(source, OVERSHOOT)));
        match WholeFile::new(source) {
            Ok(f) => runs.push(Run::of("whole-file", size, f)),
            Err(e) => {
                let _ = writeln!(out, "{name}: whole-file: {e}");
                return false;
            }
        }
    }
    runs.push(Run::of("straddling", size, Straddling::new(source, drivers::WINDOW)));
    runs.push(Run::of(
        "speculating",
        size,
        Speculating::new(source, size, drivers::WINDOW, SLACK, DEPTH),
    ));

    let streams = reference.as_ref().map(|t| t.stream_count()).unwrap_or(0);
    let _ = write!(
        out,
        "\n{name}: {size} bytes, {streams} streams, {} blocks\n",
        reference.as_ref().map(|t| t.block_count()).unwrap_or(0),
    );
    if let Err(e) = &reference {
        let _ = writeln!(out, "  the shipped driver: {e}");
    }
    let _ = writeln!(
        out,
        "  policy       requests    hits     hit   fetches      bytes   spec  verified  table"
    );

    let mut ok = true;
    for run in &runs {
        let verdict = match (&reference, &run.table) {
            (Ok(want), Some(got)) if got == want => "same",
            (Ok(_), Some(_)) => "DIFFERS",
            (Err(want), None) => {
                let got = run.failure.as_deref().unwrap_or("");
                if got == want.to_string() { "same failure" } else { "DIFFERS" }
            }
            _ => "DIFFERS",
        };
        ok &= verdict.starts_with("same");
        let _ = writeln!(
            out,
            "  {:<12} {:>8} {:>7} {:>6.1}% {:>9} {:>10} {:>6} {:>9} {:>6}",
            run.name,
            run.trace.served.len(),
            run.trace.hits(),
            100.0 * run.trace.hit_fraction(),
            run.cost.fetches,
            run.cost.fetched_bytes,
            run.cost.speculative,
            run.cost.verified,
            verdict,
        );
    }

    let Ok(table) = &reference else {
        return ok;
    };
    for run in &runs {
        if run.name != "straddling" && run.name != "speculating" {
            continue;
        }
        match drivers::attribute(table, &run.trace) {
            Ok(by_kind) => kinds(out, run.name, streams, &by_kind),
            Err(e) => {
                let _ = writeln!(out, "  {}: {e}", run.name);
                ok = false;
            }
        }
    }
    ok
}

/// The residual miss by request kind, and the per-stream rate it is judged
/// against.
fn kinds(out: &mut String, policy: &str, streams: usize, by_kind: &Breakdown) {
    let _ = writeln!(
        out,
        "  {policy}: {} requests, {} misses — by kind, misses a stream in brackets",
        by_kind.requests(),
        by_kind.misses(),
    );
    for (kind, row) in by_kind.rows() {
        let per = if streams == 0 { 0.0 } else { row.misses as f64 / streams as f64 };
        let _ = writeln!(
            out,
            "    {kind:<8} {:>9} requests  {:>9} misses  [{per:.3}]  {:>11} bytes",
            row.requests, row.misses, row.bytes,
        );
    }
}

/// `copies` of each named fixture, interleaved. Concatenated streams are a legal
/// `.xz` file and are the real multistream corpus file's own shape.
fn concatenate(dir: &Path, parts: &[&str], copies: usize) -> Result<Vec<u8>, String> {
    let bytes: Vec<Vec<u8>> = parts
        .iter()
        .map(|n| std::fs::read(dir.join(n)).map_err(|e| format!("{n}: {e}")))
        .collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for _ in 0..copies {
        for one in &bytes {
            out.extend_from_slice(one);
        }
    }
    Ok(out)
}

/// Checks that the straddling policy's window is `walklog`'s, which
/// `drivers::WINDOW`'s own definition already makes it.
const _: () = assert!(drivers::WINDOW == walklog::WINDOW);
