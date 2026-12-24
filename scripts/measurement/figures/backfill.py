"""`backfill-reread`: a strict parse's check of the blocks a default parse left unchecked — a
back-fill's re-read, or the interior split where the check takes it — by input and worker count."""

from __future__ import annotations

from typing import Mapping
from typing import Sequence
from typing import TYPE_CHECKING

from measurement import formatting
from measurement import memory_model
from measurement import runspec
from measurement import shapes
from measurement.figures import parallel
from measurement.figures import prose

if TYPE_CHECKING:
    from measurement.timing import Session

FIGURE = "backfill-reread"

#: The inputs, in the table's row order, and what each one's check reads: a
#: `COPY` block's rows, re-read serially where the split declines, and an
#: `INSERT` run's statements, re-read serially at every count.
BACKFILL_INPUTS: tuple[tuple[str, str], ...] = (
    ("control", "`COPY` block"),
    ("insert_run", "`INSERT` run"),
)

#: What a leg (`shapes.BACKFILL_LEGS`) is called in a label and a heading.
BACKFILL_LEG_LABELS: dict[str, str] = {"1": "`--jobs 1`", "unstated": "unstated"}

#: Reps a leg, as most of the register's figures take.
BACKFILL_REPS = 5

#: The regime every leg is read in, an unstated leg's check reading at the
#: count its source recommends, every hardware thread.
REGIME = "warm-parallel"


def _backfill_specs() -> list[runspec.RunSpec]:
    """Every leg, each input's sweep its own: its two counts."""
    return [
        runspec.RunSpec(
            "pgdt",
            inp,
            f"{shapes.BACKFILL_FAMILY}{leg}",
            REGIME,
            f"{label}, {BACKFILL_LEG_LABELS[leg]}",
        )
        for inp, label in BACKFILL_INPUTS
        for leg in shapes.BACKFILL_LEGS
    ]


def backfill_problems(reported: Mapping[tuple[str, str], Mapping[str, str]]) -> list[str]:
    """Why a sitting's legs do not price a strict parse's check, keyed by
    input and leg (`parsing.parse_backfill`); an input with neither leg among
    them is one no sweep has reached.

    **Each is a refusal, not a cell**: a leg that checked no block timed a
    cache's load and save, its builder having left nothing unchecked; one
    that re-gathered statistics priced a back-fill of them beside the check;
    and two legs of an input checking different counts read two caches."""
    bad = []
    read = {inp for inp, _ in reported}
    for inp, label in BACKFILL_INPUTS:
        if inp not in read:
            continue
        checked = []
        for leg in shapes.BACKFILL_LEGS:
            got = reported.get((inp, leg), {})
            name = f"{label}, {BACKFILL_LEG_LABELS[leg]}"
            if int(got.get("checked_blocks", "0")) == 0:
                bad.append(f"{name}: the strict parse checked no block")
            if "regathered_blocks" in got:
                bad.append(f"{name}: the strict parse re-gathered {got['regathered_blocks']} block(s)' statistics")
            checked.append(got.get("checked_blocks", "0"))
        if len(set(checked)) != 1:
            bad.append(f"{label}: its legs checked {' and '.join(checked)} block(s)")
    return bad


def run_backfill_reread(session: Session) -> str:
    """Wall clock of a strict `pgdt parse` over a complete cache a default
    `parse` wrote ahead of it, warm, over a `COPY` block and an `INSERT` run,
    at `--jobs 1` and stating no count: the check of every block no strict
    parse checked, which is all such a parse reads.

    **Every leg is checked against its own run** (`backfill_problems`): it
    checked a block, re-gathered no statistics, and checked as many as the
    other leg of its input. The unstated cell is held one way to `--jobs 1`'s
    range (`parallel.held_to`; `measurements.md`, "The apparatus")."""
    specs = _backfill_specs()

    def reports(legs: Sequence[runspec.RunSpec]) -> dict[tuple[str, str], Mapping[str, str]]:
        return {
            (s.input, s.command.removeprefix(shapes.BACKFILL_FAMILY)): session.reported.get(s.key(FIGURE), {})
            for s in legs
        }

    def check(legs: Sequence[runspec.RunSpec]) -> None:
        if problems := backfill_problems(reports(legs)):
            raise RuntimeError(f"{FIGURE} does not price a strict parse's check: " + "; ".join(problems))

    to_sweep = [s for s in specs if not session.has(FIGURE, s)]
    session.sweep(FIGURE, to_sweep, session.cfg.reps(BACKFILL_REPS), check)
    check(specs)
    reported = reports(specs)
    rows = []
    for inp, label in BACKFILL_INPUTS:
        walls = {
            s.command.removeprefix(shapes.BACKFILL_FAMILY): session.get(FIGURE, s) for s in specs if s.input == inp
        }
        size = session.input_size(inp, REGIME)
        rows.append(
            [
                label,
                *(
                    f"{formatting.fmt_median_spread(walls[leg])} · "
                    f"{formatting.fmt_rate(size, formatting.median(walls[leg]))}"
                    for leg in shapes.BACKFILL_LEGS
                ),
                parallel.held_to({1: walls["1"]}, walls["unstated"]),
                reported[inp, "1"]["checked_blocks"],
            ]
        )
    table = formatting.md_table(
        [
            "Input",
            *(BACKFILL_LEG_LABELS[leg].capitalize() for leg in shapes.BACKFILL_LEGS),
            "Unstated against `--jobs 1`",
            "Blocks checked",
        ],
        rows,
    )
    allowance = memory_model.stated_allowance(shapes.PARALLEL_BUDGET)
    why = "sized as that figure's is"
    return (
        table
        + "\n\nEach cell is wall clock and the rate it implies per byte of the input. Every leg "
        f"is `pgdt parse {shapes.STRICT_FLAG}` over a cache one untimed default `parse` — "
        f"`--jobs {shapes.SWEEP_JOBS}`, `{shapes.GATHER_STATISTICS}` — wrote in the same container "
        "ahead of every rep, a strict parse recording in the cache each block it checked; so "
        "each rep checks the blocks that parse left unchecked, which its closing line counts, "
        "re-gathers no statistics, and reads nothing else of the dump, its wall carrying the "
        "cache's load and saves. Both parses state the gathering request and "
        f"`--memory {allowance}`, `parallel-scan-throughput`'s allowance, in "
        f"{prose.container(session, why)}. At "
        "`--jobs 1` a `COPY` block's check declines the interior split and re-reads the block "
        "serially; stating no count, it is the split's, at the count the source recommends. An "
        "`INSERT` run's check re-reads the run serially at both. The unstated cell is held one "
        "way to `--jobs 1`'s range of reps, slower than it the one verdict against the default."
        "\n\n"
        + prose._per_rep(FIGURE, session, specs)
    )
