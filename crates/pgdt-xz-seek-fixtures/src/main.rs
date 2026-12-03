//! Builds a fixture corpus on demand, for when it is wanted outside a test
//! run.
//!
//! ```text
//! cargo run -p pgdt-xz-seek-fixtures                 # the differential corpus
//! cargo run -p pgdt-xz-seek-fixtures -- bench [DIR]  # the bench corpus, into DIR
//! ```
//!
//! The first is what `cargo test` builds for itself; running it is only ever a
//! convenience. The second is not built by any test — see
//! [`pgdt_xz_seek_fixtures::bench`] — and its staging directory is a machine-local path
//! this crate deliberately does not know: pass it, or set `XZ_SEEK_BENCH_DIR`.

#![forbid(unsafe_code)]

use std::io;

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => corpus(),
        Some("bench") => bench(args.get(1).map(String::as_str)),
        Some(other) => Err(io::Error::other(format!(
            "unknown subcommand `{other}`: expected `bench`, or no argument for the \
             differential corpus"
        ))),
    }
}

fn corpus() -> io::Result<()> {
    let dir = pgdt_xz_seek_fixtures::ensure_corpus()?;
    println!("{} fixtures in {}", pgdt_xz_seek_fixtures::FIXTURES.len(), dir.display());
    for f in pgdt_xz_seek_fixtures::FIXTURES {
        let size = std::fs::metadata(dir.join(f.name))?.len();
        println!("  {:<26} {:>9}  {}", f.name, size, f.exercises);
    }
    Ok(())
}

fn bench(dir: Option<&str>) -> io::Result<()> {
    let dir = pgdt_xz_seek_fixtures::bench::staging_dir(dir)?;
    match pgdt_xz_seek_fixtures::bench::ensure_bench(&dir)? {
        // The ratio each file was built at is the reason this subcommand
        // prints anything, so a run that built nothing says so rather than
        // reprinting declarations it did not check.
        None => println!(
            "{} bench fixtures already current in {}",
            pgdt_xz_seek_fixtures::bench::BENCH_FIXTURES.len(),
            dir.display()
        ),
        Some(reports) => {
            println!("{} bench fixtures in {}", reports.len(), dir.display());
            println!(
                "  {:<18} {:>12} {:>12} {:>7} {:>8} {:>8}",
                "name", "compressed", "uncompressed", "blocks", "ratio", "declared"
            );
            for r in &reports {
                println!(
                    "  {:<18} {:>12} {:>12} {:>7} {:>7.2}x {:>7.1}x",
                    r.name,
                    r.compressed,
                    r.uncompressed,
                    r.blocks,
                    r.achieved_ratio,
                    r.target_ratio
                );
            }
        }
    }
    Ok(())
}
