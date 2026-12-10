"""`zstd-resident`: a zstd or lz4 parse's peak resident set, its first pass at one worker and its
block path by reader count, each against the charge the budget rule billed it."""

from __future__ import annotations

from typing import Mapping
from typing import TYPE_CHECKING

import contained

from measurement import formatting
from measurement import frame_charge
from measurement import gating
from measurement import inputs
from measurement import memory_model
from measurement import runspec
from measurement import shapes
from measurement.figures import gate_table
from measurement.figures import prose

if TYPE_CHECKING:
    from measurement.timing import Session


FIGURE = "zstd-resident"

#: The regime every leg reads in: a resident reading is no device's.
REGIME = "warm-parallel"

#: The `long` frame's input, whose block cells run in their own container
#: and whose first pass alone is also read resumed.
LONG_INPUT = "control_zst_long"

#: The legs billed a first pass at one worker: a pass from the frame's start,
#: and one resumed inside it.
PASS_LEGS = (shapes.ZRSS_PASS, shapes.ZRSS_RESUMED)

#: Reps a leg, as `gzip-resident` takes: a peak is a maximum, steady across
#: reps, and the reps are there to catch an outlier.
REPS = 3


def frame_of(name: str) -> str:
    """The `generate_frame_input` frame input `name` is written as."""
    args = inputs.INPUTS[name].args
    return args[args.index("--codec") + 1]


def codec_of(name: str) -> str:
    """`zstd` or `lz4`, the codec input `name` is read through."""
    return "zstd" if frame_of(name).startswith("zstd") else "lz4"


def block_cells(name: str) -> tuple[str, tuple[int, ...], str | None]:
    """Input `name`'s block-path family, its counts, and the container its
    cells state (`RunSpec.memory`), `None` being the figure's own."""
    if name == LONG_INPUT:
        return shapes.ZRSS_LONG, shapes.ZRSS_LONG_JOBS, shapes.ZRSS_LONG_MEMORY
    return shapes.ZRSS_BLOCK, shapes.ZRSS_BLOCK_JOBS, None


def zstd_rss_specs() -> list[runspec.RunSpec]:
    """Every leg, file by file: its first pass, the `long` frame's resumed
    too, then its block path at each count."""
    specs = []
    for name, label in shapes.ZRSS_FILES:
        specs.append(runspec.RunSpec("pgdt", name, shapes.ZRSS_PASS, REGIME, f"{label}, first pass"))
        if name == LONG_INPUT:
            specs.append(
                runspec.RunSpec("pgdt", name, shapes.ZRSS_RESUMED, REGIME, f"{label}, resumed pass")
            )
        family, counts, memory = block_cells(name)
        specs.extend(
            runspec.RunSpec(
                "pgdt", name, f"{family}{jobs}", REGIME, f"{label}, block path, {jobs}j", memory=memory
            )
            for jobs in counts
        )
    return specs


def jobs_of(spec: runspec.RunSpec) -> int:
    """The count a leg states: one for a first pass, resumed or not, its
    family's suffix for a block cell."""
    if spec.command in PASS_LEGS:
        return shapes.SWEEP_JOBS
    return int(spec.command.rpartition("-")[2])


def long_units_problem(plaintext: int) -> str | None:
    """Why the `long` input, of `plaintext` bytes, does not hold a whole unit
    for every unit its widest cell's pool is billed, or `None`: its whole
    units, at the spacing its frame's declared window gives, must be at least
    `ZRSS_LONG_JOBS`' widest count plus `POOL_DEPTH` − 1, so no billed unit
    goes unheld and reads as an over-bill (spec, "What a resident reading
    must show")."""
    spacing = frame_charge.frame_terms(frame_of(LONG_INPUT)).spacing
    need = max(shapes.ZRSS_LONG_JOBS) + memory_model.LIBRARY_POOL_DEPTH - 1
    whole = plaintext // spacing
    if whole < need:
        return (
            f"`{inputs.INPUTS[LONG_INPUT].derives_from}` holds {whole} whole unit(s) of "
            f"{spacing} bytes, where `--jobs {max(shapes.ZRSS_LONG_JOBS)}`'s pool bills {need}: "
            "move `inputs.ZSTD_LONG_UNITS`"
        )
    return None


