use std::num::NonZeroU64;
use std::path::{Path, PathBuf};

use pgdt_core::Holding;

use crate::internal::MEMORY_RESERVE;
use crate::source::pool::POOL_DEPTH;
use crate::test_support::*;

use super::*;

/// One of the committed runtime roots (`tests/data/runtime/README.md`) — a
/// filesystem tree shaped like a Linux one, so a resolution can be pinned
/// against an environment this machine is not in.
fn runtime_root(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/runtime").join(name)
}

/// One reader's charge in the flat shape every source but the parcel-path
/// one states.
const READER: u64 = 58 << 20;

/// What a source recommending `jobs` readers of `memory` each resolves to,
/// flagless, inside the allowance the root `name` states.
fn flagless(name: &str, jobs: usize, memory: Option<WorkerMemory>) -> Arrangement {
    let allowance = discover_allowance_in(&runtime_root(name));
    Arrangement::resolve(&allowance, ArrangementRequest::recommended(jobs, memory)).unwrap()
}

/// **Each root states the allowance its README names, and says where it came
/// from**: a limit and the file stating it, the v1 mount located through
/// `mountinfo` rather than assumed; half of `MemAvailable` with no limit; and
/// nothing where neither can be read.
#[test]
fn each_root_states_its_allowance_and_where_it_came_from() {
    let limit = |name: &str, bytes: u64, file: &str| {
        let read_from = runtime_root(name).join(file);
        Allowance::Limit(MemoryLimit { bytes, read_from })
    };
    assert_eq!(
        discover_allowance_in(&runtime_root("v2-limit")),
        limit("v2-limit", 1 << 30, "sys/fs/cgroup/pgdt/memory.max")
    );
    assert_eq!(
        discover_allowance_in(&runtime_root("v1-limit")),
        limit("v1-limit", 512 << 20, "sys/fs/cgroup/memory/svc/memory.limit_in_bytes")
    );
    assert_eq!(
        discover_allowance_in(&runtime_root("below-reserve")),
        limit("below-reserve", 256 << 20, "sys/fs/cgroup/pgdt/memory.max")
    );
    assert_eq!(
        discover_allowance_in(&runtime_root("no-limit")),
        Allowance::HalfAvailable(20002184 * 1024 / 2)
    );
    assert_eq!(
        discover_allowance_in(&runtime_root("cramped")),
        Allowance::HalfAvailable(256 << 20)
    );

    let blind = FakeRoot::new();
    assert_eq!(discover_allowance_in(blind.path()), Allowance::NoneFound);
    assert_eq!(Allowance::NoneFound.bytes(), None);
    blind.write("proc/meminfo", "MemAvailable: 0 kB\n");
    assert_eq!(discover_allowance_in(blind.path()), Allowance::HalfAvailable(0));
}

/// **What a flagless run resolves on every root**, the arms differing in
/// which term binds — a discovered ceiling on either cgroup version, `RT8`'s
/// half-`MemAvailable` cap, the reserve leaving nothing. The count is what the
/// allowance affords and the budget what that many readers spend, never the
/// cap (`docs/design/roadmap.md`, "A default runs as fast as the allocation
/// permits").
#[test]
fn a_flagless_resolution_on_every_root() {
    let reader = Some(WorkerMemory::per_worker(READER));
    let resolved: Vec<(usize, Option<u64>)> =
        ["v2-limit", "v1-limit", "no-limit", "cramped", "below-reserve"]
            .iter()
            .map(|name| {
                let parallelism = flagless(name, 24, reader).parallelism();
                (parallelism.jobs(), parallelism.memory_bytes())
            })
            .collect();
    // v2: 1 GiB, 640 MiB after the reserve, 563.2 MiB once the margin is
    // left — nine readers. v1: 512 MiB, 128 MiB after the reserve, the
    // margin inert below its crossover — two. No limit: half of ~19 GiB
    // holds all twenty-four; half of 512 MiB, four. Under the reserve: one
    // reader on nothing, the floor being on the count.
    assert_eq!(
        resolved,
        vec![
            (9, Some(9 * READER)),
            (2, Some(2 * READER)),
            (24, Some(24 * READER)),
            (4, Some(4 * READER)),
            (1, Some(0)),
        ]
    );

    // A source recommending nothing is left where it was: capped by a
    // limit, on the constant; on nothing at all, stating no budget; and
    // under the reserve, on nothing.
    let plain = flagless("v2-limit", 1, None).parallelism();
    assert_eq!(plain, Parallelism::Serial { memory_bytes: Some(DEFAULT_MEMORY_BUDGET) });
    assert_eq!(flagless("no-limit", 1, None).parallelism(), Parallelism::default());
    assert_eq!(
        flagless("no-limit", 8, None).parallelism(),
        Parallelism::workers(8, DEFAULT_MEMORY_BUDGET)
    );
    assert_eq!(flagless("below-reserve", 1, None).parallelism().memory_bytes(), Some(0));
}

/// **A shared pool lowers the recommended count at every allocation.** A
/// parcel-path source's pool retains a pallet for every slot but the one a
/// reader is filling, so the allowance buys fewer than a division by the
/// per-reader charge says. Pinned at both ends: billing no pool would bind
/// nowhere, billing two pallets a reader would over-bill.
#[test]
fn a_shared_pool_lowers_a_recommended_count_at_every_allocation() {
    const PALLET: u64 = 24 << 20;
    const BLOCK_READER: u64 = 34 << 20;
    let memory = Some(WorkerMemory::per_worker(BLOCK_READER).pooling(PALLET, POOL_DEPTH));

    // 128 MiB after the reserve: a division calls it three readers, and the
    // three pallets the pool retains beside one leave too little for a second.
    let tight = flagless("v1-limit", 24, memory).parallelism();
    assert_eq!((tight.jobs(), tight.memory_bytes()), (1, Some(BLOCK_READER + 3 * PALLET)));

    // 1 GiB under the margin: a division says sixteen, the slot each reader
    // past the first takes makes it ten.
    let roomy = flagless("v2-limit", 24, memory).parallelism();
    assert_eq!((roomy.jobs(), roomy.memory_bytes()), (10, Some(10 * BLOCK_READER + 9 * PALLET)));
}

