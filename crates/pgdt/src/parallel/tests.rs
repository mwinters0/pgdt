use super::*;
use std::path::PathBuf;
use std::sync::Arc;

use pgdt_io::{MemoryLimit, SCAN_CHUNK_DEFAULT_SIZE_BYTES as CHUNK};

/// A source recommending whatever it is built with, so that
/// [`ParallelArgs::resolve`]'s two halves — ask the source, or honour the
/// flag — can be told apart without a real file of either shape. Its read and its
/// extent answer nothing; `resolve` touches no byte.
struct Recommends {
    jobs: pgdt_io::Recommendation,
    memory: Option<pgdt_io::WorkerMemory>,
}

impl Recommends {
    /// A source that recommends a worker count and no cost of its own, which
    /// asks for no budget — not a plain file's shape, which charges a chunk a
    /// reader (`LocalFileSource::default_worker_memory`).
    fn jobs(jobs: usize) -> Self {
        Self { jobs: pgdt_io::Recommendation::Workers(jobs), memory: None }
    }

    /// A source that recommends both, which is what a compressed one does:
    /// a count, and what **one** of those workers holds.
    fn reader(jobs: usize, per_worker: u64) -> Self {
        let jobs = pgdt_io::Recommendation::Workers(jobs);
        Self { jobs, memory: Some(pgdt_io::WorkerMemory::per_worker(per_worker)) }
    }

    /// A plain file's shape: a ceiling, and the chunk each reader holds.
    fn ceiling(jobs: usize, per_worker: u64) -> Self {
        let jobs = pgdt_io::Recommendation::Ceiling(jobs);
        Self { jobs, memory: Some(pgdt_io::WorkerMemory::per_worker(per_worker)) }
    }

    /// A parcel-path source's shape: a per-worker charge, and the
    /// retention list the pool shares over a `depth`-slot pool.
    fn block_reader(jobs: usize, per_worker: u64, pallet: u64, depth: usize) -> Self {
        Self {
            jobs: pgdt_io::Recommendation::Workers(jobs),
            memory: Some(pgdt_io::WorkerMemory::per_worker(per_worker).pooling(pallet, depth)),
        }
    }
}

