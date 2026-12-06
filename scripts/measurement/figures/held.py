"""`held-unit-join`: a mapping pass over an `INSERT` run whose tuples are held past a read chunk,
each such unit joined a line at a time, by worker count."""

from __future__ import annotations

from typing import TYPE_CHECKING

from measurement import formatting
from measurement import inputs
from measurement import memory_model
from measurement import runspec
from measurement import shapes
from measurement.figures import parallel
from measurement.figures import prose

if TYPE_CHECKING:
    from measurement.timing import Session

FIGURE = "held-unit-join"

#: Its one input: `insert_run`'s rows with tuples held past a read chunk
#: among them (`inputs.INSERT_RUN_INPUTS`).
HELD_INPUT = inputs.INSERT_RUN_INPUTS[1]

#: Its legs, in the table's column order, as `(shape, label)`:
#: `parallel-scan-throughput`'s `--jobs 1` row, the serial loop reading every
#: held unit, and its unstated row, the run read in pieces at the count the
#: source recommends (`docs/design/decisions.md`, "D199"). **Those figures'
#: shapes, not a family of their own**: the two differ by `--jobs 1` alone.
#: Unlike that figure's `insert_run` rows, neither runs under
#: `parsing.PROBE_ENV`, and the unstated leg is held to no probe status.
#: *Rejected:* the `--jobs 1` leg alone, which holds no wall over the pieces,
#: whose reads take a held line's round as the serial loop's do
#: (`ChunkedScanner::read_on`); and an `insert_run` unstated leg beside them
#: to read what held units cost a parallel pass, a difference of walls being
#: no gate cell. **The unstated cell's verdict is the apparatus's, never
#: D173's reopening test**: a pass of many pieces beats one worker however
#: long it waits on a held unit's join, which the probe's windows or a
#: placement run attribute.
HELD_LEGS: tuple[tuple[str, str], ...] = (
    (f"{shapes.JOBS_AXIS[0]}{shapes.PARALLEL_BASELINE}", "`--jobs 1`"),
    (shapes.PARALLEL_UNSTATED, "unstated"),
)

#: Reps a leg, as most of the register's figures take.
HELD_REPS = 5

#: The regime every leg is read in, the unstated leg reading at the count its
#: source recommends, every hardware thread.
REGIME = "warm-parallel"


def _held_specs() -> list[runspec.RunSpec]:
    """Both legs, over the one input."""
    return [runspec.RunSpec("pgdt", HELD_INPUT, shape, REGIME, label) for shape, label in HELD_LEGS]


def run_held_unit_join(session: Session) -> str:
    """Wall clock of a metadata-level `pgdt parse` over `insert_held`, warm,
    at `--jobs 1` and stating no count: a mapping pass whose every unit past
    its chunk term is joined a line at a time (`docs/design/decisions.md`,
    "D173"), each line a read and a draw of its reader's own.

    **What a held unit's join costs a pass is what this figure holds**, a
    cost in the kernel's wakes between a reader's kept thread and the
    runtime, which `--count-pair`'s `insert_held` row cannot see. The unstated
    cell is held one way to `--jobs 1`'s range (`parallel.held_to`;
    `measurements.md`, "The apparatus")."""
    specs = _held_specs()
    session.sweep(FIGURE, [s for s in specs if not session.has(FIGURE, s)], session.cfg.reps(HELD_REPS))
    walls = [session.get(FIGURE, s) for s in specs]
    size = session.input_size(HELD_INPUT, REGIME)
    table = formatting.md_table(
        [
            "Input",
            *(label.capitalize() for _, label in HELD_LEGS),
            "Unstated against `--jobs 1`",
        ],
        [
            [
                f"`{HELD_INPUT}`",
                *(
                    f"{formatting.fmt_median_spread(w)} · {formatting.fmt_rate(size, formatting.median(w))}"
                    for w in walls
                ),
                parallel.held_to({shapes.PARALLEL_BASELINE: walls[0]}, walls[1]),
            ]
        ],
    )
    allowance = memory_model.stated_allowance(shapes.PARALLEL_BUDGET)
    why = "sized as that figure's is"
    args = inputs.INPUTS[HELD_INPUT].args
    every, held = (args[args.index(flag) + 1] for flag in ("--held-every", "--held-bytes"))
    return (
        table
        + "\n\nEach cell is wall clock and the rate it implies per byte of the input. Every leg "
        f"is `pgdt parse` at the metadata level, `{shapes.NO_STATISTICS}`, stating `--memory "
        f"{allowance}`, `parallel-scan-throughput`'s allowance, in {prose.container(session, why)}; "
        "the legs are that figure's `--jobs 1` and unstated rows over this input. It is "
        f"`insert_run`'s rows with every {every}th row's long text a literal of {held} bytes "
        "in short lines, held past a read chunk, so each such unit is joined a line at a "
        "time, a read and a draw a line. At `--jobs 1` the serial loop "
        "reads every unit; stating no count, the run is read in pieces at the count the "
        "source recommends. The unstated cell is held one way to `--jobs 1`'s range of "
        "reps, slower than it the one verdict against the default."
        "\n\n"
        + prose._per_rep(FIGURE, session, specs)
    )