/// **A stated count is kept, with the budget the allowance affords beside
/// it**, where a recommended one is lowered; and only a recommendation is
/// echoed as one.
#[test]
fn a_stated_count_is_kept_and_a_recommended_one_lowered() {
    let reader = Some(WorkerMemory::per_worker(READER));
    // 32 MiB past the reserve affords no whole reader: one, on 32 MiB.
    let allowance = Allowance::Stated(MEMORY_RESERVE + (32 << 20));
    let lowered =
        Arrangement::resolve(&allowance, ArrangementRequest::recommended(24, reader)).unwrap();
    assert_eq!(lowered.parallelism(), Parallelism::Serial { memory_bytes: Some(32 << 20) });
    assert_eq!(lowered.recommended_jobs(), Some(24));

    let request = ArrangementRequest { jobs: Jobs::Stated(24), ..lowered_request(reader) };
    let kept = Arrangement::resolve(&allowance, request).unwrap();
    assert_eq!(kept.parallelism(), Parallelism::workers(24, 32 << 20));
    assert_eq!(kept.recommended_jobs(), None);

    // A stated count over a source recommending nothing, under no limit,
    // carries the constant bare: `Workers` has nowhere to say nobody stated a
    // budget.
    let unlimited = Allowance::HalfAvailable(8 << 30);
    let request = ArrangementRequest { jobs: Jobs::Stated(8), ..lowered_request(None) };
    let typed = Arrangement::resolve(&unlimited, request).unwrap();
    assert_eq!(typed.parallelism(), Parallelism::workers(8, DEFAULT_MEMORY_BUDGET));
    let request = ArrangementRequest { jobs: Jobs::Stated(1), ..lowered_request(None) };
    assert_eq!(
        Arrangement::resolve(&unlimited, request).unwrap().parallelism(),
        Parallelism::default()
    );
}

/// **A ceiling is carved and lowered as a recommendation is**, and is the
/// one count an arrangement says its pass probes up to.
#[test]
fn a_ceiling_is_lowered_as_a_recommendation_and_probed() {
    let reader = Some(WorkerMemory::per_worker(READER));
    for allowance in [Allowance::Stated(MEMORY_RESERVE + (32 << 20)), Allowance::NoneFound] {
        let recommended = Arrangement::resolve(&allowance, lowered_request(reader)).unwrap();
        let request = ArrangementRequest { jobs: Jobs::Ceiling(24), ..lowered_request(reader) };
        let ceiling = Arrangement::resolve(&allowance, request).unwrap();
        assert_eq!(ceiling.parallelism(), recommended.parallelism(), "{allowance:?}");
        assert_eq!(ceiling.recommended_jobs(), Some(24));
        assert_eq!(ceiling.statistics_allowance(), recommended.statistics_allowance());
        assert!(ceiling.is_ceiling() && !recommended.is_ceiling(), "{allowance:?}");
    }
    let request = ArrangementRequest { jobs: Jobs::Stated(24), ..lowered_request(reader) };
    assert!(!Arrangement::resolve(&Allowance::NoneFound, request).unwrap().is_ceiling());
}

/// **The most any allowance carves is the request's, whatever allowance it was
/// carved under**: what the count asked for, before one lowered it, spends of the
/// cost stated beside it, or the library's default budget where none was
/// (`docs/design/decisions.md`, "D64").
#[test]
fn the_most_budget_is_the_request_s_at_any_allowance() {
    let memory = WorkerMemory::per_worker(READER).pooling(READER, POOL_DEPTH);
    let allowances =
        [Allowance::NoneFound, Allowance::Stated(1 << 30), Allowance::HalfAvailable(64 << 30)];
    for allowance in &allowances {
        for jobs in [Jobs::Stated(12), Jobs::Recommended(12), Jobs::Ceiling(12)] {
            let most = |worker_memory| {
                let request = ArrangementRequest::recommended(12, worker_memory);
                let request = ArrangementRequest { jobs, ..request };
                Arrangement::resolve(allowance, request).unwrap().most_budget()
            };
            assert_eq!(most(Some(memory)), Some(memory.at(12)), "{allowance:?} {jobs:?}");
            assert_eq!(most(None), Some(DEFAULT_MEMORY_BUDGET), "{allowance:?} {jobs:?}");
        }
    }
}

fn lowered_request(memory: Option<WorkerMemory>) -> ArrangementRequest {
    ArrangementRequest::recommended(24, memory)
}

/// **A source is asked for a count only where none was stated**, and always
/// for what a worker holds.
#[test]
fn a_request_asks_the_source_only_for_what_was_not_stated() {
    assert_eq!(
        ArrangementRequest::of(&BareSource, 1 << 10, crate::RowWork::Recorded, None).jobs,
        Jobs::Recommended(1)
    );
    let stated = ArrangementRequest::of(&BareSource, 1 << 10, crate::RowWork::Recorded, Some(6));
    assert_eq!(stated.jobs, Jobs::Stated(6));
    assert_eq!(stated, ArrangementRequest { jobs: Jobs::Stated(6), ..lowered_request(None) });
}

