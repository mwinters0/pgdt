//! `xz-seek`: a positioned range read over an `.xz` file, on the command
//! line. This file is the wiring — the grammar in `cli.rs`, the failure
//! surface in `report.rs`, the sidecar in `sidecar.rs` and the plan in
//! `plan.rs`, joined into one run. The read goes through
//! [`pgdt_xz_seek::Reader::read_range`] (`docs/design/decisions.md`, "D261").

#![forbid(unsafe_code)]

mod cli;
mod plan;
mod report;
mod sidecar;
mod size;

use std::io::{IsTerminal, Write};
use std::sync::Arc;

use cli::Cli;
use pgdt_xz_seek::{Builder, Bulk};
use report::Verbosity;

fn main() {
    let args = Cli::parse_or_exit();
    let verbosity = Verbosity::from_counts(args.quiet, args.verbose);

    if let Err(message) = args.validate() {
        // The command line itself could not be understood, which is
        // reported regardless of `-q`/`-Q`: those two govern the *result* of
        // a run that parsed, and this run never produced one — the same
        // reasoning that leaves `clap`'s own parse errors unconditional.
        eprintln!("xz-seek: {message}");
        std::process::exit(1);
    }

    // Refused before anything is opened or read, and never under
    // `--index` or `--dry-run`, neither of which writes bytes to stdout —
    // `--dry-run` prints the plan report, which is text a terminal is
    // never refused for.
    if !args.index
        && !args.dry_run
        && report::refuses_terminal(
            std::io::stdout().is_terminal(),
            args.output.is_some(),
            args.force,
        )
    {
        report::fail(
            verbosity,
            &args.file,
            "refusing to write to a terminal; use -f to force, or -o to write to a file",
        );
    }

    match run(&args) {
        Ok(None) => {}
        Ok(Some(check_id)) => report::warn(
            verbosity,
            &args.file,
            args.no_warn,
            format_args!(
                "the stream covering this range declares unsupported integrity \
                 check {check_id:#x}; its blocks were not verified"
            ),
        ),
        Err(err) => report::fail(verbosity, &args.file, err),
    }
}

/// The read path: open `args.file`, turn `START`/`STOP` into a range, read it
/// through [`pgdt_xz_seek::Reader::read_range`], and write the bytes to stdout or
/// `-o`'s file.
///
/// `Ok(Some(check_id))` is the warning condition — the range touched a
/// stream declaring reserved check id `check_id`, decoded unverified — found
/// and reported this way because the library raises nothing for it outside
/// `Verify::Full` (`report::touches_unsupported_check`'s docs).
fn run(args: &Cli) -> Result<Option<u8>, Box<dyn std::error::Error>> {
    let sidecar = args.sidecar_path();

    if args.index {
        // `--index`: build the table and stop, decoding nothing. `Cli::validate`
        // already refuses a range alongside `--index` and requires a sidecar
        // path, so `sidecar` is always `Some` here.
        let file = std::fs::File::open(&args.file)?;
        let table = pgdt_xz_seek::walk(&file)?;
        let path = sidecar.expect("validated: --index requires a sidecar path");
        sidecar::write_atomic(&path, &table)?;
        return Ok(None);
    }

    let file = Arc::new(std::fs::File::open(&args.file)?);
    let builder = || Builder::new().memlimit(args.memlimit).verify(args.resolved_verify());

    // Read the sidecar if it is there, walk and write it if it is
    // not, and touch neither for `--seektable none`.
    let reader = match &sidecar {
        Some(path) if path.exists() => {
            // deficiency: KD222 — `open_with_table` holds the table to the
            // file's size and to its own consistency, nothing more, so a
            // sidecar that tiles but misdescribes the blocks opens, and the
            // read then fails as the file's damage (`IndexInconsistent`,
            // `BlockDataError`) outside `classify`, the sidecar unnamed.
            // **(c) unowned**: the fix names the sidecar beside a read-time
            // structural error whenever the table came from one. Promoted by
            // a sidecar that outlived its file's rewrite.
            let table = sidecar::read(path)?;
            builder()
                .open_with_table(Arc::clone(&file), table)
                .map_err(|err| sidecar::classify(path, err))?
        }
        Some(path) => {
            let reader = builder().open(Arc::clone(&file))?;
            sidecar::write_atomic(path, reader.index())?;
            reader
        }
        None => builder().open(Arc::clone(&file))?,
    };

    // `Cli::validate` guarantees `start.is_some()` outside `--index`.
    let start = args.start.expect("validated: START is required");
    let size = reader.index().uncompressed_size();
    // Omitted or `0` (which `parse_stop` already folds `max`
    // into) means end of file.
    let stop = match args.stop {
        Some(0) | None => size,
        Some(stop) => stop,
    };

    // The caller's two numbers, translated (`0` threads is every
    // core) and folded (`0` budget is unbounded) but otherwise passed through
    // to `Bulk::new` exactly as given — `plan::resolve_workers`'s and
    // `Cli::resolved_budget`'s docs: they reach `Bulk::new` unmodified.
    let workers = plan::resolve_workers(args.threads);
    let budget = args.resolved_budget();
    let bulk = Bulk::new(workers, budget);

    if args.dry_run {
        // No source read, no decode, no allocation — `plan_range`'s
        // own claim, since the table needed to answer it is already in hand
        // from opening `reader` above, sidecar or walk.
        let range_plan = reader.plan_range(start..stop, bulk);
        println!("{}", plan::render(&range_plan, args.memlimit, args.robot));
        return Ok(None);
    }

    // Computed before the read, from the table alone: a read that *fails*
    // under `Verify::Full` already carries `Error::UnsupportedCheck`, and a
    // read that succeeds needs this to know whether to warn.
    let warning = report::touches_unsupported_check(reader.index(), start..stop);

    let mut range = reader.read_range(start..stop, bulk)?;
    let mut out: Box<dyn Write> = match &args.output {
        Some(path) => Box::new(std::fs::File::create(path)?),
        None => Box::new(std::io::stdout().lock()),
    };

    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = range.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        if n < buf.len() {
            // `RangeRead::read`'s fill-or-EOF rule: a short return means the
            // range ended, and means nothing else.
            break;
        }
    }
    out.flush()?;
    Ok(warning)
}
