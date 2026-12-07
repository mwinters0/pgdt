//! One measured shape, run once, with the counting window scoped to it.
//!
//! This is the Rust half of the measurement instrument. It stages, hands `perf` a signal
//! saying *now*, does exactly the work the shape names, hands `perf` a signal
//! saying *stop*, and tears down. It runs **one** shape per invocation and owns
//! no reps, no statistics and no formatting — `scripts/measure.py` owns all
//! three, because a measured shape must be Rust driving this crate's own API
//! through the real seam and none of that bookkeeping needs to be.
//!
//! `scripts/measure.py` builds it in the release image, one build a leg, and runs it in a
//! container (`--figure xzseek-backend`, `xzseek-checks`, `xzseek-decoder-reuse`). A hand run:
//!
//! ```sh
//! (cd scripts && uv run release.py build --package pgdt-xz-seek-harness --bin bench \
//!     --features pgdt-xz-seek/default --target x86_64-unknown-linux-gnu)
//! python3 scripts/contained.py -- \
//!     target/release-image/target/x86_64-unknown-linux-gnu/release/bench read-all --file <file.xz>
//! ```
//!
//! # The counting window is the shape, not the process
//!
//! A `perf stat` wrapped around the whole process counts its start, the fixture
//! open, the footer walk and the teardown along with the shape. None of it is
//! the claim, and none of it grows with the read: beside a whole-file read it
//! vanishes, while a `read-at` near a block's start can be no larger than it.
//!
//! So `perf` is started with `--delay=-1`, which leaves its counters disabled,
//! and this process turns them on and off around the region that *is* the claim:
//!
//! * `XZ_SEEK_PERF_CTL_FIFO` — the fifo `perf` reads commands from.
//! * `XZ_SEEK_PERF_ACK_FIFO` — the fifo `perf` writes `ack` to, which is what
//!   makes `enable` a barrier rather than a request. Without waiting for it, the
//!   first milliseconds of the shape race the counters being armed.
//!
//! Both come from the environment rather than from the command line, so the
//! argv is about the shape and nothing else, and so that a shape can be run by
//! hand with no fifos in the environment, ungated. **A line on stderr says
//! which of those two happened** (`gated: yes` or `gated: no`, the last line
//! but on `read-range`, whose plan lines follow it), because a short shape's
//! ungated count is mostly process startup and there is otherwise nothing in the
//! output that would say so.
//!
//! **A gated run is not the ungated run less its edges.** Holding the fifos
//! moves the heap's state, and glibc's dynamic mmap threshold
//! (`docs/design/measurements.md`, "What an instrument can see, and what only a
//! sitting can") turns that into a different count *inside* the window: under
//! `liblzma`, by more than the window removes, a difference that pinning the
//! threshold takes away (`runs/dwal-48.5-window-20261203/readings.txt`). So
//! compare a gated count with a gated count, never with a whole-process one.
//!
//! **The register's figures do not use the window**: `measure.py` counts the whole process
//! under `count-instructions`, the instrument every counted figure there shares, which opens its
//! counter at the `exec`. For `read-all` what that adds is the process's start and exit, the
//! open and the walk of an index a few blocks long, the same work in both arms of every pair
//! the figures take but for the walk's own CRC32s, which go through the build's check
//! implementation as a block's check does (`docs/design/decisions.md`, "D269"). Read by hand
//! against the window on the hub, it is a share of the read well below every claim the
//! figures make, and it cancels in each difference they take (the readings above). Rejected:
//! teaching `count-instructions` this protocol, which would change the instrument
//! `release-profile` reads in order to remove less than the protocol perturbs. The window
//! stays for a hand run under `perf` and for the shapes whose read is short.
//!
//! `perf`'s side of this protocol is the measuring harness's to verify, not an
//! entry in `docs/design/xz-invariants.md`: that register is walked when a new
//! `xz`, `liblzma` or `xz4rust` lands, while `perf` is tied to the running
//! kernel, and a broken `--control` fails to take a figure loudly and cannot
//! make a claim quietly false.
//!
//! # The shapes
//!
//! `read-all` is the one a published figure reads; `read-at` and `read-range`
//! serve the crate's own questions, a cold seek's cost and the pool's, and have
//! no figure of their own.
//!
//! | shape | measured region | figures |
//! |---|---|---|
//! | `read-all` | a sequential `read_at` walk over the whole file | all three |
//! | `read-at` | one positioned `read_at` from a reader that has decoded nothing | none |
//! | `read-range` | a whole-file [`pgdt_xz_seek::RangeRead`] at `--workers` workers | none |
//!
//! The three are `docs/design/measurements.md`'s `xzseek-backend`, `xzseek-checks`
//! and `xzseek-decoder-reuse`.
//!
//! All three shapes stage the seek table **outside** the window, through
//! [`pgdt_xz_seek::Builder::open`], so no shape measures the footer walk: that is a
//! call-count assertion in the standing gate — `docs/design/decisions.md`,
//! "D274" — and not a counter question any more. The fill buffer `read-all` and
//! `read-range` deliver into is staged out there with it, for a reason a
//! tidiness argument would understate — [`fill_buffer`].
//!
//! **`read-range` puts the pool's whole life inside the window**: the handle is
//! built, drained and dropped between the two signals, so the threads, the
//! channels, the slots and the join are all counted. One worker against two is
//! then the same entry point at one declared parameter, and everything the
//! second worker costs happens in here.
//!
//! **The worker count a run reports is the plan's, not the one asked for.** A
//! budget too small for two workers clamps to one silently, which would make
//! a one-against-two comparison's arms the same read and report 1.000x as a
//! finding; the `workers:` line is what each arm is held to.
//!
//! # What keeps the sink from being the figure
//!
//! Whatever consumes the decoded bytes is inside the window, so it has to cost
//! nothing next to the decode. Every shape hands the filled buffer, through
//! `Sink::take`, to [`std::hint::black_box`] and adds one byte of it to an
//! accumulator, which is `O(1)` per call rather than per byte. A fold over the
//! bytes — a checksum, a sum — would be a second measurement of the decoded
//! volume added to the first, and on `read-all` it would be large enough to move
//! the backend ratio (`docs/design/measurements.md`, `xzseek-backend`).