/// **The statistics a cache hands a pass are carved around, not after**
/// (`docs/design/decisions.md`, "D85"): held against the margin's ceiling,
/// they lower a recommended count first, and where the count cannot fall the
/// budget, so the statistics allowance still covers what the cache holds. A
/// discovered limit and the same number stated carve them alike.
#[test]
fn a_holding_lowers_the_count_and_then_the_budget() {
    let reader = Some(WorkerMemory::per_worker(READER));
    let limit = discover_allowance_in(&runtime_root("v2-limit"));
    let holding = |allowance: &Allowance, memory, held| {
        Arrangement::resolve(
            allowance,
            ArrangementRequest { statistics: held, ..ArrangementRequest::recommended(24, memory) },
        )
        .unwrap()
    };
    assert_eq!(holding(&limit, reader, 0).parallelism().jobs(), 9);
    // Two readers' worth held: the ceiling less 116 MiB affords seven, and
    // the room seven leave absorbs the holding whole.
    let held = holding(&limit, reader, 2 * READER);
    assert_eq!(held.parallelism(), Parallelism::workers(7, 7 * READER));
    let stated = Allowance::Stated(1 << 30);
    assert_eq!(holding(&stated, reader, 2 * READER).parallelism(), held.parallelism());

    // What the allocator retains is carved around as the statistics are
    // (`docs/design/decisions.md`, "D165"), and comes off the ledger's room
    // rather than opening the statistics' draw, which a gathering pass's
    // account replaces with its own total: so it is never lent again.
    let request = ArrangementRequest::recommended(24, reader);
    let retaining =
        Arrangement::resolve(&limit, ArrangementRequest { retained: 2 * READER, ..request })
            .unwrap();
    assert_eq!(retaining.parallelism(), held.parallelism());
    let (kept, statistics) = (retaining.ledger(), held.ledger());
    assert_eq!(kept.statistics(), 0);
    assert_eq!(kept.capacity().unwrap(), statistics.capacity().unwrap() - 2 * READER);
    let allowance = |arrangement: &Arrangement| arrangement.statistics_allowance().unwrap();
    assert_eq!(allowance(&retaining), allowance(&held) - 2 * READER);
    let lends = |ledger: &crate::Ledger| ledger.capacity().unwrap() - ledger.statistics();
    assert_eq!(lends(kept), lends(statistics));
    kept.draw_statistics(0);
    statistics.draw_statistics(0);
    assert_eq!(
        lends(kept) + 2 * READER,
        lends(statistics),
        "the account's draw lends no retention"
    );

    // A plain source's count cannot fall, so what the room beside its
    // budget cannot absorb comes off the budget, and the statistics
    // allowance is then exactly what the cache holds.
    let room = margin_room(1 << 30, DEFAULT_MEMORY_BUDGET);
    let absorbed = holding(&stated, None, room);
    assert_eq!(absorbed.parallelism().memory_bytes(), Some(DEFAULT_MEMORY_BUDGET));
    let short = 16 << 20;
    let squeezed = holding(&stated, None, room + short);
    assert_eq!(squeezed.parallelism().memory_bytes(), Some(DEFAULT_MEMORY_BUDGET - short));
    assert_eq!(squeezed.statistics_allowance(), Some(room + short));
}

/// **An estimate caps the pools unless the request carves it**: half of
/// `MemAvailable` is a cap with no reserve, no margin and no holding, the
/// halving being the margin there; carved, it is the same number stated.
/// With `MemAvailable` unreadable `DEFAULT_MEMORY_BUDGET` is the estimate: a
/// cap nothing drawn or held moves, and carved, one what is drawn comes off,
/// the holdings having no margin to come off.
#[test]
fn an_estimate_is_a_cap_unless_carved() {
    let reader = Some(WorkerMemory::per_worker(READER));
    let half = Allowance::HalfAvailable(1 << 30);
    let request = ArrangementRequest { statistics: 4 * READER, ..lowered_request(reader) };
    let capped = Arrangement::resolve(&half, request).unwrap();
    assert_eq!(capped.parallelism(), Parallelism::workers(17, 17 * READER));

    let carved = ArrangementRequest { carve_estimate: true, ..request };
    assert_eq!(
        Arrangement::resolve(&half, carved).unwrap().parallelism(),
        Arrangement::resolve(&Allowance::Stated(1 << 30), request).unwrap().parallelism()
    );

    let small = Some(WorkerMemory::per_worker(16 << 20));
    let shared = ArrangementRequest { drawn: 1 << 30, granted: 1 << 30, ..lowered_request(small) };
    let blind = Arrangement::resolve(&Allowance::NoneFound, shared).unwrap();
    assert_eq!(blind.parallelism(), Parallelism::workers(4, DEFAULT_MEMORY_BUDGET));
    assert_eq!(blind.statistics_allowance(), None, "nothing found declines nothing");

    // A reader costing more than the default is the floor, at the default.
    let wide = Some(WorkerMemory::per_worker(2 * DEFAULT_MEMORY_BUDGET));
    let one = Arrangement::resolve(&Allowance::NoneFound, lowered_request(wide)).unwrap();
    assert_eq!(one.parallelism(), Parallelism::workers(1, DEFAULT_MEMORY_BUDGET));

    // Carved, what is drawn comes off it, and what is held does not.
    let drawn = 16 << 20;
    let carved = ArrangementRequest { carve_estimate: true, drawn, granted: 1 << 30, ..shared };
    let rest = Arrangement::resolve(&Allowance::NoneFound, carved).unwrap();
    assert_eq!(rest.parallelism(), Parallelism::workers(3, DEFAULT_MEMORY_BUDGET - drawn));
    let spent = ArrangementRequest { drawn: DEFAULT_MEMORY_BUDGET, ..carved };
    let floor = Arrangement::resolve(&Allowance::NoneFound, spent).unwrap();
    assert_eq!(floor.parallelism(), Parallelism::workers(1, 0));

    // A source recommending nothing keeps the library's own default.
    let plain = Arrangement::resolve(&Allowance::NoneFound, lowered_request(None)).unwrap();
    assert_eq!(plain.parallelism(), Parallelism::workers(24, DEFAULT_MEMORY_BUDGET));
}

