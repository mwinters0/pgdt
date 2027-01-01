"""The measurement harness's command line: it runs the sweep behind
docs/design/measurements.md and emits that doc's tables. The harness itself is
the `measurement` package beside this file, whose doc says what it enforces.

Usage:

    cd scripts
    uv run measure.py --list
    uv run measure.py --figure map-only
    uv run measure.py --stage warm
    uv run measure.py --all
    uv run measure.py --stale --since <rev>
    uv run measure.py [--alone] --baseline <rev> [--aligned] [--tree-alone <commands>] --figure <ids>
    uv run measure.py --separation <run-dir> [<re-take-dir>]
    uv run measure.py --count-cells <run-dir> [<re-take-dir>]
    uv run measure.py --count-pair HEAD~1
    uv run measure.py --count-pair <parent>..<change>
    uv run measure.py --count-span <base>..<tip>
    uv run measure.py --profile-recipe
    uv run measure.py --heaptrack-recipe
    uv run measure.py --callgrind-recipe
    uv run measure.py --slot-recipe
    uv run measure.py --placement-recipe
    uv run python -m unittest discover -s measurement -t . -v

Six invocations are printed rather than run, for two reasons: koji's because
it is an hour on another medium, and the five instrument recipes' because
none of a sampling profile, a heap recording, a callgrind count, a slot count
or a placement reading is a figure at all. All six live here because a command
kept in prose is a command that stops running.
"""

from __future__ import annotations

import argparse
from pathlib import Path
from typing import Sequence