#![forbid(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::hint::black_box;
use std::io::{BufRead, BufReader, Write as _};
use std::path::PathBuf;
use std::sync::Arc;

use pgdt_xz_seek::{Backend, Builder, Bulk, RangePlan, Reader, check_implementation};

/// The sequential read's buffer, matching `corpus.rs`: the first downstream's
/// forward walk shape.
const READ_BUF: usize = 1 << 20;

/// The byte budget a `read-range` run is planned under when none is named.
///
/// One gibibyte, which admits far more workers than any arm asks for on any
/// fixture in the bench corpus. The budget is *not* what a `read-range` arm
/// varies: it is there so the worker count binds, because a budget that bound
/// would clamp the arm to one worker and hand a one-against-two comparison two
/// identical reads.
const RANGE_BUDGET: u64 = 1 << 30;

fn main() -> std::process::ExitCode {
    let cfg = match Config::from_args() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            return std::process::ExitCode::from(2);
        }
    };
    match run(&cfg) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("bench: {e}");
            std::process::ExitCode::from(2)
        }
    }
}

const USAGE: &str = "\
usage: bench <shape> [options]

shapes:
  read-all              sequential read_at over the whole file
  read-at               one positioned read_at from a reader that has decoded
                        nothing, at --offset for --len bytes
  read-range            a bulk range read over the whole file at --workers
                        workers, built, drained and dropped inside the window

