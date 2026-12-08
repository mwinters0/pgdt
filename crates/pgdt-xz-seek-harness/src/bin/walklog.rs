//! Log the footer walk's logical request sequence, and run a prototype
//! speculating cache over it.
//!
//! ```sh
//! (cd scripts && uv run release.py build --package pgdt-xz-seek-harness --bin walklog \
//!     --features pgdt-xz-seek/default --target x86_64-unknown-linux-gnu)
//! (cd scripts && uv run release.py run -- /state/target/x86_64-unknown-linux-gnu/release/walklog)
//! mkdir -p runs/<dir>
//! python3 scripts/contained.py -- target/release-image/target/x86_64-unknown-linux-gnu/release/walklog \
//!     <the koji multistream sample> --log runs/<dir>/koji.requests   # CLAUDE.local.md names it
//! ```
//!
//! With no file named it runs over the generated fixture corpus plus two
//! many-stream files built in memory, in the image, whose tree holds the
//! corpus at the path the build compiled in. `--log <path>` writes every request out,
//! one to a line; without it only the summary is printed, since the real corpus
//! file's sequence is a hundred thousand lines.
//!
//! Nothing here decodes a byte, so the run says nothing about which backend the
//! build resolved: there is no behaviour here for a feature to change.
//!
//! # Why two of the inputs are concatenated in memory
//!
//! Every fixture is one to three streams, and a stride cannot be guessed from
//! fewer than two — by the time the second is known the file has run out. So
//! the corpus cannot exercise a speculating cache at all, and the shape that
//! can is a file of many streams, which `docs/design/decisions.md`, "D274"
//! already builds in memory rather than committing to the corpus: no oracle is
//! needed, because what is under test is a request sequence and not a table.
//!
//! One of the two has a constant stride and the other rotates through three
//! fixtures' stream sizes, which is the difference between a guess that can be
//! exact and one that can only be bracketed.
//!
//! # What the two tables say
//!
//! The first is the sequence itself — how many ranges the walk asks for, how
//! many bytes they come to, and what the straddling driver read on its behalf.
//! The second is the prototype cache, one row per `(depth, slack)` pair: what
//! share of the requests a range already fetched answered, what share of its
//! guesses landed on a stream start the table records, and what it paid in
//! fetches and bytes.
//!
//! A guess that misses is not a failure the walk sees — the cache falls back to
//! a reactive fetch and the walk cannot tell — so the two columns answer
//! different questions. `hit` is whether the sequence can be served
//! speculatively at all; `verified` is whether its guesses were right, read off
//! the table rather than out of bytes, so it bounds what a cache checking bytes
//! would confirm.

#![forbid(unsafe_code)]

use std::fmt::Write as _;
use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use pgdt_xz_seek::{CompressedSource, SeekTable};
use pgdt_xz_seek_harness::walklog::{self, Kind, Policy, Recording, Request};

/// The depths and slacks the prototype is run at.
///
/// Depth is how many streams ahead of the last confirmed anchor it guesses, and
/// a deeper guess compounds the stride estimate's error. Slack is what buys the
/// guess room to be wrong, and the two trade against each other in bytes.
///
/// **Depth zero is the baseline and is why the table is readable**: it guesses
/// nothing and fetches only what a request forces, in the straddling driver's
/// fetch shape though it holds four windows to the driver's one, and every row
/// below it is speculation measured against doing none.
const DEPTHS: &[usize] = &[0, 1, 2, 4, 8];
const SLACKS: &[u64] = &[0, 4 << 10, 64 << 10, 256 << 10];

/// The two in-memory inputs: `(name, fixtures to concatenate, copies of each)`.
const CONCATENATED: &[(&str, &[&str], usize)] = &[
    ("concat-uniform", &["trailing-padding.xz"], 256),
    ("concat-mixed", &["trailing-padding.xz", "reserved-check.xz", "check-none.xz"], 85),
];

fn main() -> std::process::ExitCode {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut log: Option<PathBuf> = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--log" {
            match args.next() {
                Some(path) => log = Some(PathBuf::from(path)),
                None => {
                    eprintln!("--log wants a path");
                    return std::process::ExitCode::FAILURE;
                }
            }
        } else {
            files.push(PathBuf::from(arg));
        }
    }

    let corpus = files.is_empty();
    if corpus {
        let dir = match pgdt_xz_seek_fixtures::ensure_corpus() {
            Ok(dir) => dir,
            Err(e) => {
                eprintln!("the corpus: {e}");
                return std::process::ExitCode::FAILURE;
            }
        };
        files = pgdt_xz_seek_fixtures::FIXTURES.iter().map(|f| dir.join(f.name)).collect();
    }

    let mut walked = Vec::new();
    for path in &files {
        let seen = File::open(path).map_err(|e| e.to_string()).and_then(|f| observe(name(path), f));
        match seen {
            Ok(seen) => walked.push(seen),
            // A damaged fixture has no sequence to log: the walk stops where
            // the damage is, which is what its own differential asserts.
            Err(why) => eprintln!("{}: {why}", name(path)),
        }
    }
    if corpus {
        for (name, parts, copies) in CONCATENATED {
            match concatenate(parts, *copies).and_then(|b| observe((*name).to_owned(), &b[..])) {
                Ok(seen) => walked.push(seen),
                Err(why) => eprintln!("{name}: {why}"),
            }
        }
    }
    if walked.is_empty() {
        eprintln!("nothing walked");
        return std::process::ExitCode::FAILURE;
    }

    if let Some(path) = &log {
        if let Err(e) = write_log(path, &walked) {
            eprintln!("{}: {e}", path.display());
            return std::process::ExitCode::FAILURE;
        }
        eprintln!(
            "{} requests written to {}",
            walked.iter().map(|s| s.requests.len()).sum::<usize>(),
            path.display()
        );
    }

    print!("{}", report(&walked));
    std::process::ExitCode::SUCCESS
}

