//! The real-corpus pass: the measurement against the koji files.
//!
//! `cargo test` runs over generated fixtures of at most 16 MiB uncompressed.
//! This is the other half — one detached run against a multi-hundred-gigabyte
//! file, what a change is confirmed against rather than what gates it
//! (`docs/design/decisions.md`, "D276"), launched and watched per `CLAUDE.md`'s
//! "Long-running processes". It is **not** wired into any `#[test]`: it needs a
//! corpus this repo does not ship and cannot build, and a single pass is hours.
//!
//! ```sh
//! (cd scripts && uv run release.py build --package pgdt-xz-seek-harness --bin corpus \
//!     --features pgdt-xz-seek/default --target x86_64-unknown-linux-gnu)
//! mkdir -p runs/<dir>
//! setsid python3 scripts/contained.py -- target/release-image/target/x86_64-unknown-linux-gnu/release/corpus \
//!     <the koji multistream sample> \
//!     --plain <its plain original> \
//!     > runs/<dir>/corpus.log 2>&1 &   # CLAUDE.local.md names both inputs
//! ```
//!
//! Like every hand run of a built binary here, it runs in the release image under
//! a memory limit; `scripts/contained.py` mounts each path the command names, the
//! two inputs included, and the image carries the `xz` the oracle stages spawn.
//!
//! # Which configuration the figures are about
//!
//! Every stage below that reads a byte reads it through one backend, and which
//! one is a fact about the *run*, not about this code — the same binary built
//! with both compiled decodes under either. So `--backend` names it and the log
//! says it three times: in the header, in the closing coverage block beside the
//! `oracle` row, and on the verdict line, which is what gets quoted on its own
//! (`docs/design/decisions.md`, "D271").
//!
//! It is a single row rather than a column on every stage, because it is a
//! single value for the whole run: repeating it eight times would say nothing
//! the one row does not, and the `oracle` row is already the precedent for a
//! qualifier that applies to every byte counted above it.
//!
//! **The check implementation is printed in the same three places**, from
//! [`pgdt_xz_seek::check_implementation`], and it has a stronger claim on them than
//! the backend does. A backend is chosen on the command line, so any record of
//! the invocation records it; the checks are chosen by a Cargo feature being
//! *absent* from the build, which leaves no trace in the command at all. So on
//! the delivered configuration's run — `--no-default-features --features
//! xz4rust`, where `check::safe` computes a CRC64 over every decoded byte — the
//! log is the only thing that can say what the figure is a figure of.
//!
//! # The oracle at 730 GiB
//!
//! The property is stated as `xz -dc | dd skip=offset count=len`, and at this
//! scale that command costs a decode from the file's start per pair. So the
//! pairs are answered from a cheaper source, and that source is **pinned to the
//! reference decoder rather than trusted**:
//!
//! * **The plain file.** A `pread` on the plain koji dump answers any
//!   `(offset, len)` in one seek. What makes it a sound stand-in is `cmp`, at
//!   the bottom of this list: `xz -dc` equals it byte for byte over both `.xz`
//!   files, so it *is* the property's own oracle for these two files, however
//!   either file was made. Where it is also the compressor's *input* — true by
//!   construction for `blocks128.xz`, unrecorded for the upstream-downloaded
//!   `multistream.xz`, and relied on in neither case — the two agreeing is a
//!   different claim, and it is what a decoder bug would break. That is the
//!   reason for the two sampling stages below.
//! * **A stream slice.** Streams are independently decodable and the table says
//!   where each one starts, so `dd`-ing one stream's compressed bytes out and
//!   running `xz -dc` on the result is the reference decoder, run at real depth
//!   in the file, for the cost of one stream. It also compares `read_at` itself
//!   against those bytes, so it is the one stage with no intermediate between
//!   the reader and the reference decoder at depth. It needs more than one
//!   stream and so does not run on the single-stream file.
//! * **The literal pipeline**, at shallow offsets, where it is affordable.
//!
//! `--full-decode` is the expensive one: `xz -dc | cmp` over the whole file,
//! which settles plain-against-`xz -dc` outright at the cost of reading 824 GB
//! off one spindle. It runs last so that every figure above it has already
//! landed in the log.
//!
//! **The licence is per file.** The cheap stages are a valid byte check for a
//! given `.xz` file only once `full-decode` has passed against it; run against a
//! file `cmp` has never seen, they rest on an unpinned oracle.
//!
//! That licence is a property of the *run*, not of this code, so the run states
//! it: every stage reports what it compared and against which oracle, and the
//! closing summary prints that per stage, then where the byte oracle stands, and
//! then a clause on the verdict line. Every plain-dependent stage returns
//! successfully when there is no `--plain`, and `--only` skips stages the same
//! way, so "no stage failed" was never "the bytes were checked" — a run that
//! compared nothing now says so on the same line as one that compared 784 GB.
//!
//! # What each stage measures
//!
//! Ordered cheapest first, so a run killed early still has the figures that
//! matter most.
//!
//! | stage | what it is for |
//! |---|---|
//! | `walk` | the footer walk over the real file, timed |
//! | `reinject` | what persisting the table buys: `open_with_table` against that walk |
//! | `listing` | the walked table against `xz --list -vv --robot`, field for field |
//! | `stream-slice` | `xz -dc` as the oracle at depth, and the plain file pinned to it |
//! | `pipeline` | the property's literal command, where its cost is bearable |
//! | `pairs` | positioned reads in two orders, against the plain original |
//! | `throughput` | sequential `read_at` MB/s, and cold-start seek latency |
//! | `full-decode` | `xz -dc \| cmp`, opt-in |
//!
//! # Reading the log
//!
//! One `== stage` line opens each stage, and one `ok stage` line closes it, or
//! two `FAILED stage` lines, its time and then its reason, so
//! `grep -c '^ok stage'` is a progress counter that only goes up. Every line is
//! flushed as it is written. Exit 0 means every stage passed, 1 means a
//! mismatch, 2 means the run could not be set up.
//!
//! A `== coverage ==` block closes the run: one line per stage saying what that
//! stage compared, one `oracle` line saying whether this run pinned the plain
//! original to `xz -dc`, and the verdict line. **`ALL OK` on its own claims
//! nothing about bytes** — the clause beside it does.