options:
  --fixture <name>      a file inside the bench staging directory
  --file <path>         an .xz file by path, instead of --fixture
  --dir <path>          the staging directory (default $XZ_SEEK_BENCH_DIR)
  --offset <bytes>      read-at: the uncompressed offset (default 0)
  --len <bytes>         read-at: bytes to read (default 65536)
  --workers <n>         read-range: workers to ask for (default 1)
  --budget <bytes>      read-range: the byte budget (default 1 GiB, which binds
                        on nothing the bench corpus asks for)
  --backend <name>      liblzma or xz4rust; default is the build's own

The counting window is scoped by $XZ_SEEK_PERF_CTL_FIFO and
$XZ_SEEK_PERF_ACK_FIFO when both are set; without them the shape runs ungated
and stderr says so.
";

/// One invocation: which shape, over which file, under which backend.
struct Config {
    shape: Shape,
    file: PathBuf,
    offset: u64,
    len: usize,
    workers: usize,
    budget: u64,
    backend: Backend,
}

/// The variants share a prefix because the *shapes* do: `read-all`, `read-at`
/// and `read-range` are the words a command line and a figure's arms are
/// written in, and a variant named for anything else would need translating at
/// both ends.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    ReadAll,
    ReadAt,
    ReadRange,
}

impl Shape {
    fn name(self) -> &'static str {
        match self {
            Shape::ReadAll => "read-all",
            Shape::ReadAt => "read-at",
            Shape::ReadRange => "read-range",
        }
    }
}

impl Config {
    fn from_args() -> Result<Config, String> {
        let mut args = std::env::args().skip(1);
        let mut shape = None;
        let mut fixture: Option<String> = None;
        let mut file: Option<PathBuf> = None;
        let mut dir: Option<String> = None;
        let mut offset = 0u64;
        let mut len = 64 << 10;
        let mut workers = 1usize;
        let mut budget = RANGE_BUDGET;
        // `Backend::DEFAULT` is not public and does not need to be: the rule is
        // "liblzma wherever it is compiled, xz4rust otherwise", and
        // `compiled_backends()` lists what this build carries in feature order,
        // so its first entry is that rule's answer. Same reasoning as
        // `corpus.rs`.
        let mut backend = *pgdt_xz_seek_harness::compiled_backends()
            .first()
            .expect("a build with no backend does not compile");
        while let Some(a) = args.next() {
            let mut value = |name: &str| -> Result<String, String> {
                args.next().ok_or_else(|| format!("{name} needs a value"))
            };
            match a.as_str() {
                "--fixture" => fixture = Some(value("--fixture")?),
                "--file" => file = Some(PathBuf::from(value("--file")?)),
                "--dir" => dir = Some(value("--dir")?),
                "--offset" => offset = number(&value("--offset")?)?,
                "--len" => len = number(&value("--len")?)? as usize,
                "--workers" => workers = number(&value("--workers")?)? as usize,
                "--budget" => budget = number(&value("--budget")?)?,
                "--backend" => backend = parse_backend(&value("--backend")?)?,
                other if other.starts_with('-') => return Err(format!("unknown option {other}")),
                other => {
                    let s = match other {
                        "read-all" => Shape::ReadAll,
                        "read-at" => Shape::ReadAt,
                        "read-range" => Shape::ReadRange,
                        _ => return Err(format!("unknown shape {other:?}")),
                    };
                    if shape.replace(s).is_some() {
                        return Err("one shape at a time".to_owned());
                    }
                }
            }
        }
        let shape = shape.ok_or_else(|| "no shape given".to_owned())?;
        let file = match (file, fixture) {
            (Some(_), Some(_)) => return Err("--file and --fixture are alternatives".to_owned()),
            (Some(p), None) => p,
            (None, Some(name)) => pgdt_xz_seek_fixtures::bench::staging_dir(dir.as_deref())
                .map_err(|e| e.to_string())?
                .join(name),
            (None, None) => return Err("no --fixture and no --file".to_owned()),
        };
        Ok(Config { shape, file, offset, len, workers, budget, backend })
    }
}

fn number(s: &str) -> Result<u64, String> {
    s.parse().map_err(|_| format!("{s:?} is not a number"))
}