from measurement import borrowing
from measurement import cell_count
from measurement import check
from measurement import config
from measurement import count_pair
from measurement import drift
from measurement import emit
from measurement import machine_state
from measurement import separation
from measurement import shapes
from measurement import verify_additive
from measurement.builds import checkout
from measurement.builds import image
from measurement.figures import register
from measurement.recipes import callgrind
from measurement.recipes import heaptrack
from measurement.recipes import koji
from measurement.recipes import placement
from measurement.recipes import profile
from measurement.recipes import slots
from measurement.staleness import outside_sections
from measurement.staleness import stale


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--list", action="store_true", help="name every figure and what invalidates it")
    parser.add_argument("--figure", action="append", default=[], help="figure id (repeatable, or comma-separated)")
    parser.add_argument(
        "--stage",
        choices=["cold", "cold-nvme", "warm", "warm-parallel", "criterion"],
        help="every figure of one stage",
    )
    parser.add_argument(
        "--alone",
        action="store_true",
        help="take exactly the figures named, borrowing only from each other — a diagnostic "
        "sitting, whose tables carry the NOT PUBLISHABLE banner, and the partial-sweep note on "
        "one sharing a reading it did not take",
    )
    parser.add_argument("--all", action="store_true", help="the whole sweep — what the doc's session stamp means")
    parser.add_argument("--stale", action="store_true", help="say which figures a diff has invalidated, and which of them a gate over it takes")
    parser.add_argument(
        "--render",
        metavar="RUN_DIR",
        help="rebuild a past sitting's tables.md from its raw.json, measuring nothing — "
        "how a presentation-only renderer change is folded in, instead of by hand",
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="reconcile the register against measurements.md's figure markers and its "
        "outside-register declarations, and name the documents a moved figure invalidates",
    )
    parser.add_argument(
        "--verify-additive",
        action="store_true",
        help="regenerate every figure's inputs at --since and now, and compare bytes — the "
        "evidence an acknowledged commit carries",
    )
    parser.add_argument(
        "--since",
        help="revision for --stale/--verify-additive (default: the doc's session stamp, "
        "or for --stale each figure's own sitting where its marker names one)",
    )
    parser.add_argument(
        "--drift",
        nargs=2,
        metavar=("SWEEP", "SWEEP"),
        help="two runs/measure-* directories: emit the session-drift table across them, "
        "and each arm's drift where both took more than one",
    )
    parser.add_argument(
        "--arms",
        metavar="RUN_DIR",
        help="one runs/measure-* directory taken under more than one arm: set its arms' "
        "readings beside each other",
    )
    parser.add_argument(
        "--baseline",
        metavar="REV",
        help="time every leg of the shipped binary twice, as REV's shipped build — made from a "
        "checkout of it, REV an ancestor of HEAD built in the tree's image — and as the tree's, "
        "interleaved rep by rep, read with --separation; the tree's arm publishes as one build's "
        "sitting does, each table whose legs took REV naming it",
    )
    parser.add_argument(
        "--aligned",
        action="store_true",
        help="with --baseline: build both legs with every function aligned, each in a target "
        "dir of its own — the layout test's sitting, which attributes and is never a figure",
    )
    parser.add_argument(
        "--tree-alone",
        action="append",
        default=[],
        metavar="COMMAND[,COMMAND]",
        help="with --baseline: the command shapes the baseline's build refuses to run, each taken "
        "on the tree's build alone, so it is no cell of --separation's, which names them",
    )
    parser.add_argument(
        "--count-cells",
        nargs="+",
        metavar="RUN_DIR",
        help="one runs/measure-* directory taken with --baseline, and its re-take: each cell "
        "separating the same way in both, or with one sitting each it counts, its command's "
        "instructions:u counted on both of the sitting's builds, refused unless each is rebuilt "
        "byte for byte, a probed cell's settled widths beside each count",
    )
    parser.add_argument(
        "--separation",
        nargs="+",
        metavar="RUN_DIR",
        help="one runs/measure-* directory taken with --baseline: name each cell whose every "
        "tree rep is slower than every baseline rep, or either way where the two builds are one "
        "file's bytes (an A/A); a second, its re-take, names those separating the same way in "
        "both, and exits 1 if any does; beside it every cell's median paired change and how many "
        "of its pairs are slower, one slower past small marked and no exit moved",
    )
    parser.add_argument(
        "--koji-recipe",
        action="store_true",
        help="print koji's detached invocation — the harness owns it but never runs it",
    )
    parser.add_argument(
        "--wrap",
        action="store_true",
        help="with --koji-recipe: the stop-report-resume-compare sequence instead",
    )
    parser.add_argument(
        "--koji-jobs",
        type=int,
        default=shapes.SWEEP_JOBS,
        metavar="N",
        help=f"with --koji-recipe: the worker count the scan states (default {shapes.SWEEP_JOBS}); "
        "koji's parallel leg is a leg at some count against a serial one, so the recipe "
        "takes it rather than pinning it",
    )
    parser.add_argument(
        "--profile-recipe",
        action="store_true",
        help="print the sampling-profile sequence — the harness owns it but never runs it",
    )
    parser.add_argument(
        "--heaptrack-recipe",
        action="store_true",
        help="print the libc-level heap-attribution sequence — the harness owns it but "
        "never runs it",
    )
    parser.add_argument(
        "--callgrind-recipe",
        action="store_true",
        help="print the sequence placing a rise --count-pair resolved, callgrind's Ir on "
        "the pair's own two binaries — the harness owns it but never runs it",
    )
    parser.add_argument(
        "--slot-recipe",
        action="store_true",
        help="print the sequence counting a plain source's chunk-pool waits on "
        "parallel-scan-throughput's plain legs, the introspection build's (D4) — the "
        "harness owns it but never runs it",
    )
    parser.add_argument(
        "--placement-recipe",
        action="store_true",
        help="print the sequence reading where each chunk was written and scanned, joined to "
        "the probe's windows, on every reader, the introspection build's — the "
        "harness owns it but never runs it",
    )
    parser.add_argument(
        "--count-pair",
        metavar="REV",
        help="the shipped build at REV, which must be the working tree's parent, and at the "
        "tree, each hot-path shape's instructions:u counted release-profile's reps on each, "
        "each row resolved or not — a slice's price, never a figure; PARENT..CHANGE prices "
        "a committed CHANGE, whose parent PARENT must be, both built from checkouts",
    )
    parser.add_argument(
        "--count-span",
        metavar="BASE..TIP",
        help="--count-pair's rows over a run of landed commits, BASE on TIP's first-parent "
        "chain, both built from checkouts — an account the pairs on those commits must sum "
        "to, never one change's price",
    )
    parser.add_argument("--reps", type=int, help="override every figure's rep count (smoke runs only)")
    parser.add_argument("--dry-run", action="store_true", help="print what would run, measure nothing")
    parser.add_argument("--keep-warm", action="store_true", help="leave staged inputs on tmpfs")
    parser.add_argument(
        "--pin-governor",
        action="store_true",
        help=f"pin every CPU to the {machine_state.SWEEP_GOVERNOR} governor for the sweep and restore it "
        "afterwards; an apparatus change, and a measured no-op on amd-pstate-epp",
    )
    parser.add_argument(
        "--pin-cpus",
        choices=machine_state.ARM_CHOICES,
        help="place each leg on one L3 group, or two, by the workers it states, and the "
        "harness on the other die; `alternate` takes every leg unpinned and pinned in turn. "
        "Refuted, so anything but `off` is unpublishable",
    )
    parser.add_argument(
        "--stage-binaries",
        choices=machine_state.ARM_CHOICES,
        help="run the timed binaries from tmpfs, copied for each run and read once untimed before it; "
        "`alternate` takes every leg staged and unstaged in turn. The recorded apparatus, "
        "so anything but `on` is unpublishable",
    )
    args = parser.parse_args(argv)

    if args.list:
        emit.cmd_list()
        return 0
    if args.drift:
        return drift.cmd_drift(*args.drift)
    if args.arms:
        return drift.cmd_arms(args.arms)
    if args.separation:
        if len(args.separation) > 2:
            parser.error("--separation reads a sitting and, at most, its one re-take")
        return separation.cmd_separation(args.separation)
    if args.count_cells:
        if len(args.count_cells) > 2:
            parser.error("--count-cells reads a sitting and, at most, its one re-take")
        return cell_count.cmd_count_cells(
            args.count_cells,
            config.Config(dry_run=args.dry_run, reps_override=args.reps),
            lambda msg: print(msg, flush=True),
        )
    if args.koji_recipe:
        return koji.cmd_koji(args.wrap, args.koji_jobs)
    if args.profile_recipe:
        return profile.cmd_profile()
    if args.heaptrack_recipe:
        return heaptrack.cmd_heaptrack()
    if args.callgrind_recipe:
        return callgrind.cmd_callgrind()
    if args.slot_recipe:
        return slots.cmd_slots()
    if args.placement_recipe:
        return placement.cmd_placement()
    if args.check:
        return check.cmd_check(config.REPO / "docs/design/measurements.md")
    if args.stale:
        return stale.cmd_stale(args.since)
    if args.render:
        # A default `Config`: a render reads no input and runs no container, so
        # nothing the sitting's own paths or sizes would have decided applies;
        # what its renderers print of its apparatus `render` restores.
        return emit.render(config.Config(), Path(args.render))
    if args.verify_additive:
        return verify_additive.cmd_verify_additive(args.since)
    if args.count_pair:
        return count_pair.cmd_count_pair(args.count_pair, config.Config(dry_run=args.dry_run))
    if args.count_span:
        return count_pair.cmd_count_pair(args.count_span, config.Config(dry_run=args.dry_run), span=True)

    ids: list[str] = []
    for item in args.figure:
        ids += [p for p in item.split(",") if p]
    if args.stage:
        # Split on `+` rather than matching as a substring: a figure taken in
        # two regimes declares `cold+warm`, and both must select it, while
        # `cold` must *not* reach `cold-nvme` -- a different device, whose
        # absolutes belong to no cold-SSD sitting.
        ids += [f.id for f in register.FIGURES if args.stage in f.stage.split("+")]
    if args.all:
        ids = [f.id for f in register.FIGURES]
    if not ids:
        parser.error(
            "nothing selected: pass --figure, --stage, --all, --list, --stale or --verify-additive"
        )

    baseline = None
    if args.baseline:
        baseline, problem = separation.baseline_problem(args.baseline)
        if problem:
            parser.error(f"--baseline refused: {problem}")
    if args.aligned and baseline is None:
        parser.error(
            "--aligned builds a two-build sitting's legs aligned: name the baseline, --baseline <rev>"
        )
    if args.aligned and config.Config().bin_pgdt != config.REGISTER_BIN:
        parser.error(
            "--aligned builds the tree's leg from the checkout, and PGDT_MEASURE_BIN names another binary"
        )
    tree_alone = tuple(c for item in args.tree_alone for c in item.split(",") if c)
    if tree_alone and baseline is None:
        parser.error("--tree-alone keeps legs off a baseline's build: name the baseline, --baseline <rev>")
    if unknown := sorted(set(tree_alone) - set(shapes.command_shapes())):
        parser.error(f"--tree-alone names no command shape: {', '.join(unknown)}")
    cfg = config.Config(
        baseline=baseline,
        aligned=args.aligned,
        tree_alone=tree_alone,
        reps_override=args.reps,
        dry_run=args.dry_run,
        keep_warm=args.keep_warm,
        alone=args.alone,
        pin_governor=args.pin_governor or config.Config().pin_governor,
        pin_cpus=args.pin_cpus or config.Config().pin_cpus,
        stage_binaries=args.stage_binaries or config.Config().stage_binaries,
    )
    try:
        arms = cfg.arms
    except ValueError as exc:
        parser.error(str(exc))
    if any(a.pinned for a in arms):
        problem = machine_state.pin_topology_problem(machine_state.l3_groups())
        if problem:
            parser.error(problem)
    figures = outside_sections.resolve_selection(ids, alone=args.alone)
    # A sitting short of the sweep publishes outside the session stamp, which
    # only a figure standing in no borrow edge may do. Asked here, before the
    # measurement is spent, rather than at `--check` after it -- and asked only
    # of a sitting that could be folded in at all, which is what
    # `cfg.publishable` answers: a smoke run and a `--alone` sitting both emit
    # their tables under the NOT PUBLISHABLE banner, so there is no publication
    # for this to refuse. A two-build sitting is asked it too, its tree's arm
    # publishing.
    if cfg.publishable and not {f.id for f in register.FIGURES} <= {f.id for f in figures}:
        refusals = borrowing.publication_refusals(figures)
        if refusals:
            parser.error(
                "this sitting would publish outside the document's session stamp: "
                + "; ".join(refusals)
                + ". Take the whole doc (`--all`), which re-stamps it, or `--alone` for a "
                "diagnostic sitting, whose tables come back marked NOT PUBLISHABLE."
            )
    problems = sitting_location_problems(cfg, figures) or cfg.make_directories(**device_areas(figures))
    if problems:
        parser.error("this sitting needs what this machine does not give: " + "; ".join(problems))
    # The shipped binary, built in the first second, before the run directory
    # exists, and about provenance rather than existence. `print` rather than
    # the sitting's log, which `emit` has not opened yet — a build that fails
    # here must not leave an empty run directory behind it.
    image.ensure_pgdt_binary(cfg, lambda msg: print(msg, flush=True))
    # The baseline beside it, and the tree's aligned leg, before the first
    # reading for the same reason.
    if cfg.baseline:
        checkout.ensure_baseline_binary(cfg, lambda msg: print(msg, flush=True))
        checkout.ensure_tree_binary(cfg, lambda msg: print(msg, flush=True))
    if not cfg.dry_run and not cfg.bin_pgdt.exists():
        parser.error(
            f"{cfg.bin_pgdt} is missing, and PGDT_MEASURE_BIN names a binary this harness does "
            f"not build. Point it at one that exists, or unset it and let the harness build "
            f"{config.REGISTER_BIN}."
        )
    return emit.emit(cfg, figures)


def device_areas(figures) -> dict[str, bool]:
    """Which device staging areas the selected figures read, as `Config`'s
    location methods take them."""
    return {"nvme": any(f.nvme_inputs for f in figures), "hdd": any(f.hdd_inputs for f in figures)}


def sitting_location_problems(cfg: config.Config, figures) -> list[str]:
    """What the selected figures need that this machine does not give: the
    cache and the build root always, the NVMe and HDD staging areas and the
    koji download where a figure reads them."""
    problems = cfg.location_problems(**device_areas(figures))
    wanted = {n for f in figures for n in f.read_inputs}
    if "koji_xz" in wanted:
        problem = config.location_problem(config.KOJI_XZ, config.from_env(config.KOJI_XZ))
        if problem:
            problems.append(problem)
    return problems


if __name__ == "__main__":
    raise SystemExit(main())
