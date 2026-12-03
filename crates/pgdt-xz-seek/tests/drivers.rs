//! The driver axis: five fetch policies over one [`Walk`](pgdt_xz_seek::Walk).
//!
//! The walk is one parser, so driving the machine and comparing the result
//! against [`pgdt_xz_seek::walk()`] compares the machine with itself — it
//! passes on a machine whose request sequence is nonsense, as long as both
//! drivers ask for the same nonsense. Two things together make the sequence
//! itself the thing under test:
//!
//! * **five policies that agree.** Minimal, superset, whole-file, straddling and
//!   speculating answer the same machine out of wildly different bytes, and
//!   every one of them must produce the table `xz --list -vv --robot` is the
//!   oracle for. A policy that answered a request the walk should not have made
//!   would have to be wrong in the same direction as the other four.
//! * **a sequence derived from geometry, not from the machine.**
//!   `pgdt_xz_seek_harness::walklog::requests` computes the ranges a walk must ask for out of
//!   the finished table, and `pgdt_xz_seek_harness::drivers::attribute` fails unless the
//!   machine's emitted sequence is that derivation element for element. That is
//!   also where each request's *kind* comes from, the machine not saying.
//!
//! The corpus splits itself: every fixture whose walk succeeds is compared as a
//! table, and every fixture whose walk fails is compared as a failure. Neither
//! list is written out here — a second copy of `tests/walk.rs`'s would be a copy
//! to keep in step.

use std::fs::File;
use std::path::PathBuf;

use pgdt_xz_seek::{CompressedSource, Error, SeekTable};
use pgdt_xz_seek_harness::drivers::{
    self, Breakdown, Cost, Fetch, Minimal, Speculating, Straddling, Superset, Trace, WholeFile,
};

/// How far a superset driver overshoots at each end of every request. Odd and
/// not a multiple of anything the format uses, so the machine's offset into the
/// supplied bytes is never *accidentally* zero. It is deliberately zero for the
/// two requests that start at offset 0 — the magic, and the first stream's
/// header — where the growth is clamped to the file's start.
const OVERSHOOT: u64 = 37;

/// Streams to concatenate where a property needs more of them than a fixture
/// has. Two magnitudes, as `docs/design/decisions.md`, "D274" pins the read count
/// at.
const COPIES: [usize; 2] = [64, 256];

fn fixture(name: &str) -> PathBuf {
    pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds").join(name)
}

/// One policy's drive: what it built, what the machine asked it for, and what it
/// paid.
struct Run {
    name: &'static str,
    table: Result<SeekTable, Error>,
    trace: Trace,
    cost: Cost,
}

impl Run {
    /// Requests and misses by kind, which fails unless the machine's sequence is
    /// the one the table's geometry derives.
    fn breakdown(&self) -> Breakdown {
        let table = self.table.as_ref().expect("a walk that finished");
        drivers::attribute(table, &self.trace).unwrap_or_else(|e| panic!("{}: {e}", self.name))
    }
}

/// Drive all five policies over one source, in the order the axis reads.
fn every_policy<S: CompressedSource>(source: &S) -> Vec<Run> {
    let size = source.size().expect("the source answers its size");
    let mut runs = Vec::new();

    let mut push = |name, table, trace, cost| runs.push(Run { name, table, trace, cost });

    {
        let mut f = Minimal::new(source);
        let mut t = Trace::default();
        let table = drivers::drive(size, &mut f, &mut t);
        push("minimal", table, t, f.cost());
    }
    {
        let mut f = Superset::new(source, OVERSHOOT);
        let mut t = Trace::default();
        let table = drivers::drive(size, &mut f, &mut t);
        push("superset", table, t, f.cost());
    }
    {
        let mut f = WholeFile::new(source).expect("the file reads");
        let mut t = Trace::default();
        let table = drivers::drive(size, &mut f, &mut t);
        push("whole-file", table, t, f.cost());
    }
    {
        let mut f = Straddling::new(source, drivers::WINDOW);
        let mut t = Trace::default();
        let table = drivers::drive(size, &mut f, &mut t);
        push("straddling", table, t, f.cost());
    }
    {
        let mut f = Speculating::new(source, size, drivers::WINDOW, 0, 1);
        let mut t = Trace::default();
        let table = drivers::drive(size, &mut f, &mut t);
        push("speculating", table, t, f.cost());
    }
    runs
}

/// A named policy's run, for a property that is about one of them.
fn one<'r>(runs: &'r [Run], name: &str) -> &'r Run {
    runs.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no {name} driver"))
}

