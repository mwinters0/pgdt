"""`held-unit-join`: a mapping pass over an `INSERT` run whose tuples are held past a read chunk,
each such unit joined a line at a time, by worker count."""

from __future__ import annotations

from typing import Sequence
from typing import TYPE_CHECKING

from measurement import formatting
from measurement import inputs
from measurement import memory_model
from measurement import parsing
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
#: **Both run under `parsing.PROBE_ENV`, as that figure's `insert_run` rows
#: do**, so a leg differs from its row there by the input alone: the
#: `--jobs 1` leg held to saying no lap, the unstated one to having probed
#: and its cell saying the ceiling and width it settled at, by that figure's
#: own checks (`HELD_SHAPES`). *Rejected:* the `--jobs 1` leg alone, which holds no wall over the pieces,
#: whose reads take a held line's round as the serial loop's do
#: (`ChunkedScanner::read_on`); and an `insert_run` unstated leg beside them
#: to read what held units cost a parallel pass, a difference of walls being
#: no gate cell. **The unstated cell's verdict is the apparatus's, never
#: D173's reopening test**: a pass of many pieces beats one worker or loses to
#: it by the width it settles at and what a held unit's join costs there, which
#: the probe's laps or a placement run attribute.
HELD_LEGS: tuple[tuple[str, str], ...] = (
    (f"{shapes.JOBS_AXIS[0]}{shapes.PARALLEL_BASELINE}", "`--jobs 1`"),
    (shapes.PARALLEL_UNSTATED, "unstated"),
)

#: The shape the probe reads its input's laps as: an `INSERT` run's
#: tuples, `insert_run`'s, whose rows it holds (`parallel.PROBED_SHAPES`).
HELD_SHAPES: dict[str, str] = {HELD_INPUT: parallel.PROBED_SHAPES["insert_run"]}

#: Reps a leg, as most of the register's figures take.
HELD_REPS = 5

#: The regime every leg is read in, the unstated leg reading at the count its
#: source recommends, every hardware thread.
REGIME = "warm-parallel"


def _held_specs() -> list[runspec.RunSpec]:
    """Both legs, over the one input, under the probe's environment."""
    return [
        runspec.RunSpec("pgdt", HELD_INPUT, shape, REGIME, label, env=parsing.PROBE_ENV)
        for shape, label in HELD_LEGS
    ]


def held_problems(specs: Sequence[runspec.RunSpec], session: Session) -> list[str]:
    """Why a leg did not read what its row in `parallel-scan-throughput`
    reads: the `--jobs 1` leg saying a lap, or the unstated leg not
    having probed (`parallel.probe_problems`, `parallel.unstated_problems`)."""
    return parallel.probe_problems(
        specs, session.windows, FIGURE, HELD_SHAPES
    ) + parallel.unstated_problems(specs, session.statuses, session.windows, FIGURE, HELD_SHAPES)


def run_held_unit_join(session: Session) -> str:
    """Wall clock of a metadata-level `pgdt parse` over `insert_held`, warm,
    at `--jobs 1` and stating no count: a mapping pass whose every unit past
    its chunk term is joined a line at a time (`docs/design/decisions.md`,
    "D173"), each line a read and a draw of its reader's own.

    **What a held unit's join costs a pass is what this figure holds**, a
    cost in the kernel's wakes between a reader's kept thread and the
    runtime, which `--count-pair`'s `insert_held` row cannot see. The unstated
    cell says the ceiling and width its pass settled at, and is held one way
    to `--jobs 1`'s range (`parallel.held_to`; `measurements.md`, "The
    apparatus"); a leg not reading what its row in `parallel-scan-throughput`
    reads is refused (`held_problems`)."""
    specs = _held_specs()

    def check(legs: Sequence[runspec.RunSpec]) -> None:
        if problems := held_problems(legs, session):
            raise RuntimeError(f"{FIGURE}'s legs did not read what their rows read: " + "; ".join(problems))

    session.sweep(FIGURE, [s for s in specs if not session.has(FIGURE, s)], session.cfg.reps(HELD_REPS), check)
    check(specs)
    walls = [session.get(FIGURE, s) for s in specs]
    unstated = specs[1].key(FIGURE)
    chose = parallel.choice(
        HELD_INPUT, "parse", session.statuses.get(unstated, []), session.reported.get(unstated, {}), HELD_SHAPES
    )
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
                f"{chose} · {parallel.held_to({shapes.PARALLEL_BASELINE: walls[0]}, walls[1])}",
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
        "the legs are that figure's `--jobs 1` and unstated rows over this input, each "
        f"under `{parsing.PROBE_ENV}` as its rows are, the `--jobs 1` leg held to saying no "
        "window and the unstated leg to having probed. It is "
        f"`insert_run`'s rows with every {every}th row's long text a literal of {held} bytes "
        "in short lines, held past a read chunk, so each such unit is joined a line at a "
        "time, a read and a draw a line. At `--jobs 1` the serial loop "
        "reads every unit; stating no count, the run is read in pieces, the pass probing its "
        'width up to the ceiling the source recommends (`docs/design/decisions.md`, "D201"). '
        "The unstated cell says that ceiling and the width each rep's run settled at, alike "
        "or in rep order, and is held one way to `--jobs 1`'s range of reps, slower than it "
        "the one verdict against the default."
        "\n\n"
        + prose._per_rep(FIGURE, session, specs)
    )
