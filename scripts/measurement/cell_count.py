"""`--count-cells`: a two-build sitting's separated cells, each one's command counted in
`instructions:u` on both of the sitting's builds, beside the widths each counted run of a probed
cell settled at — the count the layout test reads before its aligned sitting
(`measurements.md`, "The apparatus"). An attribution, never a figure: it prints, and writes
nothing a table reads.

**The sitting's two builds and nothing else**: both are built again — the
baseline from its commit, the tree from the checkout, aligned where the
sitting was — and refused unless each is the sitting's file byte for byte
(`builds_problem`), so a count is of the builds whose walls separated. **The
cell's own run**: its recorded spec, under its figure's container, staging,
untimed builder and environment (`timing.Session.time_run`), its timed command
under the counter (`Session.count_every_leg`), both builds alternating which
goes first rep by rep.

**A probed cell's counts are alike only at equal settled widths**: an unstated
command probes again when counted, and its `instructions:u` moves with the
width it settles at, so counts at different widths neither clear nor convict
layout (`verdict`)."""

from __future__ import annotations

import dataclasses
import json
from pathlib import Path
from typing import Callable, Mapping, Sequence
from typing import TYPE_CHECKING

from measurement import formatting
from measurement import machine_state
from measurement import parsing
from measurement import preflight
from measurement import separation
from measurement import staging
from measurement import timing
from measurement.builds import checkout
from measurement.builds import image
from measurement.figures import register
from measurement.figures import release_profile
from measurement.runspec import RunSpec

if TYPE_CHECKING:
    from measurement.config import Config

#: A counted run: its `instructions:u` and what its probe said it chose
#: (`parsing.parse_probe_status`), `{}` where it did not probe.
Counted = tuple[int, dict[str, int]]

#: The two builds, in each row's column order: `machine_state.TREE_BUILD`'s
#: and `BASELINE_BUILD`'s names.
LEGS: tuple[str, ...] = ("tree", "baseline")


def cells_to_count(raw: dict, retake: dict | None) -> list[str]:
    """The cells a sitting asks to be counted: with its re-take, those
    separating the same way in both (`separation.twice`); alone, every cell
    it counts (`separation.counted`), as an aligned sitting, sat once, is
    read."""
    if retake is not None:
        return separation.twice(raw, retake)
    return sorted(separation.counted(raw))


def cell_specs(raw: dict, keys: Sequence[str]) -> dict[str, tuple[str, RunSpec]]:
    """Each cell's figure and spec, off the sitting's own record of a run of
    it (`raw.json`'s `runs`), so the command counted is the one timed. A cell
    no run records is refused."""
    out: dict[str, tuple[str, RunSpec]] = {}
    for record in raw.get("runs", []):
        spec = RunSpec(**record["spec"])
        key = spec.key(record["figure"])
        if key in keys and key not in out:
            out[key] = (record["figure"], spec)
    if missing := [k for k in keys if k not in out]:
        raise ValueError(f"the sitting records no run of {', '.join(missing)}")
    return out


def widths(status: Mapping[str, int]) -> dict[str, int]:
    """The widths a probed run settled at, its ceiling aside."""
    return {k: v for k, v in status.items() if k != "ceiling"}


def verdict(runs: Mapping[str, Sequence[Counted]], probed: bool) -> str:
    """What a cell's counts say of layout: **differ** where one build's
    fewest lies above the other's most (`formatting.resolved_above`), the cell
    attributed as a stopped cell is; **alike** where they meet, and for a
    probed cell only where every run on both builds settled at one set of
    widths; otherwise **not alike at equal widths**, which says nothing of
    layout and is attributed as a stopped cell is."""
    tree, base = ([n for n, _ in runs[leg]] for leg in LEGS)
    if formatting.resolved_above(tree, base) or formatting.resolved_above(base, tree):
        way = "more" if formatting.resolved_above(tree, base) else "fewer"
        return f"counts differ, the tree's {way}: attribute it as a stopped cell"
    settled = {json.dumps(widths(s), sort_keys=True) for leg in LEGS for _, s in runs[leg]}
    if probed and len(settled) > 1:
        return "counts meet at different widths, which says nothing of layout: attribute it as a stopped cell"
    return "counted alike: sit it aligned"


def _widths_cell(runs: Sequence[Counted]) -> str:
    return "; ".join(
        ", ".join(f"{k} {v}" for k, v in sorted(widths(s).items())) or "none" for _, s in runs
    )


def count_table(
    counted: Mapping[str, Mapping[str, Sequence[Counted]]], probed: Mapping[str, bool]
) -> str:
    """One row per cell: each build's fewest and most `instructions:u`, the
    tree's median against the baseline's, the widths each probed run settled
    at in the order counted, and the `verdict`."""
    rows = []
    for key, runs in sorted(counted.items()):
        tree, base = ([n for n, _ in runs[leg]] for leg in LEGS)
        delta = formatting.median(tree) - formatting.median(base)
        rows.append(
            [
                key.split("/")[0],
                f"`{'/'.join(key.split('/')[1:])}`",
                *(f"{lo:,}–{hi:,}" for lo, hi in (formatting.spread(tree), formatting.spread(base))),
                f"{delta / formatting.median(base) * 100:+.3f}%",
                *((_widths_cell(runs["tree"]), _widths_cell(runs["baseline"])) if probed[key] else ("—", "—")),
                verdict(runs, probed[key]),
            ]
        )
    return formatting.md_table(
        ["Figure", "Reading", "tree, fewest–most", "baseline, fewest–most", "median change",
         "tree's widths", "baseline's widths", "the counts"],
        rows,
    )


