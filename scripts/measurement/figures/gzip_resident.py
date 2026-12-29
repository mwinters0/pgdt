"""`gzip-resident`: a gzip parse's peak resident set by worker count, over a first pass, gathering
statistics or not, a file walked at open and a finished index, each against the charge the budget
rule billed it."""

from __future__ import annotations

from typing import Mapping
from typing import TYPE_CHECKING

from measurement import formatting
from measurement import frame_charge
from measurement import gating
from measurement import gzip_charge
from measurement import inputs
from measurement import memory_model
from measurement import runspec
from measurement import shapes
from measurement import staging
from measurement.figures import gate_table
from measurement.figures import prose
from measurement.figures import zstd_resident

if TYPE_CHECKING:
    from measurement.timing import Session


#: The limit leg, the first pass's falsifier, by name.
GZIP_LIMIT_LEG = shapes.GZIP_RSS_LEGS[1][0]

#: How far past the speculation limit's ratio the limit leg's member must
#: pack, plaintext over compressed bytes, before a sitting reads it
#: (`gzip_limit_ratio_problem`): a quarter, fixed before the sitting, so a
#: reach packing looser than the file's mean still inflates to the limit.
GZIP_LIMIT_ROOM = 1.25


def gzip_limit_ratio_problem(plaintext: int, packed: int) -> str | None:
    """Why a limit leg of `packed` compressed bytes over `plaintext` bytes
    fills no task's charge, or `None`: its mean ratio must exceed what a reach
    of `GZIP_REACH` needs to inflate to `GZIP_SPECULATION_LIMIT` by
    `GZIP_LIMIT_ROOM`.

    `plaintext` is the length of the dump the member was generated from,
    which the member's own plaintext keeps to within one run of rows
    (`generate_repeated_rows.py`)."""
    need = gzip_charge.GZIP_SPECULATION_LIMIT / gzip_charge.GZIP_REACH * GZIP_LIMIT_ROOM
    if packed <= 0 or plaintext / packed < need:
        ratio = plaintext / packed if packed > 0 else 0.0
        return (
            f"the limit leg packs {ratio:.2f} : 1, and a reach fills the speculation limit "
            f"with room only past {need:.2f} : 1, so its first pass fills no task's charge: "
            "move `generate_repeated_rows.REPEAT`"
        )
    return None


def leg_specs(leg: str, label: str, kind: str) -> dict[int, runspec.RunSpec]:
    """One leg of `shapes.GZIP_RSS_LEGS` at each count, its family its kind's."""
    family = shapes.GZIP_RSS_FAMILIES[kind]
    return {
        jobs: runspec.RunSpec("pgdt", leg, f"{family}{jobs}", "warm-parallel", f"{label}, {jobs}j")
        for jobs in shapes.GZIP_RSS_JOBS
    }


def _gzip_rss_specs() -> list[runspec.RunSpec]:
    return [spec for leg in shapes.GZIP_RSS_LEGS for spec in leg_specs(*leg).values()]


def leg_problems(
    spec: runspec.RunSpec, kind: str, jobs: int, billed: int, report: Mapping[str, str]
) -> list[str]:
    """Why a first `parse`'s leg is not the arrangement its row names: it must
    resolve its count, bill what the mirror charges, `billed`, and open a first
    pass over one member and none over BGZF."""
    problems = []
    if report.get("resolved_jobs") != str(jobs):
        problems.append(
            f"{spec.label}: the run resolved {report.get('resolved_jobs', 'no')} worker(s) "
            f"where the row states {jobs}"
        )
    if report.get("resolved_budget") != str(billed):
        problems.append(
            f"{spec.label}: the run billed {report.get('resolved_budget', 'nothing')} byte(s) "
            f"where the mirror charges {billed}, so the mirror is not the library's charge"
        )
    if kind in shapes.GZIP_PASS_KINDS and "first_pass_workers" not in report:
        problems.append(f"{spec.label}: the run opened no first pass")
    if kind == "walked" and "first_pass_workers" in report:
        problems.append(f"{spec.label}: a BGZF file was read by a first pass, not walked")
    return problems