impl ByteRangeSource for Recommends {
    fn read_range(
        &self,
        _offset: u64,
        _len: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>,
    > {
        Box::pin(async { Ok(bytes::Bytes::new()) })
    }
    fn extent(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<pgdt_io::Extent>> + Send + '_>,
    > {
        Box::pin(async { Ok(pgdt_io::Extent::Exact(0)) })
    }
    fn default_workers(&self, _work: RowWork) -> pgdt_io::Recommendation {
        self.jobs
    }
    fn default_worker_memory(
        &self,
        _chunk: usize,
        _work: pgdt_io::RowWork,
    ) -> Option<pgdt_io::WorkerMemory> {
        self.memory
    }
}

/// A limit discovery found, `bytes` stated by `file`.
fn limit(bytes: u64, file: &str) -> Allowance {
    Allowance::Limit(MemoryLimit { bytes, read_from: PathBuf::from(file) })
}

// What discovery finds on each of `pgdt_io`'s committed runtime roots
// (`crates/pgdt-io/tests/data/runtime/README.md`), whose reading is that
// crate's test: environments no one machine is, so a resolution can be
// pinned against each.

/// cgroup v2, a 1 GiB `memory.max` at the leaf.
fn v2_limit() -> Allowance {
    limit(1 << 30, "/sys/fs/cgroup/pgdt/memory.max")
}

/// cgroup v1, a 512 MiB `memory.limit_in_bytes`.
fn v1_limit() -> Allowance {
    limit(512 << 20, "/sys/fs/cgroup/memory/svc/memory.limit_in_bytes")
}

/// No limit, and ~19 GiB of `MemAvailable`: the roomy unlimited host.
fn no_limit() -> Allowance {
    Allowance::HalfAvailable(20002184 * 1024 / 2)
}

/// No limit, and 512 MiB of `MemAvailable`, where the `RT8` half-cap binds.
fn cramped() -> Allowance {
    Allowance::HalfAvailable(256 << 20)
}

/// A 256 MiB allocation, which the reserve leaves nothing of.
fn below_reserve() -> Allowance {
    limit(256 << 20, "/sys/fs/cgroup/pgdt/memory.max")
}

/// What `pgdt_io` keeps back from an allowance before a reader is counted —
/// its reserve, which `--memory`'s help names — read off the resolution
/// rather than restated: one reader costing more than any allowance is
/// budgeted the whole of what the reserve leaves.
fn reserve() -> u64 {
    let allowance = 1u64 << 40;
    let whole = Some(pgdt_io::WorkerMemory::per_worker(u64::MAX));
    let request = ArrangementRequest::recommended(1, whole);
    let left = Arrangement::resolve(&Allowance::Stated(allowance), request).unwrap().parallelism();
    allowance - left.budget_bytes()
}

/// One reader's charge in the flat shape, a plain file's; the parcel-path
/// one's is `BLOCK_READER` beside its pallet.
const READER: u64 = 58 << 20;

/// **A discovered limit is what a flagless run resolves inside, on both
/// cgroup versions** — the v1 arm being the one no machine here can
/// produce (`RT4`, `RT6`), reached through `mountinfo`. The pair is
/// consistent in both: the count is what the allowance affords under the
/// margin and the budget is what that many readers spend, never the cap
/// (`docs/design/roadmap.md`, "A default runs as fast as the allocation
/// permits").
#[test]
fn a_flagless_run_resolves_inside_a_discovered_limit_on_either_cgroup_version() {
    let flagless = ParallelArgs { jobs: None, memory: None };

    // v2, a 1 GiB `memory.max`: 640 MiB after the reserve, and 563.2 MiB
    // once the margin is left as well — nine readers of 58 MiB.
    let v2 = flagless.resolve_under(v2_limit(), &Recommends::reader(24, READER)).unwrap();
    assert_eq!(v2.parallelism().jobs(), 9);
    assert_eq!(v2.parallelism().memory_bytes(), Some(9 * READER));

    // v1, a 512 MiB `memory.limit_in_bytes`: 128 MiB after the reserve,
    // and the margin is inert below the 640 MiB crossover — it allows
    // 153.6, which is more than the cap — so the cap is what two readers
    // of 58 MiB are fitted inside.
    let v1 = flagless.resolve_under(v1_limit(), &Recommends::reader(24, READER)).unwrap();
    assert_eq!(v1.parallelism().jobs(), 2);
    assert_eq!(v1.parallelism().memory_bytes(), Some(2 * READER));

    // A source recommending no cost is left where it was, capped by the
    // same limit.
    let plain = flagless.resolve_under(v2_limit(), &Recommends::jobs(1)).unwrap();
    assert!(plain.parallelism().is_serial());
    assert_eq!(plain.parallelism().memory_bytes(), Some(pgdt_io::DEFAULT_MEMORY_BUDGET));
}

/// **A shared pool lowers the recommended count at every allocation.** A
/// parcel-path source's pool retains a pallet for every slot but the one
/// a reader is filling — `POOL_DEPTH - 1` below four readers and
/// `jobs - 1` above — so the allowance buys fewer than a division by the
/// per-reader charge would say. Pinned at both ends: billing no pool would
/// bind nowhere, billing two pallets a reader would over-bill.
#[test]
fn a_shared_pool_lowers_a_recommended_count_at_every_allocation() {
    let flagless = ParallelArgs { jobs: None, memory: None };
    const PALLET: u64 = 24 << 20;
    // What one reader of a 24 MiB-block dump holds: the block it is
    // decoding and then retains, the chunk buffer a straddling read is
    // assembled into, and the decoder.
    const BLOCK_READER: u64 = 34 << 20;
    let source = || Recommends::block_reader(24, BLOCK_READER, PALLET, 4);

    // v1, a 512 MiB limit: 128 MiB after the reserve, which a division by
    // the per-reader charge calls three readers. The three pallets the pool
    // retains beside a single reader leave too little for a second, so one
    // is the honest answer.
    let tight = flagless.resolve_under(v1_limit(), &source()).unwrap();
    assert_eq!(tight.parallelism().jobs(), 1);
    assert_eq!(tight.parallelism().memory_bytes(), Some(BLOCK_READER + 3 * PALLET));

    // v2, a 1 GiB limit, once the reserve and the margin are both left. A
    // division says sixteen readers; the pool slot each of them past the
    // first also takes is what makes it ten.
    let roomy = flagless.resolve_under(v2_limit(), &source()).unwrap();
    assert_eq!(roomy.parallelism().jobs(), 10);
    assert_eq!(roomy.parallelism().memory_bytes(), Some(10 * BLOCK_READER + 9 * PALLET));
}

/// **No limit found leaves the source's recommendation standing**, capped
/// only by half of `MemAvailable` (`RT8`) — a `min` against the fallback
/// constant would make a flagless compressed scan serial on the machine
/// most likely to run it.
#[test]
fn no_limit_found_takes_the_sources_own_answer_under_the_memavailable_cap() {
    let flagless = ParallelArgs { jobs: None, memory: None };

    // Enough available that half of it does not bind, so all twenty-four
    // readers stand.
    let roomy = flagless.resolve_under(no_limit(), &Recommends::reader(24, READER)).unwrap();
    assert_eq!(roomy.parallelism().jobs(), 24);
    assert_eq!(roomy.parallelism().memory_bytes(), Some(24 * READER));

    // Less available on the same unlimited arrangement: half of it is
    // four readers — the count coming down with the budget rather than
    // being printed beside one it cannot spend.
    let cramped = flagless.resolve_under(cramped(), &Recommends::reader(24, READER)).unwrap();
    assert_eq!(cramped.parallelism().jobs(), 4);
    assert_eq!(cramped.parallelism().memory_bytes(), Some(4 * READER));

    // And a source recommending nothing on an unlimited host is the one
    // arrangement that states no budget at all, the library's default.
    let plain = flagless.resolve_under(no_limit(), &Recommends::jobs(1)).unwrap();
    assert_eq!(plain.parallelism(), Parallelism::default());

    // With `MemAvailable` unreadable too, the library's default caps the
    // charge (`docs/design/decisions.md`, "D11").
    let blind =
        flagless.resolve_under(Allowance::NoneFound, &Recommends::reader(24, READER)).unwrap();
    assert_eq!(blind.parallelism(), Parallelism::workers(1, READER));
    let wide =
        flagless.resolve_under(Allowance::NoneFound, &Recommends::reader(24, 16 << 20)).unwrap();
    assert_eq!(wide.parallelism(), Parallelism::workers(4, 64 << 20));
}

/// **An allocation at or under the reserve resolves to a budget of zero,
/// a resolved value rather than an error.** Zero produces one reader on
/// the streaming path, and the `PlanNote` beside it tells the user their
/// allocation bound the scan (`crates/pgdt-query/tests/partitioned_replay.rs`,
/// `a_budget_below_one_readers_worth_says_the_allocation_bound_it`).
#[test]
fn an_allocation_under_the_reserve_resolves_to_one_reader_and_no_bytes() {
    let root = below_reserve();
    let flagless = ParallelArgs { jobs: None, memory: None };

    for source in [Recommends::reader(24, READER), Recommends::jobs(1)] {
        let resolved = flagless.resolve_under(root.clone(), &source).unwrap();
        assert_eq!(resolved.parallelism().memory_bytes(), Some(0));
        assert_eq!(resolved.parallelism().jobs(), 1, "the floor is on the count");
    }

    // A stated allowance still wins outright here: it *replaces* the
    // allocation discovery found rather than being capped by it. It pays
    // the same reserve and the same margin, whose ceiling binds below the
    // 400 MiB past the reserve, and the count beside it is nobody's statement and is cut to
    // what those bytes afford.
    let stated = ParallelArgs { jobs: None, memory: Some(reserve() + (400 << 20)) };
    let resolved = stated.resolve_under(root.clone(), &Recommends::reader(24, READER)).unwrap();
    assert_eq!(resolved.parallelism().jobs(), 6);
    assert_eq!(resolved.parallelism().memory_bytes(), Some(6 * READER));
}

/// **A budget below one reader's whole charge is said, with where the budget
/// came from**, as a query's replay says it; a budget holding one reader, or
/// a source recommending no charge, says nothing.
#[test]
fn a_budget_below_one_reader_is_said_with_its_origin() {
    let flagless = ParallelArgs { jobs: None, memory: None };
    let below = flagless.resolve_under(below_reserve(), &Recommends::reader(24, READER)).unwrap();
    let line = below.below_one_reader().expect("a budget of nothing is below one reader");
    assert!(
        line.starts_with(&format!(
            "a memory budget of 0 byte(s) is less than the {READER} byte(s) one reader"
        )),
        "{line}"
    );
    assert!(line.ends_with(&below.plan_note_origin()), "where the budget came from: {line}");

    let roomy = flagless.resolve_under(no_limit(), &Recommends::reader(24, READER)).unwrap();
    assert_eq!(roomy.below_one_reader(), None, "one reader fits");
    let uncharged = flagless.resolve_under(below_reserve(), &Recommends::jobs(1)).unwrap();
    assert_eq!(uncharged.below_one_reader(), None, "no charge recommended, none to fall below");
}

/// **A recommended count answers to the allowance however it arrived**,
/// the rule being scoped to the absence of `--jobs`
/// (`docs/design/roadmap.md`, "A default runs as fast as the allocation
/// permits").
///
/// **The bytes move too, and that is what `--memory` changed**: the
/// allowance is carved, so neither number the run reports is the one that
/// was typed (`docs/design/decisions.md`, "D83").
#[test]
fn a_stated_allowance_lowers_a_recommended_count_and_is_carved_not_kept() {
    let root = no_limit();
    let source = Recommends::reader(24, READER);
    // An allowance leaving 32 MiB after the reserve — and 32 MiB affords
    // no whole reader at all, which is the floor: one.
    let allowance = reserve() + (32 << 20);

    let tight = ParallelArgs { jobs: None, memory: Some(allowance) };
    let resolved = tight.resolve_under(root.clone(), &source).unwrap();
    assert_eq!(resolved.parallelism().jobs(), 1);
    assert_eq!(resolved.parallelism().memory_bytes(), Some(32 << 20));
    assert_eq!(
        resolved.jobs_display(),
        "1 (recommended by the source; lowered from 24 by the stated allowance)",
        "the clause names the flag to raise, not a cgroup nobody set"
    );
    assert_eq!(
        resolved.budget_display(),
        format!("{} (stated: --memory allows {allowance} resident byte(s))", 32u64 << 20),
        "the line carries both numbers, the typed one no longer being the budget"
    );

    // Room for more than the source asked for leaves the recommendation
    // standing, and the line says nothing about a lowering.
    let roomy = ParallelArgs { jobs: None, memory: Some(64 << 30) };
    let resolved = roomy.resolve_under(root.clone(), &source).unwrap();
    assert_eq!(resolved.parallelism().jobs(), 24);
    assert_eq!(resolved.jobs_display(), "24 (recommended by the source)");

    // A stated count is still printed as typed and never lowered, with
    // the same budget beside it — the asymmetry this arm preserves.
    let both = ParallelArgs { jobs: Some(24), memory: Some(allowance) };
    let resolved = both.resolve_under(root.clone(), &source).unwrap();
    assert_eq!(resolved.parallelism().jobs(), 24);
    assert_eq!(resolved.jobs_display(), "24 (stated)");
    assert_eq!(resolved.parallelism().memory_bytes(), Some(32 << 20));

    // A source recommending no per-worker cost has nothing to divide by,
    // and is left on the library's constant under the cap — exactly what a
    // discovered limit leaves it.
    let plain = tight.resolve_under(root.clone(), &Recommends::jobs(1)).unwrap();
    assert_eq!(plain.parallelism().jobs(), 1);
    assert_eq!(plain.parallelism().memory_bytes(), Some(32 << 20));
}

/// **The statistics a cache hands the scan are carved around, not after**
/// (`docs/design/decisions.md`, "D85"): billed as held against the
/// margin's ceiling, they lower a recommended count first, and where the
/// count cannot fall — a source recommending no cost — the budget, so the
/// statistics allowance still covers what the cache holds. A discovered
/// limit and the same number stated carve them alike.
#[test]
fn a_cache_s_statistics_lower_the_count_and_then_the_budget() {
    let reader = Recommends::reader(24, READER);
    let limited = v2_limit();
    let flagless = ParallelArgs { jobs: None, memory: None };
    assert_eq!(
        flagless
            .found(limited.clone())
            .resolve(&reader, CHUNK, pgdt_io::RowWork::Recorded, 0)
            .unwrap()
            .parallelism()
            .jobs(),
        9
    );
    // Two readers' worth held: the 563.2 MiB ceiling less 116 MiB affords
    // seven, and the room seven leave absorbs the holding whole.
    let holding = flagless
        .found(limited.clone())
        .resolve(&reader, CHUNK, pgdt_io::RowWork::Recorded, 2 * READER)
        .unwrap();
    assert_eq!(holding.parallelism().jobs(), 7);
    assert_eq!(holding.parallelism().memory_bytes(), Some(7 * READER));

    let allowance = 1u64 << 30;
    let unlimited = no_limit();
    let stated = ParallelArgs { jobs: None, memory: Some(allowance) };
    assert_eq!(
        stated
            .found(unlimited.clone())
            .resolve(&reader, CHUNK, pgdt_io::RowWork::Recorded, 2 * READER)
            .unwrap()
            .parallelism(),
        holding.parallelism(),
        "the same number stated is the same carving"
    );

    // A source recommending no per-reader cost keeps its count, so what the
    // room beside its budget cannot absorb comes off the budget, and the
    // statistics allowance is then exactly what the cache holds.
    let plain = Recommends::jobs(1);
    let budget = pgdt_io::DEFAULT_MEMORY_BUDGET;
    let room = stated
        .found(unlimited.clone())
        .resolve(&plain, CHUNK, pgdt_io::RowWork::Recorded, 0)
        .unwrap()
        .statistics_allowance()
        .unwrap();
    let absorbed = stated
        .found(unlimited.clone())
        .resolve(&plain, CHUNK, pgdt_io::RowWork::Recorded, room)
        .unwrap();
    assert_eq!(absorbed.parallelism().memory_bytes(), Some(budget));
    let short = 16 << 20;
    let squeezed = stated
        .found(unlimited.clone())
        .resolve(&plain, CHUNK, pgdt_io::RowWork::Recorded, room + short)
        .unwrap();
    assert_eq!(squeezed.parallelism().memory_bytes(), Some(budget - short));
    assert_eq!(squeezed.statistics_allowance(), Some(room + short));
}

/// **Each of `query`'s passes is carved around what it holds**: the mapping
/// pass around the cache's statistics and the replay around the settled
/// table's, each exactly as a pass holding that much is carved — the same
/// holding lowering either's count, under a discovered limit and a stated
/// one alike, and a pass holding none carved as one with nothing held.
#[test]
fn a_query_s_passes_are_each_carved_around_what_they_hold() {
    let reader = Recommends::reader(24, READER);
    let flagless = ParallelArgs { jobs: None, memory: None };
    let limited = v2_limit();
    let stated = ParallelArgs { jobs: None, memory: Some(1 << 30) };
    let unlimited = no_limit();
    for discovered in [flagless.found(limited.clone()), stated.found(unlimited.clone())] {
        let holding =
            discovered.resolve_pass(&reader, CHUNK, 2 * READER).unwrap().resolved.parallelism();
        assert_eq!(
            holding,
            discovered
                .resolve(&reader, CHUNK, pgdt_io::RowWork::Recorded, 2 * READER)
                .unwrap()
                .parallelism()
        );
        assert_eq!(holding.jobs(), 7);
        let bare = discovered.resolve_pass(&reader, CHUNK, 0).unwrap().resolved.parallelism();
        assert_eq!(
            bare,
            discovered
                .resolve(&reader, CHUNK, pgdt_io::RowWork::Recorded, 0)
                .unwrap()
                .parallelism()
        );
        assert_eq!(bare.jobs(), 9);
    }
    // A stated count is never lowered, so only its budget can differ.
    let typed = ParallelArgs { jobs: Some(9), memory: None }.found(limited);
    assert_eq!(
        typed.resolve_pass(&reader, CHUNK, 2 * READER).unwrap().resolved.parallelism().jobs(),
        9
    );
}

/// What `emit` says, in the format `pgdt` installs.
fn rendered(emit: impl FnOnce()) -> String {
    #[derive(Clone, Default)]
    struct Captured(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .with_target(false)
        .without_time()
        .finish();
    tracing::subscriber::with_default(subscriber, emit);
    String::from_utf8(captured.0.lock().unwrap().clone()).unwrap()
}

/// **What a mapping pass's line reads as**: `held_bytes` wherever the cache
/// holds statistics, whether or not they cut the count, and no span at all
/// where it holds none. The binary's own test
/// (`a_query_s_passes_say_what_they_were_carved_around`) reaches this through
/// the real `await` on a plain source, whose count the statistics there do
/// not cut; the cut count
/// is reached here, under a runtime root's limit.
#[test]
fn the_mapping_span_carries_the_holding() {
    let reader = Recommends::reader(24, READER);
    let limited = v2_limit();
    let held = 2 * READER;
    let flagless = ParallelArgs { jobs: None, memory: None }.found(limited.clone());
    let typed = ParallelArgs { jobs: Some(9), memory: None }.found(limited);
    for discovered in [&flagless, &typed] {
        let pass = discovered.resolve_pass(&reader, CHUNK, held).unwrap();
        let line =
            rendered(|| pass.mapping_span().in_scope(|| tracing::info!(jobs = 7, "scan started")));
        assert!(line.contains(&format!("mapping{{held_bytes={held}}}: scan started")), "{line}");
    }
    let pass = flagless.resolve_pass(&reader, CHUNK, 0).unwrap();
    let none =
        rendered(|| pass.mapping_span().in_scope(|| tracing::info!(jobs = 7, "scan started")));
    assert!(!none.contains("mapping"), "{none}");
    assert!(none.contains("scan started"), "{none}");
}

/// **The replay's `resolved the arrangement` names what it holds**: the
/// settled table's statistics as `held_bytes=` where it holds any, beside
/// the count they lowered, and the line `parse` prints where it holds none.
#[test]
fn the_replay_s_line_names_the_statistics_it_holds() {
    let reader = Recommends::reader(24, READER);
    let flagless = ParallelArgs { jobs: None, memory: None }.found(v2_limit());
    let held = 2 * READER;
    let holding = flagless.resolve_pass(&reader, CHUNK, held).unwrap();
    let line = rendered(|| holding.announce_replay());
    assert!(line.contains("resolved the arrangement"), "{line}");
    assert!(line.contains("lowered from 24"), "{line}");
    assert!(line.contains(&format!("held_bytes={held}")), "{line}");
    let bare = flagless.resolve_pass(&reader, CHUNK, 0).unwrap();
    let line = rendered(|| bare.announce_replay());
    assert!(!line.contains("held_bytes"), "{line}");
    assert_eq!(line, rendered(|| bare.resolved.announce()));
}

/// **The replay carves its longest line and its readers' terms, and names
/// them**: a charge the readers would otherwise leave no room for lowers the
/// count, the ledger holds it, and `resolved the arrangement` names it as
/// `line_bytes=`, beside `held_bytes=` where both are carved, and each
/// reader's term as `reader_bytes=`.
#[test]
fn the_replay_carves_its_longest_line_and_names_it() {
    let reader = Recommends::reader(24, READER);
    let flagless = ParallelArgs { jobs: None, memory: None }.found(v2_limit());
    let bare = flagless.resolve_replay(&reader, CHUNK, 0, Carve::default()).unwrap();
    let room = bare.resolved.arrangement().ledger().capacity().unwrap();
    let line = room + 1;
    let lined =
        flagless.resolve_replay(&reader, CHUNK, 0, Carve { line, ..Carve::default() }).unwrap();
    assert!(lined.resolved.arrangement().ledger().capacity().unwrap() >= line);
    assert!(lined.resolved.parallelism().jobs() < bare.resolved.parallelism().jobs());
    let said = rendered(|| lined.announce_replay());
    assert!(said.contains(&format!("line_bytes={line}")), "{said}");
    assert!(!said.contains("held_bytes"), "{said}");
    let both = flagless
        .resolve_replay(&reader, CHUNK, READER, Carve { line, ..Carve::default() })
        .unwrap();
    let said = rendered(|| both.announce_replay());
    assert!(said.contains(&format!("held_bytes={READER} line_bytes={line}")), "{said}");
    assert!(!said.contains("reader_bytes"), "{said}");
    assert!(!rendered(|| bare.announce_replay()).contains("line_bytes"));

    // Each reader's term of a run beside the line lowers the count again,
    // and is named as `reader_bytes=` (`docs/design/decisions.md`, "D190").
    let run = Carve { line, reader: READER, ..Carve::default() };
    let readers = flagless.resolve_replay(&reader, CHUNK, 0, run).unwrap();
    assert!(readers.resolved.parallelism().jobs() < lined.resolved.parallelism().jobs());
    let said = rendered(|| readers.announce_replay());
    assert!(said.contains(&format!("line_bytes={line} reader_bytes={READER}")), "{said}");
}

/// **The check `introspect` owes: the instrument must not move the plan it
/// reports on.** It changes what the process *holds*, which is the point;
/// what it must not change is what the process *resolves*.
///
/// Compiled into both configurations against the same literals, so
/// `cargo test -p pgdt` and `cargo test -p pgdt --features introspect` are
/// the two halves of the comparison. The allowances are what discovery
/// finds on `pgdt_io`'s committed roots rather than this machine's `/`
/// (`crates/pgdt-io/tests/data/runtime/README.md`), and every one of them is
/// swept: the arms differ in which term binds — a
/// discovered ceiling, `RT8`'s half-`MemAvailable` cap, the reserve
/// leaving nothing.
#[test]
fn the_instrument_build_resolves_what_the_default_build_resolves() {
    let flagless = ParallelArgs { jobs: None, memory: None };
    let source = Recommends::reader(24, READER);

    let resolved: Vec<(usize, Option<u64>)> =
        [v2_limit(), v1_limit(), no_limit(), cramped(), below_reserve()]
            .into_iter()
            .map(|found| {
                let r = flagless.resolve_under(found, &source).unwrap();
                (r.parallelism().jobs(), r.parallelism().memory_bytes())
            })
            .collect();

    assert_eq!(
        resolved,
        vec![
            (9, Some(9 * READER)),
            (2, Some(2 * READER)),
            (24, Some(24 * READER)),
            (4, Some(4 * READER)),
            (1, Some(0)),
        ],
        "the resolved arrangement moved: `--features introspect` and the default build must \
             read this identically"
    );
}

/// **`jobs=` reads differently by provenance, and the report says so**: a
/// recommended count is printed lowered to what the allowance affords, a
/// stated `--jobs` as typed — so the same two readers can appear under
/// either, and only the recommended line says what will run.
#[test]
fn the_report_says_which_of_the_two_counts_a_reader_is_looking_at() {
    let root = cramped();
    let source = Recommends::reader(24, READER);

    let flagless = ParallelArgs { jobs: None, memory: None };
    let recommended = flagless.resolve_under(root.clone(), &source).unwrap();
    assert_eq!(recommended.parallelism().jobs(), 4);
    assert_eq!(
        recommended.jobs_display(),
        "4 (recommended by the source; lowered from 24 by half of what the machine reports \
         available)"
    );

    let asked = ParallelArgs { jobs: Some(24), memory: None };
    let stated = asked.resolve_under(root.clone(), &source).unwrap();
    assert_eq!(stated.parallelism().jobs(), 24, "a stated count is not lowered");
    assert_eq!(stated.jobs_display(), "24 (stated)");
    // Both arrangements hold the same bytes, which is why the two lines
    // have to read differently.
    assert_eq!(stated.parallelism().memory_bytes(), recommended.parallelism().memory_bytes());
}

/// **The budget's provenance has a spelling per origin that can bind it**
/// — the flag, a limit that was read, a source's own answer nothing cut,
/// half of `MemAvailable` or the library's default where either cut it, and
/// the library's default where the source states no charge — and a lowered
/// count names the same origin (`docs/design/decisions.md`, "D64").
#[test]
fn the_budget_line_names_where_its_number_came_from() {
    let reader = Recommends::reader(24, READER);
    let plain = Recommends::jobs(1);

    let allowance = reserve() + (400 << 20);
    let stated = ParallelArgs { jobs: None, memory: Some(allowance) };
    assert_eq!(
        stated.resolve_under(no_limit(), &reader).unwrap().budget_display(),
        format!("{} (stated: --memory allows {allowance} resident byte(s))", 6 * READER)
    );

    let flagless = ParallelArgs { jobs: None, memory: None };
    let discovered = flagless.resolve_under(v2_limit(), &reader).unwrap();
    let line = discovered.budget_display();
    assert!(line.starts_with(&format!("{} (discovered:", 9 * READER)), "{line}");
    assert!(line.contains("sys/fs/cgroup/pgdt/memory.max"), "{line}");
    assert!(line.contains(&format!("{}", 1u64 << 30)), "{line}");

    assert_eq!(
        flagless.resolve_under(no_limit(), &reader).unwrap().budget_display(),
        format!("{} (no limit found: what this source asks for)", 24 * READER)
    );

    let halved = flagless.resolve_under(cramped(), &reader).unwrap();
    assert_eq!(
        halved.budget_display(),
        format!(
            "{} (no limit found: half of what the machine reports available, {} byte(s))",
            4 * READER,
            256 << 20
        )
    );
    assert_eq!(
        halved.jobs_display(),
        "4 (recommended by the source; lowered from 24 by half of what the machine reports \
         available)"
    );

    let blind = flagless.resolve_under(Allowance::NoneFound, &reader).unwrap();
    assert_eq!(
        blind.budget_display(),
        format!(
            "{READER} (default: no limit found and the machine's available memory could not be \
             read)"
        )
    );
    assert_eq!(
        blind.jobs_display(),
        "1 (recommended by the source; lowered from 24 by the default budget)"
    );

    let unasked = format!("{} (default: this source states no charge of its own)", 64 << 20);
    assert_eq!(flagless.resolve_under(no_limit(), &plain).unwrap().budget_display(), unasked);
    let typed = ParallelArgs { jobs: Some(8), memory: None };
    let typed = typed.resolve_under(no_limit(), &plain).unwrap();
    assert_eq!(typed.parallelism(), Parallelism::workers(8, 64 << 20));
    assert_eq!(typed.budget_display(), unasked);
}

/// **The statistics line reads `(none: …)` only where `MemAvailable`
/// cannot be read**: a host reporting none available still states a
/// number, half of nothing, and says where it came from.
#[test]
fn the_statistics_line_is_none_only_where_available_memory_is_unreadable() {
    let flagless = ParallelArgs { jobs: None, memory: None };
    let reader = Recommends::reader(24, READER);

    assert_eq!(
        flagless
            .resolve_under(Allowance::NoneFound, &reader)
            .unwrap()
            .statistics_allowance_display(),
        "(none: no limit found and the machine's available memory could not be read)"
    );

    let exhausted = Allowance::HalfAvailable(0);
    let line = flagless.resolve_under(exhausted, &reader).unwrap().statistics_allowance_display();
    assert!(line.ends_with("(half of what the machine reports available)"), "{line}");
}

/// **A plan note names the budget that bound the plan; the clause beside
/// it names where that budget came from** — under discovery the number to
/// change is the *allocation*, which the note cannot know about
/// (`docs/design/decisions.md`, "I/O, memory and parallelism").
///
/// **A stated allowance earns one too**, the note naming the carved budget
/// rather than the number that person typed
/// (`docs/design/decisions.md`, "D83").
#[test]
fn a_plan_note_says_where_the_budget_that_bound_it_came_from() {
    let reader = Recommends::reader(24, READER);

    let flagless = ParallelArgs { jobs: None, memory: None };
    let clause = flagless.resolve_under(v1_limit(), &reader).unwrap().plan_note_origin();
    assert!(clause.starts_with(" — the budget in force is "), "{clause}");
    assert!(clause.contains("memory.limit_in_bytes"), "the file that stated it: {clause}");
    assert!(clause.contains(&format!("{}", 512u64 << 20)), "the limit itself: {clause}");

    // No limit found still earns a clause: the budget is the source's own
    // ask, equally not the user's.
    let unlimited = flagless.resolve_under(no_limit(), &reader).unwrap();
    assert_eq!(
        unlimited.plan_note_origin(),
        format!(
            " — the budget in force is {} (no limit found: what this source asks for)",
            24 * READER
        )
    );

    let allowance = reserve() + (400 << 20);
    let stated = ParallelArgs { jobs: None, memory: Some(allowance) };
    assert_eq!(
        stated.resolve_under(v1_limit(), &reader).unwrap().plan_note_origin(),
        format!(
            " — the budget in force is {} (stated: --memory allows {allowance} resident byte(s))",
            6 * READER
        )
    );
}

/// The budget a flagless resolution lands on **here**, on whatever machine
/// the suite is running on: `None` — nobody stated one — only where no
/// memory limit is discovered, and the discovered limit less the reserve,
/// capped at the library's own constant, where one is.
///
/// **The branch is the thing being pinned, not the number**: the answer
/// depends on the cgroup the test process is in, and a test naming the
/// constant would pass on a bare host and fail in a container. Every
/// precedence claim below is asserted against this rather than around it.
fn flagless_budget() -> Option<u64> {
    pgdt_io::discover_memory_limit()
        .map(|limit| pgdt_io::DEFAULT_MEMORY_BUDGET.min(limit.bytes.saturating_sub(reserve())))
}

/// **Stating neither flag asks the source**, which is the one thing about
/// `--jobs` no integration test can see: a partitioned run and a serial
/// one produce the same bytes, so a default that silently reverted to a
/// constant would pass every other test in the tree
/// (`docs/design/measurements.md`, "The apparatus"). Which source
/// recommends which count is `ByteRangeSource::default_workers`'s test.
#[test]
fn stating_no_parallelism_flag_asks_the_source() {
    let budget = flagless_budget();
    let filled = budget.unwrap_or(pgdt_io::DEFAULT_MEMORY_BUDGET);
    let stated = ParallelArgs { jobs: None, memory: None };

    // A source recommending the serial path gets it, carrying whatever
    // the environment allows — and `None`, rendered as the default, where no
    // limit was found.
    assert!(stated.resolve(&Recommends::jobs(1)).unwrap().parallelism().is_serial());
    assert_eq!(stated.resolve(&Recommends::jobs(1)).unwrap().parallelism().memory_bytes(), budget);

    // `Parallelism::Workers` has nowhere to record that nobody stated a
    // budget, so it carries the fallback bare.
    assert_eq!(
        stated.resolve(&Recommends::jobs(8)).unwrap().parallelism(),
        Parallelism::workers(8, filled)
    );

    // A stated flag wins outright over a recommendation in either
    // direction.
    let asked = ParallelArgs { jobs: Some(8), memory: None };
    assert_eq!(
        asked.resolve(&Recommends::jobs(1)).unwrap().parallelism(),
        Parallelism::workers(8, filled)
    );
    let serial = ParallelArgs { jobs: Some(1), memory: None };
    assert!(serial.resolve(&Recommends::jobs(24)).unwrap().parallelism().is_serial());
    assert_eq!(serial.resolve(&Recommends::jobs(24)).unwrap().parallelism().memory_bytes(), budget);
}

/// **A carved budget survives a serial worker count**: the collapse that
/// makes `--jobs 1` serial takes the *worker count* down and not the bytes
/// beside it, so `--memory` alone is the whole recourse for a
/// compressed file whose blocks the default cannot hold
/// (`docs/design/decisions.md`, "I/O, memory and parallelism").
///
/// The source here recommends no cost, so the budget it lands on is the library's constant under the allowance's
/// cap — the same number a discovered limit of that size leaves it
/// (`docs/design/decisions.md`, "D83").
#[test]
fn a_carved_budget_reaches_the_library_at_a_serial_job_count() {
    let allowance = reserve() + (400 << 20);
    let stated = ParallelArgs { jobs: None, memory: Some(allowance) };
    let serial = Recommends::jobs(1);
    assert!(
        stated.resolve(&serial).unwrap().parallelism().is_serial(),
        "one worker is still the serial path"
    );
    assert_eq!(
        stated.resolve(&serial).unwrap().parallelism().memory_bytes(),
        Some(pgdt_io::DEFAULT_MEMORY_BUDGET)
    );

    // Stated explicitly rather than taken from the source: the same
    // value either way.
    let one = ParallelArgs { jobs: Some(1), memory: Some(allowance) };
    assert_eq!(
        one.resolve(&Recommends::jobs(24)).unwrap().parallelism(),
        stated.resolve(&serial).unwrap().parallelism()
    );

    // A stated count with no budget beside it is the other half of the
    // pair, and the budget then comes from the environment.
    let jobs_only = ParallelArgs { jobs: Some(1), memory: None };
    assert_eq!(jobs_only.resolve(&serial).unwrap().parallelism().memory_bytes(), flagless_budget());
}

/// **A run bills what the allocator retains on every pass it carves**
/// (`docs/design/decisions.md`, "D165"): discovery hands
/// `alloc::RETAINED_BOUND` to each request, so a pass is carved exactly as
/// the library carves a request retaining it — its count, its ledger's room
/// and its floor, which names the bill beside the line.
#[test]
fn a_run_bills_what_the_allocator_retains() {
    let flagless = ParallelArgs { jobs: None, memory: None };
    assert_eq!(flagless.discover().retained, RETAINED_BOUND);

    let allowance = limit(8 << 30, "/sys/fs/cgroup/pgdt/memory.max");
    let reader = Recommends::reader(24, READER);
    let billed = Discovered { args: &flagless, found: allowance.clone(), retained: RETAINED_BOUND }
        .resolve(&reader, CHUNK, pgdt_io::RowWork::Recorded, 0)
        .unwrap();
    let request = ArrangementRequest {
        retained: RETAINED_BOUND,
        ..ArrangementRequest::of(&reader, CHUNK, pgdt_io::RowWork::Recorded, None)
    };
    let library = Arrangement::resolve(&allowance, request).unwrap();
    assert_eq!(billed.parallelism(), library.parallelism());
    let ledger = |arrangement: &Arrangement| {
        let ledger = arrangement.ledger();
        (ledger.capacity(), ledger.statistics(), ledger.floor())
    };
    assert_eq!(ledger(&billed.arrangement), ledger(&library));
    let floor = billed.arrangement.ledger().floor().unwrap();
    assert_eq!(floor.beside, RETAINED_BOUND);
}

/// **A source's ceiling reaches a mapping pass, and a replay takes its
/// floor** (`docs/design/decisions.md`, "D2", "D201"): `parse` and a cold
/// `query`'s mapping pass probe up to the ceiling the allowance affords,
/// while `query`'s replay, planning its cut before it reads, is carved at
/// one, as a plain file's replay was before it recommended a ceiling. A
/// stated `--jobs` is never probed.
#[test]
fn a_ceiling_reaches_a_mapping_pass_and_a_replay_takes_its_floor() {
    let source = Recommends::ceiling(24, 1 << 20);
    let flagless = ParallelArgs { jobs: None, memory: None };
    let found = flagless.found(no_limit());

    let parse = found.resolve(&source, CHUNK, pgdt_io::RowWork::Recorded, 0).unwrap();
    assert!(parse.arrangement().is_ceiling());
    assert_eq!(parse.parallelism().jobs(), 24);
    assert_eq!(parse.jobs_display(), "24 (recommended by the source)");
    let pass = found.resolve_pass(&source, CHUNK, 0).unwrap();
    assert!(pass.resolved.arrangement().is_ceiling());
    assert_eq!(pass.resolved.parallelism().jobs(), 24);

    let replay = found.resolve_replay(&source, CHUNK, 0, Carve::default()).unwrap();
    assert!(!replay.resolved.arrangement().is_ceiling());
    assert_eq!(replay.resolved.parallelism().jobs(), 1);
    assert_eq!(replay.resolved.jobs_display(), "1 (recommended by the source)");

    // The ceiling is lowered to what the allowance affords, as a count is.
    let cramped = ParallelArgs { jobs: None, memory: Some(reserve() + (4 << 20)) };
    let lowered =
        cramped.found(no_limit()).resolve(&source, CHUNK, pgdt_io::RowWork::Recorded, 0).unwrap();
    assert!(lowered.arrangement().is_ceiling());
    assert!(lowered.parallelism().jobs() < 24, "{:?}", lowered.parallelism());

    let stated = ParallelArgs { jobs: Some(4), memory: None };
    let found = stated.found(no_limit());
    for resolved in [
        found.resolve(&source, CHUNK, pgdt_io::RowWork::Recorded, 0).unwrap(),
        found.resolve_replay(&source, CHUNK, 0, Carve::default()).unwrap().resolved,
    ] {
        assert!(!resolved.arrangement().is_ceiling());
        assert_eq!(resolved.parallelism().jobs(), 4);
    }
}