fn parse_backend(s: &str) -> Result<Backend, String> {
    match s {
        "liblzma" => Ok(Backend::Liblzma),
        "xz4rust" => Ok(Backend::Xz4rust),
        other => Err(format!("unknown backend {other:?} \u{2014} it is liblzma or xz4rust")),
    }
}

/// Stage, gate, work, ungate, report.
///
/// The report goes to **stderr** in every case, because stdout belongs to
/// `perf`'s own machinery in some invocations and because `measure.py` reads
/// these lines back to check the run was the one it asked for.
fn run(cfg: &Config) -> Result<(), String> {
    let file = File::open(&cfg.file).map_err(|e| format!("{}: {e}", cfg.file.display()))?;
    let mut gate = Gate::from_env()?;
    let mut sink = Sink::default();

    // The two seeking shapes read through a `File` by value; `read-range` needs
    // a source its handle can clone and send, so it opens the same file behind
    // an `Arc`. That is a shape difference and not an arm difference: no ratio
    // is ever taken between a `read-all` arm and a `read-range` one.
    let (uncompressed, plan) = match cfg.shape {
        Shape::ReadRange => {
            let reader = Builder::new()
                .backend(cfg.backend)
                .open(Arc::new(file))
                .map_err(|e| format!("{}: {e}", cfg.file.display()))?;
            let uncompressed = reader.index().uncompressed_size();
            let mut buf = fill_buffer(cfg.shape);
            gate.enable()?;
            let plan = read_range(&reader, uncompressed, cfg, &mut buf, &mut sink)?;
            gate.disable()?;
            (uncompressed, Some(plan))
        }
        Shape::ReadAll | Shape::ReadAt => {
            let mut reader = Builder::new()
                .backend(cfg.backend)
                .open(file)
                .map_err(|e| format!("{}: {e}", cfg.file.display()))?;
            let uncompressed = reader.index().uncompressed_size();
            let mut buf = fill_buffer(cfg.shape);
            gate.enable()?;
            match cfg.shape {
                Shape::ReadAll => read_all(&mut reader, &mut buf, &mut sink)?,
                Shape::ReadAt => read_at(&mut reader, cfg.offset, cfg.len, &mut sink)?,
                Shape::ReadRange => unreachable!("handled above"),
            }
            gate.disable()?;
            (uncompressed, None)
        }
    };

    let mut err = std::io::stderr().lock();
    let _ = writeln!(
        err,
        "shape: {}\nfile: {}\nbackend: {}\nchecks: {}\ndecoder: {}\nuncompressed: {uncompressed}\nbytes: {}\ncalls: {}\nsink: {}\ngated: {}",
        cfg.shape.name(),
        cfg.file.display(),
        cfg.backend,
        check_implementation(),
        decoder_lifetime(),
        sink.bytes,
        sink.calls,
        sink.acc,
        if gate.is_gated() { "yes" } else { "no" },
    );
    // The plan the read actually ran under, off the handle rather than off the
    // arguments: `workers` is what the budget and the block count admitted, and
    // it is the line that catches an arm silently clamped to one worker.
    if let Some(plan) = plan {
        let _ = writeln!(
            err,
            "workers: {}\nrequested: {}\nblocks: {}\nfootprint: {}",
            plan.workers(),
            plan.requested_workers(),
            plan.blocks(),
            plan.footprint(),
        );
    }
    Ok(())
}

/// How long this build's `xz4rust` decoder lives: one a block, as shipped, or one parked and
/// reset across blocks under `--cfg pgdt_xz_seek_decoder_reuse` (`docs/design/decisions.md`,
/// "D232").
///
/// Read off this binary's own `cfg`, which is the library's: the flag comes from `RUSTFLAGS`
/// alone, and those reach every crate a build compiles for its target. So a reuse leg built
/// without it says so on the line the register holds it to (D271).
fn decoder_lifetime() -> &'static str {
    if cfg!(pgdt_xz_seek_decoder_reuse) { "reused" } else { "per-block" }
}