/// **What others drew comes off this arrangement and its statistics**: a
/// setting carves as a stated allowance does, and the margin it leaves for
/// statistics is what the budget and the draws leave.
#[test]
fn what_others_drew_comes_off_the_count_and_the_statistics() {
    let per_worker = 1u64 << 30;
    let memory = Some(WorkerMemory::per_worker(per_worker));
    let allowance = Allowance::Setting(10 << 30);
    assert_eq!(
        Arrangement::resolve(&allowance, ArrangementRequest::recommended(24, memory))
            .unwrap()
            .parallelism()
            .jobs(),
        7
    );
    let drawn = 4 * per_worker;
    let request = ArrangementRequest { drawn, ..ArrangementRequest::recommended(24, memory) };
    let second = Arrangement::resolve(&allowance, request).unwrap();
    assert_eq!(second.parallelism(), Parallelism::workers(3, 3 * per_worker));
    assert_eq!(second.statistics_allowance(), Some(margin_room(10 << 30, 3 * per_worker) - drawn));
    assert_eq!(second.allowance(), &allowance);
}

/// **The ledger is what the margin's ceiling leaves the readers**
/// (`docs/design/decisions.md`, "D157"), less what others drew, wherever an
/// allowance is found, an estimate's included, and what is held opens the
/// statistics' draw on it; nothing found, a ledger without limit.
#[test]
fn the_ledger_is_what_the_ceiling_leaves_the_readers() {
    const GIB: u64 = 1 << 30;
    let memory = Some(WorkerMemory::per_worker(GIB));
    let allowance = Allowance::Stated(10 * GIB);

    let alone =
        Arrangement::resolve(&allowance, ArrangementRequest::recommended(24, memory)).unwrap();
    assert_eq!(alone.parallelism(), Parallelism::workers(7, 7 * GIB));
    assert_eq!(alone.ledger().capacity(), Some(margin_room(10 * GIB, 7 * GIB)));
    assert!(margin_room(10 * GIB, 7 * GIB) < 10 * GIB - MEMORY_RESERVE - 7 * GIB, "not the cap");
    assert_eq!(alone.ledger().drawn(), 0);
    assert_eq!(alone.statistics_allowance(), alone.ledger().capacity());

    // What is held lowers the count, and the statistics' draw holds it.
    let request =
        ArrangementRequest { statistics: GIB, ..ArrangementRequest::recommended(24, memory) };
    let holding = Arrangement::resolve(&allowance, request).unwrap();
    assert_eq!(holding.parallelism(), Parallelism::workers(6, 6 * GIB));
    let capacity = margin_room(10 * GIB, 6 * GIB);
    assert_eq!(holding.ledger().capacity(), Some(capacity));
    assert_eq!((holding.ledger().statistics(), holding.ledger().drawn()), (GIB, GIB));
    assert_eq!(holding.statistics_allowance(), Some(capacity));

    let request = ArrangementRequest { drawn: GIB, ..ArrangementRequest::recommended(24, memory) };
    let shared = Arrangement::resolve(&allowance, request).unwrap();
    assert_eq!(shared.parallelism(), Parallelism::workers(6, 6 * GIB));
    assert_eq!(shared.ledger().capacity(), Some(margin_room(10 * GIB, 6 * GIB) - GIB));

    // An estimate's pools ignore what is held, and its ledger is carved
    // under the ceiling all the same, carved or not.
    let reader = Some(WorkerMemory::per_worker(READER));
    let request = ArrangementRequest { statistics: 4 * READER, ..lowered_request(reader) };
    let estimate = Arrangement::resolve(&Allowance::HalfAvailable(8 * GIB), request).unwrap();
    assert_eq!(estimate.parallelism(), Parallelism::workers(24, 24 * READER));
    assert_eq!(estimate.ledger().capacity(), Some(margin_room(8 * GIB, 24 * READER)));
    assert_eq!(estimate.ledger().statistics(), 4 * READER);
    let carved = ArrangementRequest { carve_estimate: true, ..request };
    let carved = Arrangement::resolve(&Allowance::HalfAvailable(8 * GIB), carved).unwrap();
    let budget = carved.parallelism().budget_bytes();
    assert_eq!(carved.ledger().capacity(), Some(margin_room(8 * GIB, budget)));

    for carve_estimate in [false, true] {
        let request =
            ArrangementRequest { carve_estimate, statistics: GIB, ..lowered_request(reader) };
        let blind = Arrangement::resolve(&Allowance::NoneFound, request).unwrap();
        assert_eq!(blind.ledger().capacity(), None, "nothing found carves no limit");
        assert_eq!(blind.ledger().drawn(), 0);
    }
}