#![forbid(unsafe_code)]

use std::fmt::Write as _;
use std::fs::File;
use std::io::Write as _;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use pgdt_xz_seek::{Backend, Builder, SeekTable, check_implementation};
use pgdt_xz_seek_harness::sweep::{Rng, pipeline_bytes};

/// The sequential read's buffer. The first downstream's forward walk shape.
const READ_BUF: usize = 1 << 20;

/// How deep into the *compressed* file the throughput and seek stages start.
///
/// The koji file's head compresses far better, and decodes slower, than a
/// representative region, so a sequential figure taken at offset 0 measures the
/// wrong thing.
const DEFAULT_PROBE_FROM: u64 = 20 << 30;

fn main() -> std::process::ExitCode {
    let cfg = match Config::from_args() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            return std::process::ExitCode::from(2);
        }
    };
    match run(&cfg) {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => std::process::ExitCode::FAILURE,
        Err(e) => {
            say(&format!("SETUP FAILED: {e}"));
            std::process::ExitCode::from(2)
        }
    }
}

const USAGE: &str = "\
usage: corpus <file.xz> [options]

  --plain <path>        the uncompressed original, used as the byte oracle
  --scratch <dir>       where stream slices are staged (default /tmp)
  --pairs <n>           positioned pairs to sweep (default 2000)
  --slices <n>          streams to re-decode with xz -dc (default 48)
  --seeks <n>           cold-start seeks to time (default 32)
  --probe-from <bytes>  compressed offset the probes start near (default 20 GiB)
  --read <bytes>        uncompressed bytes read sequentially (default 4 GiB)
  --full-decode         also run `xz -dc | cmp -` over the whole file
  --only <stage>        run just this stage (repeatable); `walk` always runs
  --backend <name>      liblzma or xz4rust; default is the build's own, which
                        is liblzma wherever that feature is compiled

The stages, in order: walk reinject listing stream-slice pipeline pairs
throughput full-decode.
";

struct Config {
    xz: PathBuf,
    plain: Option<PathBuf>,
    scratch: PathBuf,
    pairs: usize,
    slices: usize,
    seeks: usize,
    probe_from: u64,
    read_bytes: u64,
    full_decode: bool,
    /// Which backend decodes a block payload.
    ///
    /// Resolved at parse time rather than left to `Builder`'s own default, so
    /// the log names a backend on every run instead of naming one only when
    /// somebody passed the flag.
    backend: Backend,
    /// Stages to run, empty meaning all of them.
    ///
    /// `walk` is not subject to it: every other stage needs the table, and on
    /// the file this exists for the walk is minutes against the hours the stage
    /// being selected costs. What it is for is separating the cheap figures from
    /// `full-decode`, so a run can produce the first within minutes and the
    /// second overnight without either waiting on the other.
    only: Vec<String>,
}

impl Config {
    fn from_args() -> Result<Config, String> {
        let mut args = std::env::args().skip(1);
        let mut cfg = Config {
            xz: PathBuf::new(),
            plain: None,
            scratch: PathBuf::from("/tmp"),
            pairs: 2000,
            slices: 48,
            seeks: 32,
            probe_from: DEFAULT_PROBE_FROM,
            read_bytes: 4 << 30,
            full_decode: false,
            // `Backend::DEFAULT` is not public and does not need to be: the
            // rule is "liblzma wherever it is compiled, xz4rust otherwise",
            // and `compiled_backends()` lists what this build carries in
            // feature order, so its first entry is that rule's answer.
            backend: *pgdt_xz_seek_harness::compiled_backends()
                .first()
                .expect("a build with no backend does not compile"),
            only: Vec::new(),
        };
        let mut xz = None;
        while let Some(a) = args.next() {
            let mut value = |name: &str| -> Result<String, String> {
                args.next().ok_or_else(|| format!("{name} needs a value"))
            };
            match a.as_str() {
                "--plain" => cfg.plain = Some(PathBuf::from(value("--plain")?)),
                "--scratch" => cfg.scratch = PathBuf::from(value("--scratch")?),
                "--pairs" => cfg.pairs = number(&value("--pairs")?)? as usize,
                "--slices" => cfg.slices = number(&value("--slices")?)? as usize,
                "--seeks" => cfg.seeks = number(&value("--seeks")?)? as usize,
                "--probe-from" => cfg.probe_from = number(&value("--probe-from")?)?,
                "--read" => cfg.read_bytes = number(&value("--read")?)?,
                "--full-decode" => cfg.full_decode = true,
                "--backend" => cfg.backend = backend(&value("--backend")?)?,
                "--only" => cfg.only.push(value("--only")?),
                other if other.starts_with('-') => return Err(format!("unknown option {other}")),
                other => {
                    if xz.replace(PathBuf::from(other)).is_some() {
                        return Err("one .xz file at a time".to_owned());
                    }
                }
            }
        }
        cfg.xz = xz.ok_or_else(|| "no .xz file given".to_owned())?;
        if cfg.only.iter().any(|s| s == "full-decode") {
            cfg.full_decode = true;
        }
        Ok(cfg)
    }

