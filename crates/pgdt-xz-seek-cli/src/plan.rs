//! The worker-count translation and the plan rendering: pure functions,
//! unit-testable without a process boundary, the same discipline `report.rs`
//! already keeps for the failure surface. `docs/design/decisions.md`, "D263".
//!
//! Three assertions stand in for a figure, and live here and in `cli.rs`:
//! that `resolve_workers` below and `Cli::resolved_budget`, which `main`
//! hands [`pgdt_xz_seek::Bulk::new`], pass the caller's two numbers through
//! unmodified, that the default budget clamps an automatic
//! thread count on a 128 MiB-block file
//! (`the_default_budget_clamps_a_many_core_request_on_a_128mib_block_file`),
//! and that a budget too small for one worker clamps and reports rather than
//! refusing — that last one needs a process boundary, so it is
//! `pgdt-xz-seek-cli/tests/plan.rs`'s.

/// `0` (the default) is every core this build can see; any other value
/// passes through to [`pgdt_xz_seek::Bulk::new`] exactly as typed, saturating
/// where `usize` is narrower than the `u64` typed.
///
/// The library takes a concrete count because the right one is a property of
/// the device it cannot see ([`pgdt_xz_seek::Bulk`]'s own docs); this is where that
/// translation happens, and nowhere else — `main.rs` calls this once and
/// nothing downstream sees the `0`.
pub fn resolve_workers(threads: u64) -> usize {
    // xz: XZ22 — `xz` 5.8 defaults to `-T0`, every core, decompression included.
    if threads == 0 {
        std::thread::available_parallelism().map_or(1, |n| n.get())
    } else {
        usize::try_from(threads).unwrap_or(usize::MAX)
    }
}

/// Render a [`pgdt_xz_seek::RangePlan`] for `--dry-run`: prose by default, one
/// `key=value` line under `--robot`. The robot line adds the block count and
/// always carries the requested worker count; the prose adds `-M` itself.
///
/// The `--robot` key for the dictionary ceiling is **`dictionary_ceiling`**,
/// named apart from `footprint` so a script summing the two fails loudly
/// (`docs/design/decisions.md`, "D263").
///
/// `memlimit` is `-M`, the CLI's own flag and not the plan's, and it is the one
/// number here that is computed rather than read off the plan. It is a
/// **ceiling on** the dictionary the footprint already charges, not an addition
/// to it: `RangePlan::footprint` carries a per-stream dictionary estimate that
/// can understate, where a block declaring more than `-M` is refused before any
/// backend object is built — so `-M` × `workers()` bounds the dictionary any
/// decode that actually runs will hold (`docs/design/decisions.md`, "D263").
pub fn render(plan: &pgdt_xz_seek::RangePlan, memlimit: u64, robot: bool) -> String {
    if robot { render_robot(plan, memlimit) } else { render_human(plan, memlimit) }
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1u64 << 20) as f64
}

/// The aggregate dictionary ceiling: `-M` times the workers the plan actually
/// runs, which bounds what those workers' decoders can hold — not a charge on
/// top of the footprint, which already carries a dictionary estimate.
///
/// The admitted count, not the requested count — a worker never holding a slot never
/// holds a dictionary either. Saturates rather than overflowing, so `-M max`
/// is `u64::MAX` here, as `--budget 0` is `--robot`'s `budget`.
fn dictionary_bytes(plan: &pgdt_xz_seek::RangePlan, memlimit: u64) -> u64 {
    memlimit.saturating_mul(plan.workers() as u64)
}

fn render_human(plan: &pgdt_xz_seek::RangePlan, memlimit: u64) -> String {
    // xz: XZ23 — a later block may declare a larger dictionary than its stream's
    // first, so the footprint can understate and `-M` stays in the sentence.
    let clamped = if plan.workers() != plan.requested_workers() {
        format!(" (of {} requested)", plan.requested_workers())
    } else {
        String::new()
    };
    let verdict = if plan.budget() == u64::MAX {
        "no budget set".to_string()
    } else if plan.fits() {
        format!("fits within the {:.1} MiB budget", mib(plan.budget()))
    } else {
        format!("which exceeds the {:.1} MiB budget you set", mib(plan.budget()))
    };
    let dictionary = dictionary_bytes(plan, memlimit);
    // `-M max` refuses no block, so nothing bounds the dictionary the footprint
    // charges, and the product below would only print where it saturated.
    let ceiling = if memlimit == u64::MAX {
        "-M max sets no ceiling on the dictionary that figure charges".to_string()
    } else {
        format!(
            "the dictionary that figure charges cannot exceed {} bytes ({:.1} MiB): -M ({:.1} \
             MiB) × {} worker(s)",
            dictionary,
            mib(dictionary),
            mib(memlimit),
            plan.workers(),
        )
    };
    format!(
        "{} worker(s){clamped}, {} bytes ({:.1} MiB), {verdict} — {ceiling}",
        plan.workers(),
        plan.footprint(),
        mib(plan.footprint()),
    )
}