/// **A read's longest line is carved into the ledger before its readers**:
/// it comes off the margin's ceiling the count is solved against, so fewer
/// readers leave the room it needs, and off what statistics may hold beside
/// them, but never off the cap, so where the cap binds it costs no reader
/// the ceiling's lead over the cap can hold.
#[test]
fn a_line_charge_is_carved_into_the_ledger_off_the_ceiling() {
    const GIB: u64 = 1 << 30;
    let memory = Some(WorkerMemory::per_worker(GIB));
    let allowance = Allowance::Stated(10 * GIB);
    let line_charge = 2 * GIB;
    let request = ArrangementRequest { line_charge, ..ArrangementRequest::recommended(24, memory) };
    let lined = Arrangement::resolve(&allowance, request).unwrap();
    assert_eq!(lined.parallelism(), Parallelism::workers(5, 5 * GIB));
    let capacity = lined.ledger().capacity().unwrap();
    assert_eq!(capacity, margin_room(10 * GIB, 5 * GIB));
    assert!(capacity >= line_charge, "the line is admitted without waiting");
    assert_eq!(lined.statistics_allowance(), Some(capacity - line_charge));

    // Under the crossover the cap binds: a line the ceiling's lead holds
    // costs no reader, where the same bytes drawn by another scan do.
    let reader = Some(WorkerMemory::per_worker(READER));
    let small = Allowance::Stated(512 << 20);
    let line_charge = 16 << 20;
    let request = ArrangementRequest { line_charge, ..lowered_request(reader) };
    let lined = Arrangement::resolve(&small, request).unwrap();
    assert_eq!(lined.parallelism(), Parallelism::workers(2, 2 * READER));
    assert!(lined.ledger().capacity().unwrap() >= line_charge);
    let drawn = ArrangementRequest { drawn: line_charge, ..lowered_request(reader) };
    assert_eq!(Arrangement::resolve(&small, drawn).unwrap().parallelism().jobs(), 1);

    // An estimate's readers are capped by what the line leaves of it, and
    // are not solved against the ceiling: its room is what they leave there.
    let request = ArrangementRequest { line_charge: 512 << 20, ..lowered_request(reader) };
    let estimate = Arrangement::resolve(&Allowance::HalfAvailable(GIB), request).unwrap();
    assert_eq!(estimate.parallelism(), Parallelism::workers(8, 8 * READER));
    assert_eq!(estimate.ledger().capacity(), Some(margin_room(GIB, 8 * READER)));
}

/// **Each reader's term is carved for every reader but the line's**
/// (`docs/design/decisions.md`, "D190"): it comes off the ceiling the count
/// is solved against, so fewer readers leave room for each one's term beside
/// the line, whose reader holds its own term in the line's charge, and off
/// what statistics may hold; an uncarved estimate fits its count to the cap
/// with it on each reader past the first.
#[test]
fn a_reader_charge_is_carved_for_every_reader_but_the_line_s() {
    const GIB: u64 = 1 << 30;
    let memory = Some(WorkerMemory::per_worker(GIB));
    let allowance = Allowance::Stated(10 * GIB);
    let (line_charge, reader_charge) = (2 * GIB, GIB / 2);
    let request = ArrangementRequest {
        line_charge,
        reader_charge,
        ..ArrangementRequest::recommended(24, memory)
    };
    // Five readers and the line fit the ceiling alone; four, with three
    // readers' terms beside the line, are what fit with them.
    let lined = Arrangement::resolve(&allowance, request).unwrap();
    assert_eq!(lined.parallelism(), Parallelism::workers(4, 4 * GIB));
    let capacity = lined.ledger().capacity().unwrap();
    assert_eq!(capacity, margin_room(10 * GIB, 4 * GIB));
    let readers = line_charge + 3 * reader_charge;
    assert!(capacity >= readers, "every reader's term is admitted beside the line");
    assert_eq!(lined.statistics_allowance(), Some(capacity - readers));

    // One reader holds the line alone, its term in the line's charge.
    let one = ArrangementRequest { jobs: Jobs::Stated(1), ..request };
    let one = Arrangement::resolve(&allowance, one).unwrap();
    let capacity = one.ledger().capacity().unwrap();
    assert_eq!(one.statistics_allowance(), Some(capacity - line_charge));

    let reader = Some(WorkerMemory::per_worker(READER));
    let request = ArrangementRequest {
        line_charge: 512 << 20,
        reader_charge: 32 << 20,
        ..lowered_request(reader)
    };
    let estimate = Arrangement::resolve(&Allowance::HalfAvailable(GIB), request).unwrap();
    assert_eq!(estimate.parallelism(), Parallelism::workers(6, 6 * READER));
}

/// **The floor is what the allowance leaves one reader, whatever the count**
/// (`docs/design/decisions.md`, "D161"): the cap less one reader's budget
/// above the crossover, the margin's ceiling less it below, what others drew
/// off both; an uncarved estimate's cap is the whole estimate; and nothing
/// found, no floor. What stays beside the line is the next test's.
#[test]
fn the_floor_is_what_the_allowance_leaves_one_reader() {
    const GIB: u64 = 1 << 30;
    let memory = Some(WorkerMemory::per_worker(GIB));
    let allowance = Allowance::Stated(10 * GIB);
    let floor = |request: ArrangementRequest| {
        Arrangement::resolve(&allowance, request).unwrap().ledger().floor().unwrap()
    };
    let cap = 10 * GIB - MEMORY_RESERVE;
    for jobs in [1, 4, 24] {
        let at = floor(ArrangementRequest::recommended(jobs, memory));
        let expected = Floor { holds: cap - GIB, beside: 0, allowance: 10 * GIB };
        assert_eq!(at, expected, "at {jobs} reader(s)");
    }
    let drawn = floor(ArrangementRequest { drawn: 3 * GIB, ..lowered_request(memory) });
    assert_eq!(drawn.holds, cap - 3 * GIB - GIB);
    // A source recommending nothing is one reader at the default budget.
    assert_eq!(floor(lowered_request(None)).holds, cap - DEFAULT_MEMORY_BUDGET);

    // Below the crossover the ceiling lends past the cap, and the floor with it.
    let small = Allowance::Stated(448 << 20);
    let below = Arrangement::resolve(&small, lowered_request(None)).unwrap();
    let one = (448u64 << 20) - MEMORY_RESERVE;
    let holds = margin_allowance(448 << 20) - one;
    assert_eq!(below.ledger().floor().unwrap().holds, holds);
    assert!(holds >= below.ledger().capacity().unwrap(), "never less than the room");

    let request = lowered_request(Some(WorkerMemory::per_worker(READER)));
    let estimate = Arrangement::resolve(&Allowance::HalfAvailable(GIB), request).unwrap();
    assert_eq!(estimate.ledger().floor().unwrap().holds, GIB - READER);
    let blind = Arrangement::resolve(&Allowance::NoneFound, request).unwrap();
    assert_eq!(blind.ledger().floor(), None, "nothing found refuses nothing");
}