/// What the decoded bytes were spent on, so the optimizer cannot decide the
/// decode was unobserved.
///
/// `acc` costs one add per call, not one per byte — see the module docs.
#[derive(Default)]
struct Sink {
    bytes: u64,
    calls: u64,
    acc: u64,
}

impl Sink {
    fn take(&mut self, buf: &[u8], n: usize) {
        let buf = black_box(buf);
        self.bytes += n as u64;
        self.calls += 1;
        self.acc = self.acc.wrapping_add(buf[0] as u64);
    }
}

/// The fill buffer a shape delivers into, allocated **before** the counting
/// window opens.
///
/// A zeroed 1 MiB `Vec` is staging by the module note above's own definition —
/// the window is the shape, and allocating a megabyte to deliver into is not
/// part of any shape here. It matters most for `read-range`, because comparing
/// worker counts takes a **difference** between a pair's two arms: a setup term that
/// differs between them reaches the numerator whole and is divided by a
/// block-count difference and nothing else, so an allocation whose cost depends
/// on what the allocator has to hand is the wrong thing to leave in there.
///
/// **No figure moved when it came out**, and that is the honest reading rather
/// than a disappointment: `calloc` of a megabyte is an `mmap`, the kernel zeroes
/// the mapping, and the user-space instruction count of it is nil. What the
/// hoist buys is that the boundary now falls where the module note says it
/// should, so a later change to how the buffer is obtained cannot reach a
/// figure.
///
/// **`read-at` is the exception and keeps its buffer inside the window.** It is
/// `--len` bytes rather than [`READ_BUF`] — the same in every arm of a
/// block-size comparison — and leaving it where it is keeps `read-at` the
/// untouched control beside `read-all`'s and `read-range`'s re-pointed windows.
fn fill_buffer(shape: Shape) -> Vec<u8> {
    match shape {
        Shape::ReadAll | Shape::ReadRange => vec![0u8; READ_BUF],
        Shape::ReadAt => Vec::new(),
    }
}

/// Every byte of the file, through `read_at`, in [`READ_BUF`] steps.
///
/// The buffer is the caller's, allocated before the gate — see [`fill_buffer`].
fn read_all<S: pgdt_xz_seek::CompressedSource>(
    reader: &mut Reader<S>,
    buf: &mut [u8],
    sink: &mut Sink,
) -> Result<(), String> {
    let mut offset = 0u64;
    loop {
        let n = reader.read_at(offset, buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(());
        }
        sink.take(buf, n);
        offset += n as u64;
    }
}

/// One positioned read, on a reader that has decoded nothing yet.
///
/// The cost being measured is the decode of the covering block from its start up
/// to `offset` — which is what a caller pays for a cold seek, and what the
/// block size decides.
fn read_at<S: pgdt_xz_seek::CompressedSource>(
    reader: &mut Reader<S>,
    offset: u64,
    len: usize,
    sink: &mut Sink,
) -> Result<(), String> {
    let mut buf = vec![0u8; len];
    let n = reader.read_at(offset, &mut buf).map_err(|e| e.to_string())?;
    if n == 0 {
        return Err(format!("read_at({offset}) returned nothing \u{2014} past EOF?"));
    }
    sink.take(&buf, n);
    Ok(())
}