fn render_robot(plan: &pgdt_xz_seek::RangePlan, memlimit: u64) -> String {
    format!(
        "workers={}\trequested_workers={}\tblocks={}\tbudget={}\tfootprint={}\tfits={}\t\
         dictionary_ceiling={}",
        plan.workers(),
        plan.requested_workers(),
        plan.blocks(),
        plan.budget(),
        plan.footprint(),
        plan.fits(),
        dictionary_bytes(plan, memlimit),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pgdt_xz_seek::{
        BlockEntry, Builder, Bulk, Check, CompressedSource, SeekTable, StreamEntry,
    };

    use super::*;
    use crate::cli::DEFAULT_BUDGET;
    use crate::size::{Magnitude, parse_magnitude};

    #[test]
    fn resolve_workers_passes_through_a_nonzero_count_unmodified() {
        assert_eq!(resolve_workers(1), 1);
        assert_eq!(resolve_workers(4), 4);
        assert_eq!(resolve_workers(1_000), 1_000);
    }

    #[test]
    fn resolve_workers_zero_is_every_core_this_build_can_see() {
        assert_eq!(resolve_workers(0), std::thread::available_parallelism().map_or(1, |n| n.get()));
    }

    /// A source that answers only [`CompressedSource::size`] —
    /// [`pgdt_xz_seek::Reader::plan_range`] reads the seek table alone and never
    /// the source, so a reader built over one can still be planned against.
    struct Sized(u64);

    impl CompressedSource for Sized {
        fn read_at(&self, offset: u64, _buf: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other(format!(
                "plan_range read the source at {offset}, which it must never do"
            )))
        }

        fn size(&self) -> std::io::Result<u64> {
            Ok(self.0)
        }
    }

    /// Hand-built the same way `pgdt_xz_seek::table::tests::table` is, but shaped
    /// like the recompressed koji file — 128 MiB blocks, ~6.7 MB compressed —
    /// rather than a formula: `pgdt-xz-seek`'s `src/plan.rs`'s own `KOJI_128`
    /// constant is where `WINDOW` comes from, so this is the real shape those
    /// numbers describe and not an artifact of a made-up compression ratio.
    fn koji_128_shaped_table(blocks: usize) -> SeekTable {
        const UNCOMPRESSED: u64 = 128 << 20;
        const WINDOW: u64 = 6_700_000;
        const STREAM_HEADER: u64 = 12;
        // Comfortably above the index-plus-footer room `SeekTable::validate`
        // requires beneath each block, and a multiple of four.
        const MARGIN: u64 = 4_096;

        let mut entries = Vec::new();
        let mut c = STREAM_HEADER;
        let mut u = 0u64;
        for _ in 0..blocks {
            entries.push(BlockEntry {
                compressed_offset: c,
                uncompressed_offset: u,
                unpadded_size: WINDOW,
                uncompressed_size: UNCOMPRESSED,
            });
            c += entries.last().unwrap().total_size();
            u += UNCOMPRESSED;
        }
        let file_size = c + MARGIN;
        SeekTable {
            compressed_file_size: file_size,
            streams: vec![StreamEntry {
                compressed_offset: 0,
                uncompressed_offset: 0,
                compressed_size: file_size,
                uncompressed_size: u,
                check: Check::Crc64,
                padding: 0,
                first_block: 0,
                block_count: blocks,
                // Both koji files declare an 8 MiB dictionary, and the plan
                // charges it as a term of its own footprint — so a shape
                // declaring none would price a file nothing writes.
                first_block_dict_size: Some(8 << 20),
            }],
            blocks: entries,
        }
    }

    fn default_budget_bytes() -> u64 {
        match parse_magnitude(DEFAULT_BUDGET).expect("DEFAULT_BUDGET parses") {
            Magnitude::Value(n) => n,
            Magnitude::Max => unreachable!("DEFAULT_BUDGET is a concrete size"),
        }
    }

    /// The second assertion: the default budget actually clamps the
    /// automatic thread count on a 128 MiB-block file. 64 requested workers
    /// and 16 blocks both exceed what 1400 MiB admits at this shape, so the
    /// number below is the budget's alone — not the block count's.
    #[test]
    fn the_default_budget_clamps_a_many_core_request_on_a_128mib_block_file() {
        let table = koji_128_shaped_table(16);
        let size = table.compressed_file_size;
        let total_uncompressed = table.streams[0].uncompressed_size;
        let reader = Builder::new()
            .open_with_table(Arc::new(Sized(size)), table)
            .expect("a table validate accepts is a table open_with_table accepts");

        let plan = reader.plan_range(0..total_uncompressed, Bulk::new(64, default_budget_bytes()));
        assert!(
            plan.workers() < 64,
            "the default budget should have clamped 64 requested workers, got {}",
            plan.workers()
        );
        // Pinned against the shape's own arithmetic, the same way
        // `pgdt-xz-seek`'s `src/plan.rs` `KOJI_128` tests pin theirs: unit = 128 MiB slot +
        // 6.7 MB window + an 8 MiB dictionary and the backend's own state
        // ≈ 142.4 MiB, and 1400 MiB admits 9 of those plus two spare windows
        // before the tenth would not fit.
        assert_eq!(plan.workers(), 9);
        assert!(plan.fits());
    }

    fn plan(workers: usize, budget: u64) -> pgdt_xz_seek::RangePlan {
        let table = koji_128_shaped_table(4);
        let size = table.compressed_file_size;
        let total_uncompressed = table.streams[0].uncompressed_size;
        let reader = Builder::new()
            .open_with_table(Arc::new(Sized(size)), table)
            .expect("a table validate accepts is a table open_with_table accepts");
        reader.plan_range(0..total_uncompressed, Bulk::new(workers, budget))
    }

    /// `-M`'s own default, `64MiB` — the memlimit used across this file's
    /// dictionary-rendering assertions.
    const MEMLIMIT: u64 = 64 << 20;

    #[test]
    fn human_rendering_names_the_clamp_and_the_verdict() {
        let clamped = plan(64, default_budget_bytes());
        let text = render_human(&clamped, MEMLIMIT);
        assert!(text.contains("of 64 requested"), "{text:?}");
        assert!(text.contains("fits within"), "{text:?}");

        let too_small = plan(1, 1);
        let text = render_human(&too_small, MEMLIMIT);
        assert!(text.contains("1 worker(s)"), "{text:?}");
        assert!(text.contains("exceeds"), "{text:?}");

        let unbounded = plan(1, u64::MAX);
        let text = render_human(&unbounded, MEMLIMIT);
        assert!(text.contains("no budget set"), "{text:?}");
    }

    /// The report itself, not the manual, says what `-M` × workers is now for:
    /// a ceiling on the dictionary the footprint already charges, never an
    /// addition to it. The words `cannot exceed` are what carry that, so they
    /// are asserted rather than left to a reader of the format string.
    #[test]
    fn human_rendering_names_the_dictionary_ceiling() {
        let p = plan(4, default_budget_bytes());
        let text = render_human(&p, MEMLIMIT);
        let expect_bytes = MEMLIMIT * p.workers() as u64;
        assert!(text.contains("dictionary"), "{text:?}");
        assert!(text.contains("cannot exceed"), "{text:?}");
        assert!(
            !text.contains("outside the budget"),
            "the dictionary is inside the footprint now: {text:?}"
        );
        assert!(
            text.contains(&expect_bytes.to_string()),
            "expected {expect_bytes} (= -M x {} workers) in {text:?}",
            p.workers()
        );
    }

    /// `-M max` bounds nothing, so the sentence says so rather than printing
    /// a product that saturated.
    #[test]
    fn human_rendering_under_no_memlimit_names_no_ceiling() {
        let p = plan(4, default_budget_bytes());
        let text = render_human(&p, u64::MAX);
        assert!(text.contains("-M max sets no ceiling"), "{text:?}");
        assert!(!text.contains("cannot exceed"), "{text:?}");
        assert!(!text.contains(&u64::MAX.to_string()), "{text:?}");
    }

    #[test]
    fn robot_rendering_carries_the_plan_s_numbers() {
        let p = plan(2, default_budget_bytes());
        let robot = render_robot(&p, MEMLIMIT);
        assert!(robot.contains(&format!("workers={}", p.workers())));
        assert!(robot.contains(&format!("requested_workers={}", p.requested_workers())));
        assert!(robot.contains(&format!("blocks={}", p.blocks())));
        assert!(robot.contains(&format!("budget={}", p.budget())));
        assert!(robot.contains(&format!("footprint={}", p.footprint())));
        assert!(robot.contains(&format!("fits={}", p.fits())));
    }

    /// The `--robot` key for the same arithmetic: `dictionary_ceiling` is `-M`
    /// × the admitted worker count, not the requested one.
    ///
    /// The absent `dictionary=` is asserted too: that key meant a total to add
    /// to `footprint`, and a script summing the two now double-counts, so the
    /// old spelling must be gone rather than kept as an alias.
    #[test]
    fn robot_rendering_carries_the_dictionary_ceiling_key() {
        let p = plan(4, default_budget_bytes());
        let robot = render_robot(&p, MEMLIMIT);
        let expect_bytes = MEMLIMIT * p.workers() as u64;
        assert!(robot.contains(&format!("dictionary_ceiling={expect_bytes}")), "{robot:?}");
        assert!(!robot.contains("\tdictionary="), "{robot:?}");
    }

    #[test]
    fn render_dispatches_on_the_robot_flag() {
        let p = plan(1, default_budget_bytes());
        assert_eq!(render(&p, MEMLIMIT, false), render_human(&p, MEMLIMIT));
        assert_eq!(render(&p, MEMLIMIT, true), render_robot(&p, MEMLIMIT));
    }
}