/// **The floor takes off what stays beside the line as the run is carved**
/// (`docs/design/decisions.md`, "D161"): the statistics the run keeps, other
/// live scans' line charges and what the allocator retains come off what one
/// reader is left, at any count, an uncarved estimate's included, and
/// `Floor::beside` names them; a session pool's grant does not, though all
/// four lower the count and all but what the allocator retains open the
/// statistics' draw. No line the
/// ledger lends room for is refused.
#[test]
fn the_floor_takes_off_what_stays_beside_the_line() {
    const GIB: u64 = 1 << 30;
    let memory = Some(WorkerMemory::per_worker(GIB));
    let allowance = Allowance::Stated(10 * GIB);
    let resolve = |request| Arrangement::resolve(&allowance, request).unwrap();
    let bare = resolve(lowered_request(memory)).ledger().floor().unwrap();

    let (statistics, lines, retained, granted) = (GIB, 512 << 20, 320 << 20, 2 * GIB);
    let beside = ArrangementRequest { statistics, lines, retained, ..lowered_request(memory) };
    for request in [
        beside,
        ArrangementRequest { granted, ..beside },
        ArrangementRequest { jobs: Jobs::Stated(24), ..beside },
    ] {
        let arrangement = resolve(request);
        let ledger = arrangement.ledger();
        let floor = ledger.floor().unwrap();
        let beside = statistics + lines + retained;
        let expected = Floor { holds: bare.holds - beside, beside, allowance: 10 * GIB };
        assert_eq!(floor, expected, "{request:?}");
        assert_eq!(ledger.statistics(), request.held(), "the draw opens at all three");
        let lends = ledger.capacity().unwrap() - ledger.statistics();
        assert!(lends <= floor.holds, "the floor never under what the room lends a line");
    }
    let granted = resolve(ArrangementRequest { granted, ..lowered_request(memory) });
    assert_eq!(granted.ledger().floor().unwrap(), bare, "a grant is no holding");
    let fewer = resolve(lowered_request(memory)).parallelism().jobs() - 2;
    assert_eq!(granted.parallelism().jobs(), fewer, "though it lowers the count");

    // An uncarved estimate's floor takes them off its whole cap.
    let reader = Some(WorkerMemory::per_worker(READER));
    let half = Allowance::HalfAvailable(GIB);
    let request = ArrangementRequest {
        statistics: READER,
        lines: READER,
        retained: READER,
        ..lowered_request(reader)
    };
    let estimate = Arrangement::resolve(&half, request).unwrap().ledger().floor().unwrap();
    assert_eq!(estimate, Floor { holds: GIB - 4 * READER, beside: 3 * READER, allowance: GIB });
}

/// The requests the refusal's tests carve: a plain reader alone, and under
/// what the allocator retains and a cache's statistics, a mapped read's line
/// and its readers' rows, a recommending-nothing source, another drawing
/// beside it, a stated count, and a reader holding a decode.
fn refused_requests() -> [ArrangementRequest; 8] {
    let reader = Some(WorkerMemory::per_worker(READER));
    let held =
        ArrangementRequest { retained: 320 << 20, statistics: 7 << 20, ..lowered_request(reader) };
    [
        lowered_request(reader),
        held,
        ArrangementRequest { line_charge: 96 << 20, reader_charge: 2 << 20, ..held },
        lowered_request(None),
        ArrangementRequest { drawn: 100 << 20, ..lowered_request(None) },
        ArrangementRequest { jobs: Jobs::Stated(8), lines: 64 << 20, ..held },
        ArrangementRequest { jobs: Jobs::Stated(8), ..lowered_request(reader) },
        lowered_request(Some(WorkerMemory::per_worker(READER).decoding(64 << 10))),
    ]
}

/// **A floor rises with its allowance past its ramp**, every kind of it and
/// every request a refusal carves again, so the least allowance admitting a
/// charge there is a boundary a refusal halves its way back to; across the
/// ramp it falls, never under the ramp's end (`least_admitting`,
/// `docs/design/decisions.md`, "D211").
#[test]
fn a_floor_rises_with_its_allowance() {
    let kinds = [Allowance::Stated(0), Allowance::HalfAvailable(0)];
    for request in refused_requests() {
        for estimate in [false, true] {
            let request = ArrangementRequest { carve_estimate: estimate, ..request };
            for kind in &kinds {
                let uncarved = matches!(kind, Allowance::HalfAvailable(_)) && !estimate;
                let end = ramp_end(uncarved, request);
                let holds = |bytes: u64| {
                    // A floor short of the decode refuses, holding nothing.
                    let carved = Arrangement::resolve(&kind.of(bytes), request).ok();
                    carved.and_then(|carved| carved.ledger().floor()).map_or(0, |f| f.holds)
                };
                // Finely across the reserve, then coarsely across the margin's crossing.
                let fine = (0..2048u64).map(|step| step << 18);
                let coarse = (0..512u64).map(|step| (512 << 20) + (step << 24));
                let at_end = holds(end);
                let mut points: Vec<u64> = fine.chain(coarse).chain([end]).collect();
                points.sort_unstable();
                let mut last = 0;
                for bytes in points {
                    let at = holds(bytes);
                    let what = format!("{kind:?} {request:?}: {bytes} holds {at}");
                    match bytes < end {
                        true => assert!(at >= last || at >= at_end, "{what} under the ramp's end"),
                        false => assert!(at >= last || bytes == end, "{what} under {last}"),
                    }
                    last = at;
                }
            }
        }
    }
}