    /// A builder on this run's backend.
    ///
    /// Every reader in every stage is built through here, so no stage can
    /// quietly measure a backend the log does not name.
    fn builder(&self) -> Builder {
        Builder::new().backend(self.backend)
    }
}

fn number(s: &str) -> Result<u64, String> {
    s.parse().map_err(|_| format!("{s:?} is not a number"))
}

/// A backend named by its Cargo feature, which is also its `Display`.
///
/// Whether the build *carries* it is a separate question, asked once in `run`
/// so that a run under a backend nobody compiled fails as a setup error before
/// the walk rather than after it.
fn backend(s: &str) -> Result<Backend, String> {
    match s {
        "liblzma" => Ok(Backend::Liblzma),
        "xz4rust" => Ok(Backend::Xz4rust),
        other => Err(format!("unknown backend {other:?} \u{2014} it is liblzma or xz4rust")),
    }
}

/// Print one line to stdout and flush it.
///
/// The log is read while the job is still running, so a line held in a buffer is
/// a line the reader concludes the job is stuck on.
fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// What one stage actually compared, so the closing summary can say it.
///
/// A stage answers this itself rather than leaving the log's reader to infer it
/// from which lines happen to be present: the plain-dependent stages all return
/// successfully when there is no `--plain`, and `--only` drops stages the same
/// way, so a run that compared nothing is otherwise indistinguishable from one
/// that compared the whole file.
///
/// The byte counts are **summed over comparisons**, so a range checked against
/// two oracles counts in both and a range checked twice counts twice. They are
/// a statement of what this run did, not of how much of the file is covered.
#[derive(Default)]
struct Coverage {
    /// Bytes checked against `xz -dc`'s own output, with nothing in between.
    against_xz: u64,
    /// Bytes checked against the plain original, which stands in for `xz -dc`
    /// only on a file `full-decode` has pinned — see the module docs.
    against_plain: u64,
    /// Set by a `full-decode` that passed: on this file, in this run, the plain
    /// original *is* what `xz -dc` produces.
    pins_oracle: bool,
    /// What the stage did where that is not a byte count — what it compared
    /// instead, or why it compared nothing.
    note: String,
}

impl Coverage {
    /// A stage that compared no bytes: what it did instead, or why it did not.
    fn none(note: &str) -> Coverage {
        Coverage { note: note.to_owned(), ..Coverage::default() }
    }
}

/// A stage's line in the closing summary.
enum Outcome {
    Ran(Coverage),
    /// `--only` left it out, or it is opt-in and was not asked for.
    NotRun(&'static str),
    Failed,
}

/// The closing summary: what each stage compared, where the byte oracle stands
/// after this run, and the clause that goes on the verdict line.
fn coverage_report(backend: Backend, rows: &[(&str, Outcome)]) -> (String, String) {
    let mut out = String::from("\n== coverage ==");
    let (mut against_xz, mut against_plain, mut pinned) = (0u64, 0u64, false);
    for (name, outcome) in rows {
        let detail = match outcome {
            Outcome::NotRun(why) => (*why).to_owned(),
            Outcome::Failed => "FAILED — it vouches for nothing".to_owned(),
            Outcome::Ran(c) => {
                against_xz += c.against_xz;
                against_plain += c.against_plain;
                pinned |= c.pins_oracle;
                let mut what = Vec::new();
                if c.against_xz > 0 {
                    what.push(format!("{} bytes against xz -dc", c.against_xz));
                }
                if c.against_plain > 0 {
                    what.push(format!("{} bytes against the plain original", c.against_plain));
                }
                match (what.is_empty(), c.note.is_empty()) {
                    (true, _) => format!("no bytes compared — {}", c.note),
                    (false, true) => what.join(", "),
                    (false, false) => format!("{} — {}", what.join(", "), c.note),
                }
            }
        };
        let _ = write!(out, "\n{name:<13}{detail}");
    }

    let total = against_xz + against_plain;
    let (oracle, verdict) = if total == 0 {
        ("NO BYTES WERE COMPARED in this run".to_owned(), "NO BYTES COMPARED".to_owned())
    } else if against_plain == 0 {
        (
            format!("not leaned on — all {against_xz} compared bytes answered to xz -dc itself"),
            format!("{total} bytes compared, all against xz -dc"),
        )
    } else if pinned {
        (
            format!(
                "pinned here — full-decode found xz -dc equal to the plain original over the \
                 whole file, and {against_plain} bytes rest on that"
            ),
            format!("{total} bytes compared, oracle pinned"),
        )
    } else {
        (
            format!(
                "UNPINNED here — {against_plain} bytes rest on the plain original and \
                 full-decode did not pass in this run, so they are a byte check only for a \
                 file `xz -dc | cmp` has already agreed with"
            ),
            format!("{total} bytes compared, oracle UNPINNED"),
        )
    };
    let _ = write!(out, "\n{:<13}{oracle}", "oracle");
    let _ = write!(
        out,
        "\n{:<13}{backend} \u{2014} what read_at ran on in every stage above",
        "backend"
    );
    let _ = write!(
        out,
        "\n{:<13}{} \u{2014} what computed every block check over the bytes above",
        "checks",
        check_implementation()
    );
    (out, verdict)
}

/// Run every stage, printing as it goes. `Ok(false)` means a stage failed.
fn run(cfg: &Config) -> Result<bool, String> {
    let size = std::fs::metadata(&cfg.xz).map_err(|e| format!("{}: {e}", cfg.xz.display()))?.len();
    if !cfg.backend.is_available() {
        return Err(format!(
            "this build does not carry the {} backend \u{2014} rebuild with \
             --features pgdt-xz-seek/{}",
            cfg.backend,
            cfg.backend.feature()
        ));
    }
    say(&format!(
        "file      {}\nsize      {size} compressed bytes\nplain     {}\nbackend   {}\n\
         checks    {}\nstarted   {}",
        cfg.xz.display(),
        cfg.plain
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "(none \u{2014} the byte stages are skipped)".to_owned()),
        cfg.backend,
        check_implementation(),
        now(),
    ));