/// One file's walk: the table, the sequence derived from it, and what the
/// straddling driver read to answer it.
struct Seen {
    name: String,
    table: SeekTable,
    requests: Vec<Request>,
    reads: usize,
    read_bytes: u64,
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// Walk `source`, derive its request sequence, and check the derivation against
/// the reads the walk made.
fn observe<S: CompressedSource>(name: String, source: S) -> Result<Seen, String> {
    let recording = Recording::new(source);
    let table = pgdt_xz_seek::walk(&recording).map_err(|e| e.to_string())?;
    let requests = walklog::requests(&table);
    let reads = recording.into_reads();
    walklog::verify(&table, &requests, &reads)?;
    Ok(Seen {
        name,
        read_bytes: reads.iter().map(|c| c.bytes.len() as u64).sum(),
        reads: reads.len(),
        table,
        requests,
    })
}

/// `copies` of each named fixture, interleaved. Concatenated streams are a
/// legal `.xz` file and are the real multistream corpus file's own shape.
fn concatenate(parts: &[&str], copies: usize) -> Result<Vec<u8>, String> {
    let dir = pgdt_xz_seek_fixtures::ensure_corpus().map_err(|e| e.to_string())?;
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

fn write_log(path: &Path, walked: &[Seen]) -> std::io::Result<()> {
    let mut out = std::io::BufWriter::new(File::create(path)?);
    for seen in walked {
        for (n, r) in seen.requests.iter().enumerate() {
            writeln!(out, "{} {n} {} {} {}", seen.name, r.kind.name(), r.start, r.len)?;
        }
    }
    out.flush()
}

fn report(walked: &[Seen]) -> String {
    let mut out = String::new();
    out.push_str("The walk's logical request sequence\n\n");
    out.push_str(
        "file                             size   streams   blocks  requests  req bytes  \
         reads  read bytes\n",
    );
    for seen in walked {
        let asked: u64 = seen.requests.iter().map(|r| r.len).sum();
        let _ = writeln!(
            out,
            "{:<28} {:>9} {:>9} {:>8} {:>9} {:>10} {:>6} {:>11}",
            seen.name,
            seen.table.compressed_file_size,
            seen.table.stream_count(),
            seen.table.block_count(),
            seen.requests.len(),
            asked,
            seen.reads,
            seen.read_bytes,
        );
    }

    out.push_str("\nThe prototype speculating cache\n");
    for seen in walked {
        let by = |k: Kind| seen.requests.iter().filter(|r| r.kind == k).count();
        let _ = write!(
            out,
            "\n{}: {} magic, {} padding, {} footer, {} index, {} header\n",
            seen.name,
            by(Kind::Magic),
            by(Kind::Padding),
            by(Kind::Footer),
            by(Kind::Index),
            by(Kind::Header),
        );

        let rows: Vec<(usize, u64, walklog::Outcome)> = DEPTHS
            .iter()
            .flat_map(|&depth| SLACKS.iter().map(move |&slack| (depth, slack)))
            .map(|(depth, slack)| {
                let policy = Policy { window: walklog::WINDOW, lookahead: 1024, slack, depth };
                (depth, slack, walklog::speculate(&seen.table, &seen.requests, policy))
            })
            .collect();

        if rows.iter().all(|(_, _, o)| o.speculative == 0) {
            let reactive = rows[0].2;
            let _ = writeln!(
                out,
                "  no guess to make: the second stream header is already the last, \
                 so nothing is predicted.\n  \
                 {} fetches, {} bytes, {:.1}% of requests answered by the straddle alone",
                reactive.fetches,
                reactive.fetched_bytes,
                100.0 * reactive.hit_fraction(),
            );
            continue;
        }

        out.push_str("  depth      slack   fetches   spec   verified      hit       bytes\n");
        for (depth, slack, o) in rows {
            let _ = writeln!(
                out,
                "  {:>5} {:>10} {:>9} {:>6} {:>10.1}% {:>7.1}% {:>11}",
                depth,
                slack,
                o.fetches,
                o.speculative,
                100.0 * o.verified_fraction(),
                100.0 * o.hit_fraction(),
                o.fetched_bytes,
            );
        }
    }
    out
}