def long_allowance_problem() -> str | None:
    """Why the `long` cells' allowance cannot hold their widest count, or
    their container their allowance, or `None`: the mirror's charge at
    `ZRSS_LONG_JOBS`' widest count over a unit at its most must fit the
    margin's ceiling (`margin_allowance`) and the cap route, and
    `ZRSS_LONG_MEMORY` must hold the allowance. The container's own ceiling
    is `memory_preflight`'s, a declared `leg_memory`.

    **A necessary condition, not the resolution**: `pgdt`'s retained bound
    and a reader's line term come off the margin's ceiling besides, so the
    sitting's own bill and `scan arrangement` line are what refuse a count
    that resolved lower (`cell_problems`)."""
    terms = frame_charge.frame_terms(frame_of(LONG_INPUT))
    unit = terms.spacing + frame_charge.UNIT_PAST_SPACING["zstd"]
    jobs = max(shapes.ZRSS_LONG_JOBS)
    charge = frame_charge.frame_block_charge(unit, terms.unit_decode, jobs)
    allowance = memory_model.stated_allowance(shapes.ZRSS_LONG_BUDGET)
    margin = (
        allowance // 100 * (100 - memory_model.LIBRARY_MEMORY_MARGIN_PERCENT)
        - memory_model.LIBRARY_MEMORY_UNPOOLED_BOUND
    )
    if charge > min(margin, shapes.ZRSS_LONG_BUDGET):
        return (
            f"`--jobs {jobs}` over a `long` unit is charged {charge} bytes, past the "
            f"{min(margin, shapes.ZRSS_LONG_BUDGET)} its allowance of {allowance} leaves: move "
            "`shapes.ZRSS_LONG_BUDGET`"
        )
    if contained.size_bytes(shapes.ZRSS_LONG_MEMORY) < allowance:
        return (
            f"the `long` cells' {shapes.ZRSS_LONG_MEMORY} container does not hold their "
            f"allowance of {allowance} bytes"
        )
    return None