def indexed_parcel(
    leg: str, specs: Mapping[int, runspec.RunSpec], reported: Mapping[runspec.RunSpec, Mapping[str, str]]
) -> tuple[int, list[str]]:
    """The largest parcel of the indexed leg's file, read off its runs' own
    bills, and why its cells cannot be read: each must be the strict parse its
    row names (`zstd_resident.strict_cell_problems`), and every count's bill
    solve to one parcel of the file (`frame_charge.parcel_problem`), which is
    what holds the mirror's other terms to the library's."""
    problems = [
        problem
        for jobs, spec in specs.items()
        for problem in zstd_resident.strict_cell_problems(spec, jobs, reported[spec])
    ]
    if problems:
        return 0, problems
    solved = {
        jobs: frame_charge.solved_parcel(
            int(reported[spec]["cli_resolved_budget"]), jobs, gzip_charge.GZIP_PALLET_DECODE
        )
        for jobs, spec in specs.items()
    }
    if problem := frame_charge.parcel_problem(solved, gzip_charge.LIBRARY_GZIP_SPACING, "gzip"):
        return 0, [f"`{leg}`'s parcel path: {problem}"]
    return int(solved[min(solved)]), []


def run_gzip_resident(session: Session) -> str:
    """Peak resident set of `pgdt parse` over gzip at three worker counts,
    each cell's worst rep read against the charge the budget rule billed it.

    **What is under test is `MEMORY_UNPOOLED_BOUND`, read off `.xz` alone**
    (`docs/design/decisions.md`, "D3"). The bound
    is what `margin_allowance` predicts a count's resident with above its
    charge, so a gzip decoder or first pass holding more outside its charge
    than liblzma's does gets a correct charge and an optimistic prediction —
    a kill at a large limit rather than an error. Each cell is asked
    `charge_fault`'s three lines with its own bill, so the verdict is
    `reserve`'s, band for band (`charge_verdict`).

    **What would falsify it**, written before any reading: a cell whose
    unnamed remainder exceeds `MEMORY_UNPOOLED_BOUND` (the bound is wrong for
    gzip, and the sitting re-derives it) or `MEMORY_RESERVE` (the rule does
    not hold for gzip); or an over-bill — a cell holding less than it was
    charged, which on a first-pass leg names the speculation limit, most of
    a task's charge (`gzip_task_bytes`). The secant
    between the two upper counts states what each added worker held against
    what it was charged, a task and its reader, which is that pricing; it is a
    secant over two counts, not a fit.

    **What would falsify a task's charge as a bound** is the limit leg's
    secant: each added worker holding more than `Reaches::task_bytes` and a
    read on a member whose reaches fill the limit, an under-bill that admits
    workers a container then kills (D124). The secant table says, leg by
    leg, whether a worker held past its charge. The limit leg is refused
    before any leg is read unless its member packs past the limit's ratio
    (`gzip_limit_ratio_problem`), a leg filling no term being no falsifier.

    **The bill is mirrored and then held to the run's own**: each leg's
    `scan started` line states the budget its stated count spends, which at a
    count the allowance affords is the charge, so a mirror that has drifted
    from the library refuses the figure rather than reading a remainder off a
    stale bill. A first-pass leg must say it opened a first pass, and a BGZF
    leg must not — a BGZF file read by a first pass is a walk that did not run.
    **The indexed leg** is one member's file read over its finished index, a
    strict parse over the cache an untimed metadata-level parse wrote in the
    same container, as `zstd-resident`'s parcel cells are. Its largest parcel
    is no constant, so its bill is the run's own, refused unless every count
    solves to one parcel near the spacing (`indexed_parcel`).
    **The gathering legs** are the two members' first passes at a default
    parse's statistics level, the level at which a second reader has work to
    share. What the statistics hold is in no worker's bill: the run draws them
    from what its bill leaves of the allowance, so they stand in the remainder,
    and a remainder past the bound there names them before it names a decoder
    (`runs/51.1-instrument/trial.log`, `statistics held`).
    A `--dry-run` writes no such line, so its stand-in reports the mirror's own
    bill (`stand_ins.gzip_resident`): it rehearses every division, the check
    against the library's bill excepted.

    **Three reps**, as `parallel-peak-rss` takes: a peak is a maximum, steady
    across reps, and the reps are there to catch an outlier.
    """
    figure = "gzip-resident"
    limit_leg = GZIP_LIMIT_LEG
    packed = session.input_size(limit_leg, "warm-parallel")
    plaintext = session.input_size(inputs.INPUTS[limit_leg].derives_from, "warm-parallel")
    ratio_problem = gzip_limit_ratio_problem(plaintext, packed)
    if ratio_problem:
        raise RuntimeError(f"{figure} cannot read its limit leg: {ratio_problem}")
    specs = _gzip_rss_specs()
    # Every leg's gate twin beside it, as `parallel-peak-rss` pairs them: this
    # figure's resident against `GZPASS_MEMORY` is a gate reading too.
    gate = [gating.gate_twin(spec) for spec in specs]
    paired = [leg for pair in zip(specs, gate) for leg in pair]
    to_sweep = [s for s in paired if not session.has(figure, s)]
    session.build_before_sweep(to_sweep)
    stored = {
        leg: staging.file_size(session.cfg, session.input_path(leg, "warm-parallel"), leg)
        for leg in dict.fromkeys(leg for leg, _, _ in shapes.GZIP_RSS_LEGS)
    }
    legs = [(leg, label, kind, leg_specs(leg, label, kind)) for leg, label, kind in shapes.GZIP_RSS_LEGS]

    def billed_legs() -> tuple[dict[runspec.RunSpec, tuple[int, int]], int]:
        """Every leg's `(billed, pool)` and the indexed file's largest parcel,
        refused where a leg is not the arrangement its row names."""
        reported = {spec: session.reported.get(spec.key(figure), {}) for spec in specs}
        bills: dict[runspec.RunSpec, tuple[int, int]] = {}
        problems, parcel = [], 0
        for leg, _, kind, by_jobs in legs:
            if kind == "indexed":
                parcel, why = indexed_parcel(leg, by_jobs, reported)
                problems.extend(why)
                for jobs, spec in by_jobs.items():
                    bills[spec] = (
                        gzip_charge.gzip_parcel_charge(parcel, jobs),
                        memory_model.pool_bytes(parcel, jobs),
                    )
                continue
            for jobs, spec in by_jobs.items():
                bills[spec] = gzip_charge.gzip_leg_charge(kind, jobs, stored[leg])
                problems.extend(leg_problems(spec, kind, jobs, bills[spec][0], reported[spec]))
        if problems:
            raise RuntimeError(f"{figure} cannot read its legs: " + "; ".join(problems))
        return bills, parcel

    # Every leg is in the one sweep, so what is read is always all of them.
    session.sweep(figure, to_sweep, session.cfg.reps(3), lambda _legs: billed_legs())
    bills, parcel = billed_legs()
    reported = {spec: session.reported.get(spec.key(figure), {}) for spec in specs}
    held_worst = {spec: max(session.get_rss(figure, spec)) * 1024 for spec in specs}

    rows = []
    for jobs in shapes.GZIP_RSS_JOBS:
        cells = [str(jobs) + (" *(serial)*" if jobs == shapes.PARALLEL_BASELINE else "")]
        for _, _, _, by_jobs in legs:
            values, serial = (session.get_rss(figure, by_jobs[n]) for n in (jobs, shapes.GZIP_RSS_JOBS[0]))
            delta = formatting.median(values) - formatting.median(serial)
            cells.append(
                formatting.fmt_mib_median_spread(values)
                + ("" if jobs == shapes.GZIP_RSS_JOBS[0] else f" · {formatting.fmt_rss_delta(delta)}")
            )
        rows.append(cells)
    table = formatting.md_table(["`--jobs`", *(label for _, label, _ in shapes.GZIP_RSS_LEGS)], rows)

    model_rows, model_faults, model_unnamed = [], [], []
    for _, label, kind, by_jobs in legs:
        for jobs, spec in by_jobs.items():
            billed, pool = bills[spec]
            held = held_worst[spec]
            fault = memory_model.charge_fault(billed, pool, jobs, held)
            model_unnamed.append(held - billed)
            if fault:
                model_faults.append((fault, f"- **{label}** at `--jobs {jobs}`: {fault.text}"))
            ran = f" · {reported[spec]['first_pass_workers']} ran" if kind in shapes.GZIP_PASS_KINDS else ""
            workers = f"{jobs}{ran}"
            model_rows.append(
                [
                    f"{label}, `--jobs {jobs}`",
                    workers,
                    formatting._fmt_budget_bytes(billed),
                    formatting._fmt_budget_bytes(pool) if pool else "—",
                    formatting.fmt_mib(held / 1024),
                    formatting._fmt_budget_bytes(held - billed),
                    "met" if fault is None else f"**{fault.band}**",
                ]
            )
    model_table = formatting.md_table(
        [
            "Leg",
            "Workers",
            "Billed",
            "of which pool list",
            "Worst rep held",
            "Unnamed",
            "Criterion",
        ],
        model_rows,
    )
    verdict = memory_model.charge_verdict(
        model_faults,
        model_unnamed,
        len(model_rows),
        nowhere="**The model was evaluated at no cell.**",
    )

    low, high = shapes.GZIP_RSS_JOBS[-2], shapes.GZIP_RSS_JOBS[-1]
    secants = []
    for _, label, _, by_jobs in legs:
        added = high - low
        held_each = (held_worst[by_jobs[high]] - held_worst[by_jobs[low]]) / added
        billed_each = (bills[by_jobs[high]][0] - bills[by_jobs[low]][0]) / added
        past = held_each - billed_each
        secants.append(
            [
                label,
                formatting._fmt_budget_bytes(held_each),
                formatting._fmt_budget_bytes(billed_each),
                f"**past it by {formatting._fmt_budget_bytes(past)}**" if past > 0 else "within it",
            ]
        )
    secant_table = formatting.md_table(
        [
            "Leg",
            f"Held a worker, `--jobs {low}` → `{high}`",
            "Charged a worker",
            "Against the charge",
        ],
        secants,
    )

    sizes = "\n".join(
        f"- {label}: `{leg}`, {formatting._fmt_bytes(stored[leg])} compressed"
        + (
            f", {plaintext / packed:.2f} : 1 against the {formatting._fmt_bytes(plaintext)} it was "
            "generated from"
            if leg == limit_leg
            else ""
        )
        for leg, label, _, _ in legs
    )
    return (
        table
        + "\n\nEach cell is peak resident set, and the change from that leg's own one-job row. "
        f"Every row states `--memory {memory_model.stated_allowance(shapes.GZPASS_BUDGET)}`, as "
        f"`gzip-first-pass`'s do, in {prose.container(session, 'which the stated allowance alone outgrows')}; "
        "every count is one "
        "the allowance affords, which each run itself states. **A "
        "single member's `parse` is its first pass**: no cache precedes it, so it inflates "
        "the file while it builds the index, its inflate run ahead "
        "on the workers the count affords. **A gathering leg** is that pass "
        f"stating `{shapes.GATHER_STATISTICS}`, as a default `parse` gathers, where every other leg "
        "gathers none. **The BGZF file's is a parcel "
        "path**: walked at open, it is read in whole parcels by every reader, as an `.xz` file "
        "is. **The indexed leg is the first leg's file read again by its finished index**: a strict "
        "`parse` over the complete cache an untimed metadata-level `parse` wrote in the same "
        "container, every parcel re-read through the parcel cache. The first and the BGZF leg are "
        "`control` at `pg_dump`'s level 6, through one zlib; **the limit leg** is `control`'s rows repeated in runs, deflated the same way, "
        "so it packs past the ratio at which a reach inflates to the speculation limit and "
        "fills the plaintext terms of a task's charge (`generate_repeated_rows.py`).\n\n"
        + sizes
        + "\n\n**The charge against what was held**, cell by cell, read against "
        "`reserve`'s three lines: the unnamed remainder must be **non-negative** — a "
        "negative one is an over-bill — and is read against "
        f"**`MEMORY_UNPOOLED_BOUND`** ({formatting._fmt_budget_bytes(memory_model.LIBRARY_MEMORY_UNPOOLED_BOUND)}), "
        "above which the **bound** is wrong for gzip, and "
        f"**`MEMORY_RESERVE`** ({formatting._fmt_budget_bytes(memory_model.LIBRARY_MEMORY_RESERVE)}), above which the "
        "**rule** is. The `Criterion` column names the band. **A first-pass cell is billed "
        "the pass once, with no pool**: its two decodes and "
        f"skip scratch ({formatting._fmt_budget_bytes(gzip_charge.gzip_pass_bytes())}), and for each worker past "
        "the first a read and a task's charge "
        f"({formatting._fmt_budget_bytes(gzip_charge.gzip_task_bytes())}, six speculation limits of it), with what the "
        "frontier takes of theirs beside "
        f"({formatting._fmt_budget_bytes(gzip_charge.gzip_taking_bytes())}); its "
        "`Workers` column says how many the pass ran — the frontier and the tasks ahead. **A "
        "gathering cell is billed the parcels it keeps ahead too**, "
        f"{gzip_charge.PARCELS_AHEAD} and one a reader of "
        f"{formatting._fmt_budget_bytes(gzip_charge.FIRST_PASS_PARCEL_SLOT)}, one worker then being a reader and no "
        "task; its statistics are charged to their own account and not "
        "to a worker, so what they held is in its `Unnamed`. "
        "**A BGZF cell is billed as an `.xz` one is**, a reader its "
        f"{formatting._fmt_budget_bytes(gzip_charge.bgzf_pallet())} parcel, the scan's chunk and gzip's pulling "
        f"footprint ({formatting._fmt_budget_bytes(gzip_charge.gzip_parcel_reader_bytes(gzip_charge.bgzf_pallet()))} in all), and "
        "the readers together the pool's retention list, **and an indexed one alike**, over its "
        f"file's largest parcel, {formatting._fmt_budget_bytes(parcel)}, which every count's bill solves "
        "to. Each bill is the one the run itself states:\n\n"
        + model_table
        + "\n\n"
        + verdict
        + "\n\n**What each added worker held, against what it was charged**, the secant "
        f"between `--jobs {low}` and `--jobs {high}` over the worst reps: two counts, so a "
        "difference the axis measured and not a fit. On a first-pass leg it is what a task "
        "ahead and its reader hold against `Reaches::task_bytes` and that reader's own, the first pricing the speculation limit no "
        "leg varies, and on the limit leg a worker held past it is an under-bill; on the "
        "parcel-path legs, a reader's charge and the parcel its pool grows by above "
        "`POOL_DEPTH`:\n\n"
        + secant_table
        + "\n\nPer-rep readings (peak RSS):\n"
        + "\n".join(
            f"- {spec.label}: "
            + ", ".join(formatting.fmt_mib(v) for v in session.get_rss(figure, spec))
            for spec in (*specs, *(g for g in gate if session.has(figure, g)))
        )
        + "\n\n"
        + gate_table.gate_section(
            session,
            figure,
            [(spec.label, spec, shapes.GZPASS_BUDGET + shapes.PARALLEL_HEADROOM) for spec in specs],
        )
    )