/// The substitution axis, over the whole corpus.
///
/// Every fixture, in both halves: where the shipped driver builds a table, all
/// five policies build the same one field for field; where it fails, all five
/// fail the same way at the same offset. A driver cannot mistake a damaged file
/// for a short one either, since the file's end is the machine's
/// (`docs/design/decisions.md`, "D219").
#[test]
fn every_policy_builds_the_shipped_driver_s_table_over_the_whole_corpus() {
    for f in pgdt_xz_seek_fixtures::FIXTURES {
        let path = fixture(f.name);
        let shipped = pgdt_xz_seek::walk(&File::open(&path).expect("the fixture opens"));
        let file = File::open(&path).expect("the fixture opens");
        let runs = every_policy(&file);
        assert_eq!(runs.len(), 5, "the axis is five policies");

        for run in &runs {
            match (&shipped, &run.table) {
                (Ok(want), Ok(got)) => assert_eq!(got, want, "{}: {}", f.name, run.name),
                (Err(want), Err(got)) => {
                    assert_eq!(format!("{got:?}"), format!("{want:?}"), "{}: {}", f.name, run.name)
                }
                (want, got) => panic!("{}: {}: {got:?} against {want:?}", f.name, run.name),
            }
            // The kinds are only meaningful because this resolves: the
            // machine's sequence is the one the table's geometry derives.
            if run.table.is_ok() {
                let by_kind = run.breakdown();
                assert_eq!(by_kind.requests(), run.trace.served.len(), "{}: {}", f.name, run.name);
                assert_eq!(by_kind.magic.requests, 1, "{}: {}", f.name, run.name);
            }
        }
    }
}

/// What each policy pays is its shape, and the shapes are not the same.
///
/// The axis would be satisfied by five policies that all did the same thing, so
/// this is what says they do not: two that cache nothing and miss on every
/// request, one that fetches once and hits on all of them, and the straddle,
/// whose cost is the file's stream count rather than its request count — the
/// only one of the three that reads the file's *shape*, where whole-file reads
/// only its length.
#[test]
fn each_policy_pays_what_its_shape_says() {
    for f in pgdt_xz_seek_fixtures::FIXTURES {
        let file = File::open(fixture(f.name)).expect("the fixture opens");
        let runs = every_policy(&file);
        let Some(table) = one(&runs, "straddling").table.as_ref().ok() else {
            continue;
        };
        let streams = table.stream_count();

        for run in &runs {
            let requests = run.trace.served.len();
            let hits = run.trace.hits();
            match run.name {
                // No cache at all: every request is a fetch.
                "minimal" | "superset" => {
                    assert_eq!(run.cost.fetches, requests, "{}: {}", f.name, run.name);
                    assert_eq!(hits, 0, "{}: {}", f.name, run.name);
                }
                // One fetch, before the walk starts.
                "whole-file" => {
                    assert_eq!(run.cost.fetches, 1, "{}", f.name);
                    assert_eq!(hits, requests, "{}", f.name);
                }
                // The magic, the file's tail, and one a stream.
                "straddling" => assert!(
                    run.cost.fetches <= streams + 2,
                    "{}: {} fetches for {streams} streams",
                    f.name,
                    run.cost.fetches
                ),
                _ => {}
            }
        }
        // The minimal policy is the only one that asks for exactly the bytes the
        // machine named, so it is the sequence's own weight.
        let minimal = one(&runs, "minimal");
        let asked: u64 = minimal.trace.served.iter().map(|s| s.len).sum();
        assert_eq!(minimal.cost.fetched_bytes, asked, "{}", f.name);
    }
}

/// The smallest single-stream fixture bigger than the window, concatenated.
///
/// The same input `tests/walk.rs` pins the read count over: concatenated streams
/// are a legal `.xz` file and the real multistream corpus file's own shape, and
/// each stream here is 28 KB, so no stream's header falls inside the window
/// fetched at its successor's tail.
fn concatenated(copies: usize) -> Vec<u8> {
    let one = std::fs::read(fixture("trailing-padding.xz")).expect("the fixture reads");
    one.repeat(copies)
}

/// Three stream sizes in rotation: a file whose stride does not exist.
fn concatenated_mixed(copies: usize) -> Vec<u8> {
    let parts = ["trailing-padding.xz", "reserved-check.xz", "check-none.xz"];
    let bytes: Vec<Vec<u8>> =
        parts.iter().map(|n| std::fs::read(fixture(n)).expect("the fixture reads")).collect();
    let mut out = Vec::new();
    for _ in 0..copies {
        for one in &bytes {
            out.extend_from_slice(one);
        }
    }
    out
}

