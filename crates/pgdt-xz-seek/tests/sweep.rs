//! The differential sweep, asserted clean.
//!
//! **This is the gate the harness's property is stated as.** `pgdt_xz_seek_harness::sweep`
//! runs it and returns a value; this asserts the value is clean, so every change
//! to reading behaviour is measured against `xz` before it lands, and the
//! harness's `sweep` binary prints the same value when a change has to say which
//! fixtures it was run over (its module doc is the command, which names the
//! backend features, since the harness resolves none).
//!
//! What is in the sweep, and why each part is there, is
//! [`pgdt_xz_seek_harness::sweep`]'s own documentation. What is asserted *here* is the
//! verdict plus the shape of the run — that it covered the corpus, that every
//! backend this build compiled was swept, that the smallest fixture really was
//! swept exhaustively, and that pairs were checked against the literal
//! `xz -dc | dd` pipeline — because a report that silently swept nothing would also be clean.
//!
//! **The backend assertion is "every compiled backend", not "two".** Which
//! backends a build carries is the *build's* choice — the unsafe-free
//! configuration carries one — so a count here would be false in one of the two
//! builds. What surfaces a build that quietly lost a backend is the report
//! naming the backends it covered, which is `docs/design/decisions.md`, "D271",
//! and is deliberately self-evidence rather than a check. The check
//! implementation it names is asserted to be this build's, as the backends are.

use pgdt_xz_seek_harness::sweep;

#[test]
fn the_differential_sweep_agrees_with_xz_over_the_whole_corpus() {
    let report = sweep::run().expect("the corpus builds");
    assert!(report.is_clean(), "\n{report}");

    assert_eq!(
        report.fixtures.len(),
        sweep::swept_fixtures().count(),
        "the report skipped a fixture"
    );

    let backends = pgdt_xz_seek_harness::compiled_backends();
    assert_eq!(
        report.backends, backends,
        "the run covered backends this build did not compile, or missed one"
    );
    assert!(!backends.is_empty(), "a build with no backend cannot compile");
    assert_eq!(
        report.checks,
        pgdt_xz_seek::check_implementation(),
        "the run names a check implementation this build did not compile"
    );
    for f in &report.fixtures {
        assert_eq!(
            f.backends, backends,
            "{}: swept under {:?}, not under every compiled backend",
            f.name, f.backends
        );
    }
    assert!(report.pairs() > 4_000, "{} pairs is not a sweep:\n{report}", report.pairs());

    let exhaustive: Vec<&sweep::FixtureReport> =
        report.fixtures.iter().filter(|f| f.exhaustive).collect();
    assert_eq!(exhaustive.len(), 1, "one fixture is swept exhaustively");
    let smallest = exhaustive[0];
    assert_eq!(smallest.name, sweep::EXHAUSTIVE_FIXTURE);
    assert!(
        smallest.pairs > 500_000,
        "{} pairs is not exhaustive over {}",
        smallest.pairs,
        smallest.name
    );

    for f in &report.fixtures {
        assert!(
            f.pipeline_pairs > 0,
            "{}: no pair went through `xz -dc | dd`, so the in-memory oracle is \
             pinned to nothing",
            f.name
        );
        assert!(!f.filters.is_empty(), "{}: no filter chain reported", f.name);
    }
}

/// The exhaustive set is every pair inside the file that can answer
/// differently, once, and nine past its end — which is a claim about arithmetic and is cheaper to check here than
/// to re-derive from the sweep's runtime.
#[test]
fn the_exhaustive_set_is_every_pair_that_can_answer_differently() {
    let pairs = sweep::exhaustive_pairs(4);
    // Offsets 0..=4 crossed with lengths 0..=(4 - offset) + 1, which is
    // 6 + 5 + 4 + 3 + 2 = 20, plus three past-the-end offsets at three lengths.
    assert_eq!(pairs.len(), 20 + 9);

    // Inside the file, every pair is there once and no length overruns twice.
    for offset in 0..=4u64 {
        for len in 0..=(5 - offset as usize) {
            assert_eq!(
                pairs.iter().filter(|p| **p == (offset, len)).count(),
                1,
                "({offset}, {len})"
            );
        }
        assert!(
            !pairs.contains(&(offset, 6 - offset as usize)),
            "a second overrunning length at offset {offset} asks the same question"
        );
    }
    assert!(
        pairs.iter().any(|&(o, _)| o > 4),
        "an offset past the end returns zero rather than an error, and is swept"
    );
}
