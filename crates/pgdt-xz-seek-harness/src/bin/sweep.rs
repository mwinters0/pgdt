//! Print the differential sweep's report.
//!
//! The same [`pgdt_xz_seek_harness::sweep::run`] a `#[test]` in `pgdt-xz-seek` asserts clean, with
//! its result written out instead — for when a change has to say which fixtures
//! the harness was run over. Exits non-zero if any fixture failed.
//!
//! ```sh
//! (cd scripts && uv run release.py build --package pgdt-xz-seek-harness --bin sweep \
//!     --features pgdt-xz-seek/default --target x86_64-unknown-linux-gnu)
//! (cd scripts && uv run release.py run -- /state/target/x86_64-unknown-linux-gnu/release/sweep)
//! ```
//!
//! It runs in the image, the fixture corpus's path being the one the build
//! compiled in, under the tree's mount there.
//!
//! The features name the backends: the harness resolves none of its own
//! (`docs/design/decisions.md`, "D266"), so a build without them does not compile.
//!
//! Progress goes to stderr as each fixture finishes, with the wall time since
//! the last (the first's including the corpus build), so a run that is minutes long says where it is. The report itself goes to
//! stdout, once, at the end.
//!
//! The backends the run will cover, and the check implementation, are named on
//! stderr **before** the first fixture, because that is what a mis-featured
//! command line gets wrong and a run is minutes long — the report's own last
//! line says the same thing, and says it too late to abort.

#![forbid(unsafe_code)]

use std::time::Instant;

fn main() -> std::process::ExitCode {
    let start = Instant::now();
    eprintln!(
        "backends: {}",
        pgdt_xz_seek_harness::compiled_backends()
            .iter()
            .map(|b| b.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    eprintln!("checks: {}", pgdt_xz_seek::check_implementation());
    let mut last = start;
    let report = match pgdt_xz_seek_harness::sweep::run_watching(&mut |row| {
        let now = Instant::now();
        eprintln!(
            "{:>7.1}s  {:<28} {:>9} pairs  {}",
            (now - last).as_secs_f64(),
            row.name,
            row.pairs,
            match &row.failure {
                None => "ok".to_owned(),
                Some(why) => format!("FAILED: {why}"),
            }
        );
        last = now;
    }) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("the corpus: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    eprintln!("{:>7.1}s  total", start.elapsed().as_secs_f64());
    print!("{report}");
    if report.is_clean() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