def cell_problems(
    specs: list[runspec.RunSpec], reported: Mapping[runspec.RunSpec, Mapping[str, str]]
) -> list[str]:
    """Why a sitting's legs are not the arrangements the figure names, keyed
    by spec (each leg's `Session.reported`).

    A first pass must resolve one worker and bill the mirror's pass, and say
    it opened a serial pass; a resumed one must also say it resumed, and
    from a checkpoint past the frame's start, whose decode resumes with a
    window. A block cell must state its count, open no first
    pass, check at least one block, run every reader it was billed
    (`scan arrangement`'s silence), and bill a charge whose unit each count
    of its file solves to alike (`frame_charge.unit_problem`).

    **A count the allowance lowers is refused by the last two, not the
    first**: the CLI's line names the stated count beside the lowered count's
    bill, and the leader says how many it ran
    (`runs/p18.7.4-probe/trial-long.txt`, `--jobs 4` over a `long` frame)."""
    problems = []
    solved: dict[str, dict[int, float]] = {}
    for spec in specs:
        report = reported.get(spec, {})
        jobs = jobs_of(spec)
        terms = frame_charge.frame_terms(frame_of(spec.input))
        if spec.command in PASS_LEGS:
            billed = frame_charge.frame_first_pass_charge(jobs, terms.pass_bytes)
            if report.get("resolved_jobs") != str(jobs):
                problems.append(
                    f"{spec.label}: the run resolved {report.get('resolved_jobs', 'no')} worker(s) "
                    f"where the row states {jobs}"
                )
            if report.get("resolved_budget") != str(billed):
                problems.append(
                    f"{spec.label}: the run billed {report.get('resolved_budget', 'nothing')} "
                    f"byte(s) where the mirror charges {billed}, so the mirror is not the "
                    "library's charge"
                )
            if report.get("first_pass_workers") != "1":
                problems.append(f"{spec.label}: the run opened no serial first pass")
            resumed_at = report.get("first_pass_checkpoint")
            if spec.command == shapes.ZRSS_PASS and resumed_at is not None:
                problems.append(f"{spec.label}: the run resumed a pass at checkpoint {resumed_at}")
            if spec.command == shapes.ZRSS_RESUMED and resumed_at is None:
                problems.append(f"{spec.label}: the run resumed no first pass")
            if spec.command == shapes.ZRSS_RESUMED and resumed_at == "0":
                problems.append(
                    f"{spec.label}: the run resumed at checkpoint 0, the frame's start, so its "
                    "builder was stopped before it placed a window"
                )
            continue
        if report.get("cli_resolved_jobs") != str(jobs):
            problems.append(
                f"{spec.label}: the run resolved {report.get('cli_resolved_jobs', 'no')} "
                f"reader(s) where the row states {jobs}"
            )
        if "first_pass_workers" in report:
            problems.append(f"{spec.label}: the strict parse opened a first pass, not the indexed file")
        if int(report.get("checked_blocks", "0")) < 1:
            problems.append(f"{spec.label}: the strict parse checked no block, so it read nothing")
        if "arranged_jobs" in report:
            problems.append(
                f"{spec.label}: the leader ran {report['arranged_jobs']} reader(s) of the "
                f"{report.get('arranged_asked', jobs)} billed, so the pool it was billed went unheld"
            )
        if "cli_resolved_budget" in report:
            budget = int(report["cli_resolved_budget"])
            solved.setdefault(spec.input, {})[jobs] = frame_charge.solved_unit(
                budget, jobs, terms.unit_decode
            )
        else:
            problems.append(f"{spec.label}: the run stated no budget")
    for name, by_jobs in solved.items():
        problem = frame_charge.unit_problem(
            by_jobs, frame_charge.frame_terms(frame_of(name)).spacing, codec_of(name)
        )
        if problem:
            problems.append(f"`{name}`'s block path: {problem}")
    return problems


def leg_bill(spec: runspec.RunSpec, report: Mapping[str, str]) -> tuple[int, int]:
    """`(billed, pool)` for one checked leg: a first pass's mirrored bill and
    no pool, or a block cell's stated bill and the pool over the unit it
    solves to."""
    jobs = jobs_of(spec)
    terms = frame_charge.frame_terms(frame_of(spec.input))
    if spec.command in PASS_LEGS:
        return frame_charge.frame_first_pass_charge(jobs, terms.pass_bytes), 0
    billed = int(report["cli_resolved_budget"])
    unit = int(frame_charge.solved_unit(billed, jobs, terms.unit_decode))
    return billed, memory_model.pool_bytes(unit, jobs)


def gate_limit(spec: runspec.RunSpec) -> int:
    """The container a leg's gate reading is read against: its own, or the
    figure's, `GZPASS_BUDGET` and `PARALLEL_HEADROOM`."""
    if spec.memory is not None:
        return contained.size_bytes(spec.memory)
    return shapes.GZPASS_BUDGET + shapes.PARALLEL_HEADROOM