    let table = match stage("walk", &cfg.xz, || walk(cfg)) {
        Ok(t) => t,
        Err(why) => {
            say(&format!("FAILED stage walk: {why}"));
            say(&format!("\n{} \u{2014} 1 STAGE FAILED", cfg.xz.display()));
            return Ok(false);
        }
    };

    let mut report: Vec<(&str, Outcome)> =
        vec![("walk", Outcome::Ran(Coverage::none("the table, built from the file's footers")))];
    let mut failed = 0usize;
    let mut go = |name: &'static str, body: &mut dyn FnMut() -> Result<Coverage, String>| {
        if !cfg.only.is_empty() && !cfg.only.iter().any(|s| s == name) {
            say(&format!("-- stage {name} not selected"));
            report.push((name, Outcome::NotRun("--only left it out")));
            return;
        }
        match stage(name, &cfg.xz, body) {
            Ok(covered) => report.push((name, Outcome::Ran(covered))),
            Err(why) => {
                say(&format!("FAILED stage {name}: {why}"));
                report.push((name, Outcome::Failed));
                failed += 1;
            }
        }
    };
    go("reinject", &mut || reinject(cfg, &table));
    go("listing", &mut || listing(cfg, &table));
    go("stream-slice", &mut || stream_slice(cfg, &table));
    go("pipeline", &mut || pipeline(cfg, &table));
    go("pairs", &mut || pairs(cfg, &table));
    go("throughput", &mut || throughput(cfg, &table));
    if cfg.full_decode {
        go("full-decode", &mut || full_decode(cfg));
    } else {
        report.push((
            "full-decode",
            Outcome::NotRun("not asked for — it is opt-in, with --full-decode"),
        ));
    }

    let (coverage, verdict) = coverage_report(cfg.backend, &report);
    say(&coverage);
    say(&format!(
        "\n{} \u{2014} {}, {verdict}, read_at on {} with the {} checks",
        cfg.xz.display(),
        if failed == 0 { "ALL OK".to_owned() } else { format!("{failed} STAGES FAILED") },
        cfg.backend,
        check_implementation()
    ));
    Ok(failed == 0)
}

/// Run one stage, timing it and printing its opening and closing lines.
///
/// The closing line is `ok stage <name>` or `FAILED stage <name>`, which is what
/// the module doc's progress count (`grep -c '^ok stage'`) counts.
fn stage<T>(
    name: &str,
    path: &Path,
    body: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    say(&format!(
        "\n== stage {name}  {}  {} ==",
        path.file_name().unwrap_or_default().to_string_lossy(),
        now()
    ));
    let start = Instant::now();
    let out = body();
    let secs = start.elapsed().as_secs_f64();
    match &out {
        Ok(_) => say(&format!("ok stage {name} {secs:.1}s")),
        Err(_) => say(&format!("FAILED stage {name} {secs:.1}s")),
    }
    out
}

fn now() -> String {
    // No chrono here, and none wanted: seconds since the epoch is enough to
    // subtract two lines of the log, and `date -d @<n>` renders it.
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => format!("t={}", d.as_secs()),
        Err(_) => "t=?".to_owned(),
    }
}

fn open(path: &Path) -> Result<File, String> {
    File::open(path).map_err(|e| format!("{}: {e}", path.display()))
}

// ---------------------------------------------------------------- stage: walk

/// The backward footer walk, timed, and the shape it found.
///
/// The walk's design commits to one access per stream and to no throughput
/// figure; this is the measurement that records what that costs on a real file.
/// Its floor is one read a stream (`docs/design/decisions.md`, "D216"), so on a
/// spindle the drive's rotation rather than the code decides it. Of what a
/// build changes only the check implementation computing the walk's CRC32s is in
/// this stage (`docs/design/decisions.md`, "D269"), so it is also every pass's
/// drive-state control.
fn walk(cfg: &Config) -> Result<SeekTable, String> {
    let file = open(&cfg.xz)?;
    let start = Instant::now();
    let table = pgdt_xz_seek::walk(&file).map_err(|e| format!("{e}"))?;
    let secs = start.elapsed().as_secs_f64();
    let mut out = String::new();
    let _ = write!(
        out,
        "walk      {secs:.2}s for {} streams and {} blocks\n\
         shape     {} uncompressed bytes, largest block {}, seekable {}\n\
         table     {} bytes of BlockEntry, {} of StreamEntry",
        table.stream_count(),
        table.block_count(),
        table.uncompressed_size(),
        table.max_block_uncompressed(),
        table.is_seekable(),
        table.block_count() * size_of::<pgdt_xz_seek::BlockEntry>(),
        table.stream_count() * size_of::<pgdt_xz_seek::StreamEntry>(),
    );
    for frac in [0u64, 1, 2, 3, 4] {
        let at = table.uncompressed_size() / 4 * frac;
        let _ = write!(out, "\nseek_cost {at} -> {}", table.seek_cost(at));
    }
    say(&out);
    Ok(table)
}