def builds_problem(raw: dict, built: Mapping[str, Path]) -> str | None:
    """Why the builds made now are not the sitting's, or `None`: each must
    be the file the sitting timed under its name (`raw.json`'s `builds`)."""
    for leg in LEGS:
        want = raw["builds"][leg].get("sha256")
        got = checkout.sha256(built[leg])
        if want != got:
            return (
                f"the {leg}'s build now is {got[:12]}, not the sitting's {str(want)[:12]}: a count of "
                "it would be of another build than the one whose walls separated"
            )
    return None


def count_cell(session: timing.Session, figure: str, spec: RunSpec, reps: int) -> dict[str, list[Counted]]:
    """`spec`'s command counted `reps` times on each build, which goes first
    alternating rep by rep: staged, its untimed builder run for each build
    (`Session.prebuild`), in its figure's container."""
    fig = register.EVERY_BY_ID[figure]
    session.figure_id, session.memory = figure, fig.memory
    for name in fig.cold_inputs:
        session.stager.ensure_generated(name)
    groups = fig.staging_groups
    group = staging.split_specs(figure, [spec], groups)[0][0] if len(groups) > 1 else 0
    session.stage(figure, group)
    session.prebuild([spec])
    out: dict[str, list[Counted]] = {leg: [] for leg in LEGS}
    for rep in range(reps):
        for arm in session._arm_order(rep):
            session.arm = arm
            session.time_run(spec)
            if session._last_killed or session._last_instructions is None:
                raise RuntimeError(f"{spec.key(figure)} on the {arm.build}'s build counted nothing")
            out[arm.build].append((session._last_instructions, dict(session._last_status)))
            session.log(
                f"  {spec.key(figure)}, {arm.build}, rep {rep + 1}: "
                f"{session._last_instructions:,} instructions:u"
                + (f", settled {widths(session._last_status)}" if session._last_status else "")
            )
    session.arm = session.arms[0]
    return out


def cmd_count_cells(run_dirs: Sequence[str], cfg: Config, log: Callable[[str], None] = print) -> int:
    """`--count-cells <sitting> [<re-take>]`: each cell `cells_to_count`
    names, counted `release-profile`'s reps on each of the sitting's two
    builds, and the table printed. 2 where nothing can be counted."""
    raws = [json.loads((Path(d) / "raw.json").read_text()) for d in run_dirs]
    raw, retake = raws[0], (raws[1] if len(raws) > 1 else None)
    if "builds" not in raw:
        log("--count-cells refused: the sitting timed one build; take it with `--baseline`.")
        return 2
    keys = cells_to_count(raw, retake)
    if not keys:
        log("No cell to count: none separates" + (" the same way twice." if retake else "."))
        return 0
    specs = cell_specs(raw, keys)
    cfg = dataclasses.replace(
        cfg, baseline=raw["builds"]["baseline"]["commit"], aligned=bool(raw["builds"].get("aligned"))
    )
    log(f"counting {len(keys)} cell(s) of {run_dirs[0]} on the tree's build and {cfg.baseline[:10]}'s"
        + (", both aligned" if cfg.aligned else ""))
    # A cell whose regime drops the page cache elevates before every rep.
    regimes = [machine_state.regime_spec(spec.regime) for _, spec in specs.values()]
    drops = any(regime.drops_caches for regime in regimes)
    areas = {area: any(regime.area == area for regime in regimes) for area in ("nvme", "hdd")}
    problems = cfg.location_problems(**areas) or cfg.make_directories(**areas) or [
        *preflight.counter_preflight(cfg, log),
        *(preflight.elevation_preflight(cfg, log, required=True) if drops else []),
    ]
    if problems:
        for problem in problems:
            log(f"!! {problem}")
        return 2
    image.ensure_pgdt_binary(cfg, log)
    built = {
        "baseline": checkout.ensure_baseline_binary(cfg, log),
        "tree": checkout.ensure_tree_binary(cfg, log),
    }
    if not cfg.dry_run and (problem := builds_problem(raw, built)):
        log(f"!! --count-cells refused: {problem}.")
        return 2
    stager = staging.Stager(cfg, log)
    stager.plan([register.EVERY_BY_ID[figure] for figure, _ in specs.values()])
    session = timing.Session(cfg, stager, log)
    session.count_every_leg = True
    reps = cfg.reps(release_profile.RELEASE_PROFILE_REPS)
    try:
        counted = {key: count_cell(session, figure, spec, reps) for key, (figure, spec) in specs.items()}
    finally:
        stager.cleanup()
    probed = {key: spec.env == parsing.PROBE_ENV for key, (_, spec) in specs.items()}
    log("\n" + count_table(counted, probed))
    log(
        "\nAn attribution, never a figure: a cell counted alike is sat once aligned "
        f"(`--alone --baseline {cfg.baseline[:10]} --aligned`), and one counted alike and not "
        "separating there is a layout move."
    )
    return 0