def run_zstd_resident(session: Session) -> str:
    """Peak resident set of `pgdt parse` over a zstd or lz4 file, each cell's
    worst rep read against the charge the budget rule billed it: each file's
    first pass at one worker, the `long` frame's resumed inside it besides,
    and its block path, a strict parse over the cache an untimed default
    parse wrote, at each count its file is read at.

    **What is under test is `MEMORY_UNPOOLED_BOUND`, read off `.xz` alone**
    (`docs/design/decisions.md`, "D3"), and each decoder's charge: libzstd's
    and `lz4_flex`'s, and this side's blocks and windows, retain past their
    charge with a correct-looking bill and an optimistic prediction, a kill at
    a large limit rather than an error. Each cell is asked `charge_fault`'s
    three lines with its own bill, `reserve`'s verdict band for band.

    **What would falsify it**, written before any reading: a cell whose
    unnamed remainder exceeds `MEMORY_UNPOOLED_BOUND` (the bound is wrong for
    these decoders, and the sitting re-derives it) or `MEMORY_RESERVE` (the
    rule does not hold for them); or an over-bill, a cell holding less than
    it was charged. The secant between a file's two upper counts states what
    each added reader held against its charge: on the lz4 CLI's 4 MiB blocks
    what `lz4_flex` and this side's buffers retain past a block's stored
    bytes and plaintext; on the `long` frame the widest charge's.

    **The bill is held to the run's own.** A first pass's `scan started`
    states the budget its count spends, the mirror's pass a worker, and a
    block cell's `resolved the arrangement` its charge, whose one unstated
    term, the largest unit, every count of one file must solve to alike
    (`frame_charge.unit_problem`), so a drifted mirror refuses the figure
    rather than reading a remainder off a stale bill. The `long` input is
    refused before any leg is read unless it holds a whole unit for every one
    its widest pool is billed (`long_units_problem`), and a `--jobs 3` that
    resolves lower refuses it at the sitting (`cell_problems`), as does a
    resumed pass whose started line names checkpoint 0, its builder stopped
    before a window was placed (`shapes.ZRSS_RESUMED`). A `--dry-run` writes no such
    line, so its stand-in reports the mirror's bill over a unit at the
    spacing (`stand_ins.zstd_resident`).

    **Every leg is read on the gate's build too** (`gating.gate_twin`), as
    `gzip-resident`'s are, its container the contract under test."""
    # Generated here rather than by its group's staging, so a short file is
    # refused before the first leg rather than after the first group's.
    plaintext = session.generated_size(inputs.INPUTS[LONG_INPUT].derives_from)
    for problem in (long_units_problem(plaintext), long_allowance_problem()):
        if problem:
            raise RuntimeError(f"{FIGURE} cannot read its `long` cells: {problem}")
    specs = zstd_rss_specs()
    gate = [gating.gate_twin(spec) for spec in specs]
    paired = [leg for pair in zip(specs, gate) for leg in pair]
    to_sweep = [s for s in paired if not session.has(FIGURE, s)]
    session.build_before_sweep(to_sweep)
    session.sweep(FIGURE, to_sweep, session.cfg.reps(REPS))

    reported = {spec: session.reported.get(spec.key(FIGURE), {}) for spec in specs}
    problems = cell_problems(specs, reported)
    if problems:
        raise RuntimeError(f"{FIGURE} cannot read its legs: " + "; ".join(problems))

    held = {spec: max(session.get_rss(FIGURE, spec)) * 1024 for spec in specs}
    bills = {spec: leg_bill(spec, reported[spec]) for spec in specs}
    rows, faults, unnamed = [], [], []
    for spec in specs:
        (billed, pool), jobs = bills[spec], jobs_of(spec)
        fault = memory_model.charge_fault(billed, pool, jobs, held[spec])
        unnamed.append(held[spec] - billed)
        if fault:
            faults.append((fault, f"- **{spec.label}**: {fault.text}"))
        rows.append(
            [
                spec.label,
                formatting.fmt_mib_median_spread(session.get_rss(FIGURE, spec)),
                formatting._fmt_budget_bytes(billed),
                formatting._fmt_budget_bytes(pool) if pool else "—",
                formatting.fmt_mib(held[spec] / 1024),
                formatting._fmt_budget_bytes(held[spec] - billed),
                "met" if fault is None else f"**{fault.band}**",
            ]
        )
    table = formatting.md_table(
        ["Leg", "Peak resident", "Billed", "of which pool list", "Worst rep held", "Unnamed", "Criterion"],
        rows,
    )
    verdict = memory_model.charge_verdict(
        faults, unnamed, len(rows), nowhere="**The model was evaluated at no cell.**"
    )

    secants = []
    for name, label in shapes.ZRSS_FILES:
        cells = [s for s in specs if s.input == name and s.command not in PASS_LEGS]
        low, high = cells[-2], cells[-1]
        added = jobs_of(high) - jobs_of(low)
        held_each = (held[high] - held[low]) / added
        billed_each = (bills[high][0] - bills[low][0]) / added
        past = held_each - billed_each
        secants.append(
            [
                f"{label}, `--jobs {jobs_of(low)}` → `{jobs_of(high)}`",
                formatting._fmt_budget_bytes(held_each),
                formatting._fmt_budget_bytes(billed_each),
                f"**past it by {formatting._fmt_budget_bytes(past)}**" if past > 0 else "within it",
            ]
        )
    secant_table = formatting.md_table(
        ["File", "Held a reader", "Charged a reader", "Against the charge"], secants
    )

    files = "\n".join(
        f"- {label}: `{name}`, {formatting._fmt_bytes(session.input_size(name, REGIME))} compressed"
        for name, label in shapes.ZRSS_FILES
    )
    long_name = inputs.INPUTS[LONG_INPUT].derives_from
    resumed_at = next(
        reported[spec]["first_pass_checkpoint"] for spec in specs if spec.command == shapes.ZRSS_RESUMED
    )
    return (
        table
        + "\n\nEach cell is the leg's peak resident set and its worst rep against the charge "
        "its run billed, read against `reserve`'s three lines: the unnamed remainder must be "
        "**non-negative** — a negative one is an over-bill — and is read against "
        f"**`MEMORY_UNPOOLED_BOUND`** ({formatting._fmt_budget_bytes(memory_model.LIBRARY_MEMORY_UNPOOLED_BOUND)}), "
        "above which the **bound** is wrong for these decoders, and "
        f"**`MEMORY_RESERVE`** ({formatting._fmt_budget_bytes(memory_model.LIBRARY_MEMORY_RESERVE)}), above which "
        "the **rule** is. **A first pass** is a `parse` with no cache before it, at one worker, "
        "billed the pass with no pool; **a block cell** is a strict `parse` over the complete "
        "cache an untimed default `parse` wrote in the same container, every block re-read "
        "through the block cache, billed a reader its unit, the scan's chunk and its decode, and "
        "the readers together the pool's retention list. **The resumed pass** is the `long` frame's "
        "first pass again, over the cache an untimed builder of it saved when it was sent "
        f"`SIGTERM` once it had placed a window, resuming at checkpoint {resumed_at}, billed as a "
        "first pass is. Every leg states "
        f"`--memory {memory_model.stated_allowance(shapes.GZPASS_BUDGET)}` in "
        f"{prose.container(session, 'which the stated allowance alone outgrows')}, but the "
        f"`long` frame's block cells, which state "
        f"`--memory {memory_model.stated_allowance(shapes.ZRSS_LONG_BUDGET)}` in a "
        f"{shapes.ZRSS_LONG_MEMORY} container of their own. Each bill is the one its run "
        "states, and every count is one the allowance affords.\n\n"
        + files
        + f"\n\nThe `long` frame's plaintext is `{long_name}`, "
        f"{formatting._fmt_bytes(plaintext)}, at least {inputs.ZSTD_LONG_UNITS} whole units, so "
        "every unit its widest cell's pool is billed is held.\n\n"
        + verdict
        + "\n\n**What each added reader held, against what it was charged**, the secant between "
        "each file's two upper counts over the worst reps: two counts, so a difference the axis "
        "measured and not a fit.\n\n"
        + secant_table
        + "\n\nPer-rep readings (peak RSS):\n"
        + "\n".join(
            f"- {spec.label}: "
            + ", ".join(formatting.fmt_mib(v) for v in session.get_rss(FIGURE, spec))
            for spec in (*specs, *(g for g in gate if session.has(FIGURE, g)))
        )
        + "\n\n"
        + gate_table.gate_section(
            session, FIGURE, [(spec.label, spec, gate_limit(spec)) for spec in specs]
        )
    )