// ------------------------------------------------------------ stage: reinject

/// `open_with_table` against the walk it replaces.
///
/// The table is persisted so nobody pays the walk twice
/// (`docs/design/decisions.md`, "D220"). The figure that states it is this one
/// beside the one above.
fn reinject(cfg: &Config, table: &SeekTable) -> Result<Coverage, String> {
    let start = Instant::now();
    let reader = cfg
        .builder()
        .open_with_table(open(&cfg.xz)?, table.clone())
        .map_err(|e| format!("open_with_table: {e}"))?;
    let secs = start.elapsed().as_secs_f64();
    if reader.index() != table {
        return Err("the re-injected reader's index is not the table it was given".to_owned());
    }
    say(&format!("reinject  {secs:.4}s, against the walk above — no bytes of the file are read"));
    Ok(Coverage::none("the re-injected reader's index against the walked table"))
}

// ------------------------------------------------------------- stage: listing

/// The walked table against `xz --list -vv --robot`, field for field.
///
/// This is the level beneath the byte property: a table that disagrees with the
/// reference listing is wrong before anything is decoded, and the failure says
/// so instead of surfacing as a mismatched read.
fn listing(cfg: &Config, table: &SeekTable) -> Result<Coverage, String> {
    let start = Instant::now();
    let theirs = pgdt_xz_seek_harness::oracle::table_for(&cfg.xz).map_err(|e| format!("{e}"))?;
    let secs = start.elapsed().as_secs_f64();
    say(&format!(
        "listing   {secs:.2}s for xz --list -vv --robot over {} streams",
        theirs.stream_count()
    ));

    if theirs.compressed_file_size != table.compressed_file_size {
        return Err(format!(
            "file size: xz says {}, the walk {}",
            theirs.compressed_file_size, table.compressed_file_size
        ));
    }
    if theirs.streams.len() != table.streams.len() {
        return Err(format!(
            "stream count: xz says {}, the walk {}",
            theirs.streams.len(),
            table.streams.len()
        ));
    }
    if theirs.blocks.len() != table.blocks.len() {
        return Err(format!(
            "block count: xz says {}, the walk {}",
            theirs.blocks.len(),
            table.blocks.len()
        ));
    }
    for (i, (a, b)) in theirs.streams.iter().zip(&table.streams).enumerate() {
        if a != b {
            return Err(format!("stream {i}: xz says {a:?}, the walk {b:?}"));
        }
    }
    for (i, (a, b)) in theirs.blocks.iter().zip(&table.blocks).enumerate() {
        if a != b {
            return Err(format!("block {i}: xz says {a:?}, the walk {b:?}"));
        }
    }
    say(&format!(
        "listing   identical: {} streams and {} blocks, every field",
        table.stream_count(),
        table.block_count()
    ));
    Ok(Coverage::none(&format!(
        "the table's fields against xz --list -vv --robot, over {} streams and {} blocks",
        table.stream_count(),
        table.block_count()
    )))
}

// -------------------------------------------------------- stage: stream-slice