/// The whole file through one [`pgdt_xz_seek::RangeRead`], at `cfg.workers` workers.
///
/// **The handle's whole life is inside the counting window** — built here,
/// drained here, and dropped here before the caller signals `perf` to stop — so
/// the threads, the channels, the slots and the join are all counted. Two runs
/// of this that differ in `--workers` alone are the pool's cost, so anything
/// left outside would be subtracted from both arms and from their difference.
///
/// The fill buffer is the caller's, [`READ_BUF`] and allocated before the gate
/// ([`fill_buffer`]), matching `read-all`: the two shapes deliver the same
/// 256 MiB into the same buffer size, and what differs is the path it came
/// down.
///
/// `&Reader`, not `&mut`, because a bulk read does not need the reader
/// exclusively — the handle takes its own clone of the source, which is what
/// lets a caller keep seeking while a range is open.
fn read_range<S>(
    reader: &Reader<S>,
    uncompressed: u64,
    cfg: &Config,
    buf: &mut [u8],
    sink: &mut Sink,
) -> Result<RangePlan, String>
where
    S: pgdt_xz_seek::CompressedSource + Clone + Send + 'static,
{
    let bulk = Bulk::new(cfg.workers, cfg.budget);
    let mut range = reader.read_range(0..uncompressed, bulk).map_err(|e| e.to_string())?;
    let plan = range.plan();
    loop {
        let n = range.read(buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        sink.take(buf, n);
    }
    // Explicit, because the drop is the join and the join is part of what the
    // window is counting. Letting it fall out of scope would put it after the
    // `disable` in the caller.
    drop(range);
    Ok(plan)
}

/// `perf`'s control fifos, or nothing.
///
/// Held open for the life of the process rather than reopened per command: the
/// open is a `mkfifo` rendezvous and doing it inside the window would put a
/// syscall pair into the count.
struct Gate {
    ctl: Option<(File, BufReader<File>)>,
}

impl Gate {
    /// Both fifos or neither. One of the two set alone is a mistake in the
    /// caller and is refused rather than silently running ungated, which is the
    /// failure that produces a figure about process startup.
    fn from_env() -> Result<Gate, String> {
        let ctl = std::env::var("XZ_SEEK_PERF_CTL_FIFO").ok().filter(|s| !s.is_empty());
        let ack = std::env::var("XZ_SEEK_PERF_ACK_FIFO").ok().filter(|s| !s.is_empty());
        match (ctl, ack) {
            (None, None) => Ok(Gate { ctl: None }),
            (Some(ctl), Some(ack)) => {
                let w =
                    OpenOptions::new().write(true).open(&ctl).map_err(|e| format!("{ctl}: {e}"))?;
                let r = File::open(&ack).map_err(|e| format!("{ack}: {e}"))?;
                Ok(Gate { ctl: Some((w, BufReader::new(r))) })
            }
            _ => Err(
                "XZ_SEEK_PERF_CTL_FIFO and XZ_SEEK_PERF_ACK_FIFO are set together or not at all"
                    .to_owned(),
            ),
        }
    }

    fn is_gated(&self) -> bool {
        self.ctl.is_some()
    }

    fn enable(&mut self) -> Result<(), String> {
        self.command("enable")
    }

    fn disable(&mut self) -> Result<(), String> {
        self.command("disable")
    }

    /// Write one command and block until `perf` acknowledges it.
    ///
    /// The read of `ack` is the point. `perf` arms the counters when it
    /// processes the command, not when the write lands, so a shape that started
    /// on the write would have its first milliseconds uncounted — on a short
    /// shape such as `read-at`, a large share of its window.
    fn command(&mut self, cmd: &str) -> Result<(), String> {
        let Some((w, r)) = self.ctl.as_mut() else {
            return Ok(());
        };
        writeln!(w, "{cmd}").map_err(|e| format!("writing {cmd}: {e}"))?;
        w.flush().map_err(|e| format!("writing {cmd}: {e}"))?;
        let mut line = String::new();
        r.read_line(&mut line).map_err(|e| format!("waiting for {cmd} ack: {e}"))?;
        // `perf` writes `ack\n\0` — five bytes, not four — so the NUL from the
        // previous acknowledgement is still in the buffer when the next line is
        // read and arrives as a prefix of it. Trimming it here rather than
        // reading a fixed width keeps this tolerant of the terminator moving.
        if line.trim_matches(|c: char| c.is_whitespace() || c == '\0') != "ack" {
            return Err(format!("{cmd}: perf answered {line:?}, not \"ack\""));
        }
        Ok(())
    }
}