/// **A refusal names where its allowance came from and the least of that
/// kind whose floor holds its charge**, the run's other holdings fixed: one
/// byte less is refused, and a charge no `u64` allowance holds names none
/// (`docs/design/decisions.md`, "D211").
#[test]
fn a_refusal_names_the_least_allowance_that_reads_it() {
    let limit = MemoryLimit { bytes: 512 << 20, read_from: PathBuf::from("memory.max") };
    for (allowance, from) in [
        (Allowance::Stated(512 << 20), AllowanceFrom::Stated),
        (Allowance::Setting(512 << 20), AllowanceFrom::Setting),
        (Allowance::Limit(limit), AllowanceFrom::Limit),
        (Allowance::HalfAvailable(512 << 20), AllowanceFrom::HalfAvailable),
    ] {
        for request in refused_requests() {
            let ledger = Arrangement::resolve(&allowance, request).unwrap().ledger().clone();
            let floor = ledger.floor().unwrap();
            let needs = floor.holds + (5 << 20);
            let refused = ledger.refusal(floor, Position::in_file(4096), needs, Holding::Line);
            let pgdt_core::Error::LineOutgrowsMemory { from: named, least, .. } = refused else {
                panic!("{refused:?}");
            };
            assert_eq!(named, from);
            let least = least.expect("an allowance admits it");
            let holds = |bytes| {
                let resolved = Arrangement::resolve(&allowance.of(bytes), request).unwrap();
                resolved.ledger().floor().unwrap().holds
            };
            assert!(holds(least) >= needs, "{allowance:?} {request:?}: {least} admits");
            assert!(holds(least - 1) < needs, "{allowance:?} {request:?}: {least} is the least");
            for above in (1..64u64).map(|step| least + (step << 21)) {
                assert!(holds(above) >= needs, "{allowance:?} {request:?}: {above} admits");
            }
            assert!(
                ledger
                    .check(Position::in_file(4096), needs - 5 * (1 << 20), || Holding::Line)
                    .is_ok()
            );
            assert!(ledger.check(Position::in_file(4096), needs, || Holding::Line).is_err());
        }
        let ledger =
            Arrangement::resolve(&allowance, refused_requests()[0]).unwrap().ledger().clone();
        let floor = ledger.floor().unwrap();
        let refused = ledger.refusal(floor, Position::in_file(0), u64::MAX, Holding::Line);
        assert!(matches!(refused, pgdt_core::Error::LineOutgrowsMemory { least: None, .. }));
    }
}

/// **One reader's decode is carried whole and comes off its floor first, and
/// a floor that cannot hold it refuses the run** before a pass reads a byte,
/// naming the least allowance of its kind from which every larger one
/// admits it, every kind alike (`docs/design/decisions.md`, "D288"): below
/// one reader the budget is the cap and the decode beside it, a line is held
/// against what the decode leaves, and a source decoding nothing is never
/// refused here.
#[test]
fn a_decode_one_reader_cannot_hold_refuses_the_run() {
    const MIB: u64 = 1 << 20;
    let decoder = 64 * MIB;
    let decoding = WorkerMemory::per_worker(READER + decoder).decoding(decoder);
    let decoding = lowered_request(Some(decoding));
    let limit = MemoryLimit { bytes: 0, read_from: PathBuf::from("memory.max") };
    for (kind, from) in [
        (Allowance::Stated(0), AllowanceFrom::Stated),
        (Allowance::Setting(0), AllowanceFrom::Setting),
        (Allowance::Limit(limit), AllowanceFrom::Limit),
        (Allowance::HalfAvailable(0), AllowanceFrom::HalfAvailable),
    ] {
        let refused = Arrangement::resolve(&kind.of(64 * MIB), decoding).unwrap_err();
        let pgdt_core::Error::LineOutgrowsMemory {
            needs, holds, holding, from: named, least, ..
        } = refused
        else {
            panic!("{refused:?}");
        };
        assert_eq!((needs, holding, named), (decoder, Holding::Decoder, from), "{kind:?}");
        assert!(holds < decoder, "{kind:?}: {holds}");
        let least = least.expect("an allowance admits it");
        let carved = |bytes| Arrangement::resolve(&kind.of(bytes), decoding);
        assert!(carved(least - 1).is_err(), "{kind:?}: {least} is the least");
        for above in (0..64u64).map(|step| least + (step << 21)) {
            assert!(carved(above).is_ok(), "{kind:?}: {above} admits");
        }
        let plain = lowered_request(Some(WorkerMemory::per_worker(READER + decoder)));
        assert!(Arrangement::resolve(&kind.of(64 * MIB), plain).is_ok(), "{kind:?}: no decode");
    }

    // Under the margin's crossing the cap is short of one reader: its budget
    // is the cap with the decode beside it, and the floor what the margin's
    // ceiling leaves past both.
    let shrinks = 200 * MIB;
    let memory = WorkerMemory::per_worker(shrinks + 16 * MIB).decoding(16 * MIB);
    let allowance = Allowance::Stated(512 * MIB);
    let one = Arrangement::resolve(&allowance, lowered_request(Some(memory))).unwrap();
    let cap = 512 * MIB - MEMORY_RESERVE;
    assert!(cap < shrinks, "the cap is short of what one reader can shrink");
    assert_eq!(one.parallelism(), Parallelism::workers(1, cap + 16 * MIB), "the decode unclamped");
    let floor = one.ledger().floor().unwrap();
    assert_eq!(floor.holds, margin_allowance(512 * MIB) - cap - 16 * MIB, "the decode off it");
}