/// `xz -dc` as the oracle at real depth, and the plain original pinned to it.
///
/// A stream is independently decodable, so its compressed bytes cut out of the
/// file are a valid `.xz` file. Decoding one with the reference decoder costs a
/// stream, not a file, and it can be done at any depth — which is exactly what
/// the literal pipeline cannot do here. Each sampled stream checks two things:
/// the plain original agrees with `xz -dc` over that stream's whole range, and
/// `read_at` does too over sub-ranges inside it.
///
/// Skipped on a single-stream file, where there is nothing to cut.
fn stream_slice(cfg: &Config, table: &SeekTable) -> Result<Coverage, String> {
    let Some(plain) = &cfg.plain else {
        say("stream-slice skipped: no --plain to compare against");
        return Ok(Coverage::none("skipped: no --plain to compare against"));
    };
    if table.stream_count() < 2 {
        say("stream-slice skipped: one stream, so a slice is the whole file");
        return Ok(Coverage::none("skipped: one stream, so a slice is the whole file"));
    }
    let plain = open(plain)?;
    let xz = open(&cfg.xz)?;
    let mut reader = cfg
        .builder()
        .open_with_table(open(&cfg.xz)?, table.clone())
        .map_err(|e| format!("open_with_table: {e}"))?;

    std::fs::create_dir_all(&cfg.scratch).map_err(|e| format!("{}: {e}", cfg.scratch.display()))?;
    let staged = cfg.scratch.join(format!("corpus-slice-{}.xz", std::process::id()));

    let n = cfg.slices.min(table.stream_count());
    let mut checked_bytes = 0u64;
    let (mut read_at_bytes, mut read_at_pairs) = (0u64, 0usize);
    for k in 0..n {
        let s = &table.streams[k * (table.stream_count() - 1) / n.max(1)];
        let mut compressed = vec![0u8; s.compressed_size as usize];
        xz.read_exact_at(&mut compressed, s.compressed_offset)
            .map_err(|e| format!("stream at {}: {e}", s.compressed_offset))?;
        std::fs::write(&staged, &compressed).map_err(|e| format!("{}: {e}", staged.display()))?;

        let out = Command::new("xz")
            .args(["-dc", "--"])
            .arg(&staged)
            .output()
            .map_err(|e| format!("xz -dc: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "xz -dc over the stream at {} failed ({}): {}",
                s.compressed_offset,
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        if out.stdout.len() as u64 != s.uncompressed_size {
            return Err(format!(
                "the stream at {}: xz -dc produced {} bytes, the table says {}",
                s.compressed_offset,
                out.stdout.len(),
                s.uncompressed_size
            ));
        }

        let mut ground = vec![0u8; out.stdout.len()];
        plain
            .read_exact_at(&mut ground, s.uncompressed_offset)
            .map_err(|e| format!("the plain original at {}: {e}", s.uncompressed_offset))?;
        if ground != out.stdout {
            return Err(format!(
                "the plain original disagrees with xz -dc over the stream at \
                 uncompressed {}..{}",
                s.uncompressed_offset,
                s.uncompressed_offset + s.uncompressed_size
            ));
        }

        // Sub-ranges inside the stream, so `read_at` is measured against the
        // reference decoder's own output rather than only against the original.
        for (off, len) in sub_ranges(s.uncompressed_offset, s.uncompressed_size) {
            let mut buf = vec![0u8; len];
            let got =
                reader.read_at(off, &mut buf).map_err(|e| format!("read_at({off}, {len}): {e}"))?;
            let want = &out.stdout[(off - s.uncompressed_offset) as usize..][..len];
            if got != len || buf != want {
                return Err(format!(
                    "read_at({off}, {len}) returned {got} bytes that differ from xz -dc's \
                     over the stream at compressed {}",
                    s.compressed_offset
                ));
            }
            read_at_bytes += len as u64;
            read_at_pairs += 1;
        }
        checked_bytes += s.uncompressed_size;
        if k % 8 == 0 {
            say(&format!(
                "slice     {}/{n} streams re-decoded, {checked_bytes} bytes agreed",
                k + 1
            ));
        }
    }
    let _ = std::fs::remove_file(&staged);
    say(&format!(
        "slice     {n} streams: xz -dc, the plain original and read_at all agree \
         over {checked_bytes} bytes"
    ));
    Ok(Coverage {
        against_xz: checked_bytes + read_at_bytes,
        note: format!(
            "{n} streams re-decoded by xz: the plain original over each whole stream, \
             and {read_at_pairs} read_at pairs inside them"
        ),
        ..Coverage::default()
    })
}

/// A few `(offset, len)` inside one stream: its first bytes, its middle, and the
/// range that ends at its last byte.
fn sub_ranges(offset: u64, size: u64) -> Vec<(u64, usize)> {
    let mut out = vec![(offset, 1.min(size) as usize)];
    if size > 4096 {
        out.push((offset + size / 2, 4096));
        out.push((offset + size - 4096, 4096));
    }
    out
}

// ------------------------------------------------------------ stage: pipeline

/// The property's literal command, at offsets shallow enough to afford it.
///
/// `xz -dc | dd` re-decodes from zero, so its cost grows with the offset. These
/// run in the first gigabyte and just past it, where it is affordable, and they
/// are what ties the plain original to `xz -dc`'s output at the file's head on a
/// single-stream file, where the stream slices do not run. The head is also the
/// region [`DEFAULT_PROBE_FROM`] skips for compressing unlike the rest.
fn pipeline(cfg: &Config, table: &SeekTable) -> Result<Coverage, String> {
    let Some(plain) = &cfg.plain else {
        say("pipeline skipped: no --plain to compare against");
        return Ok(Coverage::none("skipped: no --plain to compare against"));
    };
    let plain = open(plain)?;
    let size = table.uncompressed_size();
    let mut reader = cfg.builder().open(open(&cfg.xz)?).map_err(|e| format!("opening: {e}"))?;
    let mut run = 0usize;
    let mut skipped = 0usize;
    let mut compared = 0u64;
    for (off, len) in [
        (0u64, 4096usize),
        (1, 4096),
        (65_535, 65_536),
        (1 << 20, 65_536),
        (1 << 24, 65_536),
        (100_000_007, 65_536),
        (1 << 30, 65_536),
        ((1 << 30) + 12_345, 4096),
    ] {
        // A fixed offset list keeps the probe points comparable between files.
        // One past the end of a *small* file is not a case worth carrying — the
        // fixture sweep owns end-of-file behaviour — so it is skipped and
        // counted rather than failing a run over the real corpus's smaller
        // sibling.
        if off + len as u64 > size {
            skipped += 1;
            continue;
        }
        let want = pipeline_bytes(&cfg.xz, off, len).map_err(|e| format!("the pipeline: {e}"))?;
        if want.len() != len {
            return Err(format!("`xz -dc | dd` at {off}+{len} returned {} bytes", want.len()));
        }
        let mut ground = vec![0u8; len];
        plain
            .read_exact_at(&mut ground, off)
            .map_err(|e| format!("the plain original at {off}: {e}"))?;
        if ground != want {
            return Err(format!("the plain original disagrees with `xz -dc | dd` at {off}+{len}"));
        }
        let mut buf = vec![0u8; len];
        let got =
            reader.read_at(off, &mut buf).map_err(|e| format!("read_at({off}, {len}): {e}"))?;
        if got != len || buf != want {
            return Err(format!(
                "read_at({off}, {len}) returned {got} bytes that differ from `xz -dc | dd`"
            ));
        }
        run += 1;
        // Two comparisons against the pipeline's own bytes: the plain original,
        // and `read_at`.
        compared += 2 * len as u64;
    }
    say(&format!(
        "pipeline  {run} pairs through `xz -dc | dd`, all three sources agree \
         ({skipped} past the end of this file, skipped)"
    ));
    Ok(Coverage {
        against_xz: compared,
        note: format!(
            "{run} pairs through the literal `xz -dc | dd`, each against both the plain \
             original and read_at ({skipped} past this file's end, skipped)"
        ),
        ..Coverage::default()
    })
}

// --------------------------------------------------------------- stage: pairs

/// Positioned reads in two orders, against the plain original.
///
/// The fixture sweep's shape, adapted in the one place this scale forces: its
/// fresh-reader arm opens a reader per pair through `Builder::open`, which here
/// would be a walk per pair. The fresh reader is built with `open_with_table`
/// instead — it still starts from no decode state, which is the whole point of
/// the second order, and it does not re-pay the walk.
///
/// Lengths stop at 1 MiB. The fixture sweep crosses lengths with the largest
/// block, and here that is 128 MiB — a length that says nothing a 1 MiB read
/// does not, at a thousand times the memory.
fn pairs(cfg: &Config, table: &SeekTable) -> Result<Coverage, String> {
    let Some(plain) = &cfg.plain else {
        say("pairs skipped: no --plain to compare against");
        return Ok(Coverage::none("skipped: no --plain to compare against"));
    };
    let plain = open(plain)?;
    let size = table.uncompressed_size();
    let mut set = structured(table, cfg.pairs);
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for i in (1..set.len()).rev() {
        set.swap(i, (rng.next() % (i as u64 + 1)) as usize);
    }

    let mut live = cfg
        .builder()
        .open_with_table(open(&cfg.xz)?, table.clone())
        .map_err(|e| format!("open_with_table: {e}"))?;
    let start = Instant::now();
    let mut compared = 0u64;
    for (i, &(off, len)) in set.iter().enumerate() {
        let want_len = (size.saturating_sub(off) as usize).min(len);
        let mut ground = vec![0u8; want_len];
        plain
            .read_exact_at(&mut ground, off.min(size))
            .map_err(|e| format!("the plain original at {off}: {e}"))?;

        let mut buf = vec![0u8; len];
        let got = live
            .read_at(off, &mut buf)
            .map_err(|e| format!("at {off}+{len}, long-lived reader: {e}"))?;
        if got != want_len || buf[..got] != ground[..] {
            return Err(format!(
                "at {off}+{len}: the long-lived reader returned {got} bytes, the plain \
                 original has {want_len}"
            ));
        }

        let mut once = cfg
            .builder()
            .open_with_table(open(&cfg.xz)?, table.clone())
            .map_err(|e| format!("open_with_table: {e}"))?;
        let mut fresh = vec![0u8; len];
        let m = once
            .read_at(off, &mut fresh)
            .map_err(|e| format!("at {off}+{len}, fresh reader: {e}"))?;
        if m != got || fresh[..m] != buf[..got] {
            return Err(format!(
                "at {off}+{len}: a fresh reader returned {m} bytes and the long-lived one \
                 {got}, which matched the original, so a fresh reader's cold read is wrong"
            ));
        }
        // Only the long-lived reader is held against the oracle; the fresh one
        // is held against the long-lived reader, which is a different claim.
        compared += got as u64;
        if i % 100 == 0 {
            say(&format!("pairs     {i}/{} at {:.1}s", set.len(), start.elapsed().as_secs_f64()));
        }
    }
    say(&format!(
        "pairs     {} pairs in two orders, {:.1}s, all agree with the plain original",
        set.len(),
        start.elapsed().as_secs_f64()
    ));
    Ok(Coverage {
        against_plain: compared,
        note: format!(
            "{} read_at pairs, each in two orders and each held against the plain original",
            set.len()
        ),
        ..Coverage::default()
    })
}

/// The structured pair set, sampled down to roughly `budget` pairs.
///
/// Block and stream boundaries at `b-1, b, b+1`, the offsets around EOF, and a
/// seeded random set — the fixture sweep's shape, over a sample of the blocks
/// rather than all of them, because 31,150 blocks crossed with six lengths is a
/// million pairs and each one here costs a block decode.
fn structured(table: &SeekTable, budget: usize) -> Vec<(u64, usize)> {
    let lengths = [1usize, 4096, 1 << 20];
    let size = table.uncompressed_size();
    let mut offsets = vec![0u64];

    let want_blocks = (budget / (lengths.len() * 6)).max(1);
    let stride = table.block_count().div_ceil(want_blocks).max(1);
    for b in table.blocks.iter().step_by(stride) {
        for o in [b.uncompressed_offset, b.uncompressed_offset + b.uncompressed_size] {
            offsets.extend([o.saturating_sub(1), o, o + 1]);
        }
    }
    let stream_stride = table.stream_count().div_ceil(want_blocks).max(1);
    for s in table.streams.iter().step_by(stream_stride) {
        let o = s.uncompressed_offset;
        offsets.extend([o.saturating_sub(1), o, o + 1]);
    }
    offsets.extend([size.saturating_sub(1), size, size + 1, size + 4096]);
    offsets.retain(|o| *o <= size + 4096);
    offsets.sort_unstable();
    offsets.dedup();

    let mut out = Vec::new();
    for &o in &offsets {
        for &l in &lengths {
            out.push((o, l));
        }
    }
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..(budget / 10).max(16) {
        let offset = if size == 0 { 0 } else { rng.next() % (size + 1) };
        let len = (1usize << (rng.next() % 21)).max(1);
        out.push((offset, len));
    }
    out.sort_unstable();
    out.dedup();
    if out.len() > budget {
        let stride = out.len().div_ceil(budget);
        out = out.into_iter().step_by(stride).collect();
    }
    out
}

// ---------------------------------------------------------- stage: throughput

/// Sequential `read_at` MB/s, and cold-start seek latency.
///
/// The sequential read starts at the first stream — or, on a single-stream
/// file, block — boundary at or past `--probe-from`, offset 0 only where there is
/// none: the file's head compresses far better and decodes unlike the rest of
/// it. The cold seeks are uniform over the whole file.
///
/// **Nothing here is compared against anything.** A comparison would put a
/// second read of the plain original on the same spindle and the figure would be
/// the disk's rather than the decoder's. Correctness is the stages above.
fn throughput(cfg: &Config, table: &SeekTable) -> Result<Coverage, String> {
    let from = probe_offset(table, cfg.probe_from);
    let size = table.uncompressed_size();
    let want = cfg.read_bytes.min(size.saturating_sub(from));

    let mut reader = cfg
        .builder()
        .open_with_table(open(&cfg.xz)?, table.clone())
        .map_err(|e| format!("open_with_table: {e}"))?;
    let mut buf = vec![0u8; READ_BUF];
    let start = Instant::now();
    let mut done = 0u64;
    while done < want {
        let n = reader
            .read_at(from + done, &mut buf)
            .map_err(|e| format!("read_at({}, {READ_BUF}): {e}", from + done))?;
        if n == 0 {
            break;
        }
        done += n as u64;
    }
    let secs = start.elapsed().as_secs_f64();
    say(&format!(
        "sequential {done} uncompressed bytes from {from} in {secs:.1}s — \
         {:.1} MB/s, buffer {READ_BUF}",
        done as f64 / secs / 1e6
    ));

    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut times = Vec::new();
    let mut probe = vec![0u8; 4096];
    for _ in 0..cfg.seeks {
        let at = rng.next() % size.max(1);
        let mut cold = cfg
            .builder()
            .open_with_table(open(&cfg.xz)?, table.clone())
            .map_err(|e| format!("open_with_table: {e}"))?;
        let start = Instant::now();
        cold.read_at(at, &mut probe).map_err(|e| format!("read_at({at}, 4096): {e}"))?;
        times.push(start.elapsed().as_secs_f64());
    }
    times.sort_by(f64::total_cmp);
    say(&format!(
        "cold-seek {} random 4 KiB reads, each from a fresh reader over the table: \
         min {:.3}s median {:.3}s max {:.3}s",
        times.len(),
        times.first().copied().unwrap_or(0.0),
        times.get(times.len() / 2).copied().unwrap_or(0.0),
        times.last().copied().unwrap_or(0.0),
    ));
    Ok(Coverage::none("timings only, deliberately: a comparison here would time the spindle"))
}

/// The uncompressed offset of the first stream — or block, on a single-stream
/// file — whose compressed bytes start at or after `compressed_from`.
fn probe_offset(table: &SeekTable, compressed_from: u64) -> u64 {
    if table.stream_count() > 1
        && let Some(s) = table.streams.iter().find(|s| s.compressed_offset >= compressed_from)
    {
        return s.uncompressed_offset;
    }
    table
        .blocks
        .iter()
        .find(|b| b.compressed_offset >= compressed_from)
        .map(|b| b.uncompressed_offset)
        .unwrap_or(0)
}

// --------------------------------------------------------- stage: full-decode

/// `xz -dc | cmp -` over the whole file.
///
/// The one stage that settles plain-against-`xz -dc` outright instead of by
/// sample, and the reason it is opt-in and last: it reads the compressed file
/// and the 784 GB original off the same spindle, interleaved.
///
/// **The pipe is built here rather than handed to a shell.** `sh -c 'a | b'`
/// reports only `b`'s status, so an `xz` that emitted every correct byte and
/// *then* failed would pass — and the shell fix for that, `set -o pipefail`, is
/// a bashism this would be relying on `/bin/sh` to be, which is the same
/// dependence on whatever the local system holds that
/// `docs/design/decisions.md`, "D276" refuses. Both children are waited on and
/// both statuses are checked, `cmp` first: a mismatch makes `cmp` exit early and
/// `xz` die of `SIGPIPE`, and the mismatch is the fault worth naming.
fn full_decode(cfg: &Config) -> Result<Coverage, String> {
    let Some(plain) = &cfg.plain else {
        say("full-decode skipped: no --plain to compare against");
        return Ok(Coverage::none("skipped: no --plain to compare against"));
    };
    let start = Instant::now();
    let mut decoder = Command::new("xz")
        .args(["-dc", "--"])
        .arg(&cfg.xz)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("xz -dc: {e}"))?;
    let pipe = decoder.stdout.take().ok_or_else(|| "xz -dc: no stdout pipe".to_owned())?;
    let mut comparer = Command::new("cmp")
        .args(["--", "-"])
        .arg(plain)
        .stdin(pipe)
        .spawn()
        .map_err(|e| format!("cmp: {e}"))?;

    let compared = comparer.wait().map_err(|e| format!("cmp: {e}"))?;
    let decoded = decoder.wait().map_err(|e| format!("xz -dc: {e}"))?;
    let secs = start.elapsed().as_secs_f64();
    if !compared.success() {
        return Err(format!(
            "cmp exited {compared} after {secs:.0}s — the difference is on stderr above"
        ));
    }
    if !decoded.success() {
        return Err(format!(
            "cmp found no difference, but xz -dc exited {decoded} after {secs:.0}s"
        ));
    }
    let size = std::fs::metadata(plain).map_err(|e| format!("{}: {e}", plain.display()))?.len();
    say(&format!(
        "full      xz -dc equals the plain original, byte for byte, over {size} bytes \
         in {secs:.0}s"
    ));
    Ok(Coverage {
        against_xz: size,
        pins_oracle: true,
        note: "xz -dc against the plain original over the whole file — this is the pin".to_owned(),
        ..Coverage::default()
    })
}