/// The axis holds where a file has streams to spare, and the straddle's residual
/// miss is one a stream, in the request that opens a boundary.
///
/// The prediction is that a boundary's position is knowable only from the index
/// just read, so every boundary costs one fetch whatever the machine emits —
/// and that the straddle already reaches that floor, because the
/// window it fetches for a stream header ends where that request ends and so
/// carries the previous stream's padding, footer and index with it. The
/// breakdown either shows that or says the reasoning is wrong: the header kind
/// misses once a stream, the footer and index kinds never, and the two constant
/// misses are the file's magic and its tail.
#[test]
fn the_straddle_misses_once_a_stream_and_only_where_a_boundary_opens() {
    for copies in COPIES {
        let bytes = concatenated(copies);
        let source: &[u8] = &bytes;
        let runs = every_policy(&source);
        let want = one(&runs, "straddling").table.as_ref().expect("concatenated streams walk");
        assert_eq!(want.stream_count(), copies);
        for run in &runs {
            assert_eq!(
                run.table.as_ref().expect("every policy walks"),
                want,
                "{copies} streams: {}",
                run.name
            );
        }

        let straddle = one(&runs, "straddling");
        let by_kind = straddle.breakdown();
        assert_eq!(by_kind.header.misses, copies, "one a stream, in the header");
        assert_eq!(by_kind.footer.misses, 0, "a footer rides the window above it");
        assert_eq!(by_kind.index.misses, 0, "so does an index");
        assert_eq!(by_kind.magic.misses, 1, "the file's own magic");
        assert_eq!(by_kind.padding.misses, 1, "the file's tail, and nothing else");
        assert_eq!(by_kind.misses(), copies + 2);

        // The same count `tests/walk.rs` pins on the shipped driver, whose
        // `walk_reads()` subtracts the magic read and so states it as
        // `streams + 1`; here every fetch is counted. Reached by
        // a policy written outside the crate and therefore without the
        // lookahead hint `Request` keeps private: `docs/design/decisions.md`,
        // "D218".
        assert_eq!(straddle.cost.fetches, copies + 2);
        assert!(
            straddle.cost.fetched_bytes <= (drivers::WINDOW + 1024) * (copies as u64 + 2),
            "{} bytes for {copies} streams",
            straddle.cost.fetched_bytes
        );
    }
}

/// A stride that exists is guessed and confirmed by the stream's own magic.
///
/// `pgdt_xz_seek_harness::walklog::speculate`, having no bytes, counts a guess
/// confirmed where the table has a stream starting at it; this driver holds the
/// bytes it fetched and checks them. At a constant stride
/// every prediction lands on a real boundary with no slack at all, so the
/// header kind misses only the two streams it takes before a stride exists —
/// which is what says a speculating policy can serve this sequence through
/// `supply_at` alone, needing nothing from the machine about what it will want
/// next.
#[test]
fn a_stride_that_exists_is_confirmed_by_the_stream_s_own_magic() {
    let copies = 64;
    let bytes = concatenated(copies);
    let source: &[u8] = &bytes;
    let runs = every_policy(&source);
    let want = one(&runs, "straddling").table.as_ref().expect("it walks");

    let spec = one(&runs, "speculating");
    assert_eq!(spec.table.as_ref().expect("it walks"), want);
    assert_eq!(spec.cost.speculative, copies - 2, "one guess a stream");
    assert_eq!(spec.cost.verified, spec.cost.speculative, "a constant stride is guessed exactly");

    let by_kind = spec.breakdown();
    assert_eq!(by_kind.header.misses, 2, "the two headers before a stride exists");
    assert!(
        spec.trace.hit_fraction() > one(&runs, "straddling").trace.hit_fraction(),
        "speculation answers more of the sequence"
    );
}

/// A file with no stride: the guesses fail, the table does not.
///
/// The negative result the real multistream file carries, in the shape a fixture
/// can — three stream sizes in rotation, so the mean stride lands on no
/// boundary. What it pins is that a wrong guess costs a
/// fetch and nothing else: the machine cannot tell, and the table is the
/// shipped driver's.
#[test]
fn a_file_with_no_stride_pays_for_its_guesses_and_gets_the_same_table() {
    let bytes = concatenated_mixed(32);
    let source: &[u8] = &bytes;
    let runs = every_policy(&source);
    let want = one(&runs, "straddling").table.as_ref().expect("it walks");
    assert_eq!(want.stream_count(), 96);

    let spec = one(&runs, "speculating");
    assert_eq!(spec.table.as_ref().expect("it walks"), want);
    assert!(spec.cost.speculative > 0, "there are guesses to make");
    assert!(
        spec.cost.verified < spec.cost.speculative,
        "{} of {} guesses landed on a boundary",
        spec.cost.verified,
        spec.cost.speculative
    );
    assert!(
        spec.cost.fetched_bytes > one(&runs, "straddling").cost.fetched_bytes,
        "speculation is paid for in bytes"
    );
}