/// **Every clone of an arrangement shares its ledger**: one run's.
#[test]
fn a_clone_shares_its_ledger() {
    let allowance = Allowance::Stated(1 << 30);
    let arrangement = Arrangement::resolve(&allowance, lowered_request(None)).unwrap();
    let clone = arrangement.clone();
    let mut holder = clone.ledger().holder();
    let admitted = futures::FutureExt::now_or_never(
        holder.draw(Position::in_file(0), NonZeroU64::new(1 << 20).expect("a nonzero charge")),
    );
    assert_eq!(admitted, Some(crate::Admission::Held));
    assert_eq!(arrangement.ledger().drawn(), 1 << 20);
}

/// **A replay's batch span is carved with its readers**
/// (`docs/design/decisions.md`, "D84"): the count solved with each reader at
/// the span's floor, the budget rising toward its ceiling at that count, the
/// whole of it where the allowance affords it and the margin's ceiling where
/// it does not, so a replay seats its count at narrowed spans rather than
/// fewer readers at whole ones; an uncarved estimate's cap and the default
/// budget bound it alike; a stated count keeps its count and budget; and a
/// span of zero, a mapping pass's, moves nothing.
#[test]
fn a_replay_s_span_is_carved_at_its_floor_and_rises_toward_its_ceiling() {
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    let memory = Some(WorkerMemory::per_worker(MIB));
    let span = BatchSpan::new(MIB, 64 * MIB);
    let replay = ArrangementRequest { span, ..ArrangementRequest::recommended(32, memory) };
    let carve = |allowance: &Allowance, request| Arrangement::resolve(allowance, request).unwrap();

    let roomy = carve(&Allowance::Stated(64 * GIB), replay).parallelism();
    assert_eq!(roomy, Parallelism::workers(32, 32 * 65 * MIB), "every span whole");
    assert_eq!(span.derived(WorkerMemory::per_worker(MIB), roomy), 64 * MIB);
    let bare = ArrangementRequest::recommended(32, memory);
    let mapping = carve(&Allowance::Stated(64 * GIB), bare).parallelism();
    assert_eq!(mapping, Parallelism::workers(32, 32 * MIB), "no span, no batch to carve");

    let tight = Allowance::Stated(GIB);
    let cut = carve(&tight, replay);
    let room = margin_allowance(GIB).min(GIB - MEMORY_RESERVE);
    assert_eq!(cut.parallelism(), Parallelism::workers(32, room), "the count kept, spans narrowed");
    let narrowed = span.derived(WorkerMemory::per_worker(MIB), cut.parallelism());
    assert!(MIB < narrowed && narrowed < 64 * MIB, "between the floor and the ceiling");
    assert!(32 * (MIB + narrowed) <= room, "the narrowed spans inside the budget");
    let stated = ArrangementRequest { jobs: Jobs::Stated(32), ..replay };
    assert_eq!(carve(&tight, stated).parallelism(), cut.parallelism());

    let half = carve(&Allowance::HalfAvailable(GIB), replay).parallelism();
    assert_eq!(half, Parallelism::workers(32, GIB), "the estimate's cap bounds the rise");
    let blind = ArrangementRequest { carve_estimate: true, ..replay };
    let blind = carve(&Allowance::NoneFound, blind).parallelism();
    assert_eq!(blind, Parallelism::workers(32, DEFAULT_MEMORY_BUDGET));
}

/// **A parked reader is credited what it gives back**: a plain mapping
/// pass's reader the chunk it holds, and a replay's sub-stream that chunk and
/// the span the budget pays its batch (`docs/design/decisions.md`, "D162",
/// "D163"); and one reader's line is left the allowance short of its span
/// ("D161").
#[test]
fn a_park_is_credited_the_chunk_and_the_span_and_the_floor_holds_the_span() {
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    let chunk = WorkerMemory::per_worker(MIB);
    let span = BatchSpan::new(MIB, 64 * MIB);
    let allowance = Allowance::Stated(GIB);
    let mapping =
        Arrangement::resolve(&allowance, ArrangementRequest::recommended(8, Some(chunk))).unwrap();
    assert_eq!(mapping.ledger().credit(1), MIB);
    assert_eq!(mapping.ledger().credit(3), 3 * MIB);

    let request = ArrangementRequest { span, ..ArrangementRequest::recommended(32, Some(chunk)) };
    let replay = Arrangement::resolve(&allowance, request).unwrap();
    let narrowed = span.derived(chunk, replay.parallelism());
    assert_eq!(replay.ledger().credit(1), MIB + narrowed);
    assert_eq!(replay.ledger().credit(2), 2 * (MIB + narrowed));

    let one = |span| {
        let request = ArrangementRequest { span, ..lowered_request(Some(chunk)) };
        Arrangement::resolve(&allowance, request).unwrap().ledger().floor().unwrap().holds
    };
    assert_eq!(one(span) + 64 * MIB, one(BatchSpan::default()), "one reader's span off its line");
}
