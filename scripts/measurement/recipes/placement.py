"""The placement recipe: where each chunk a reader scans was written and where
it was scanned (`pgdt::placement`), joined to the probe's windows
(`measurement.placement`), read by the introspection build over every reader
(`docs/design/threading.md`, "Open questions"). An attribution is no figure,
so printed."""

from __future__ import annotations

import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Callable, Sequence

import release

from measurement import config
from measurement import git
from measurement import inputs
from measurement import machine_state
from measurement import memory_model
from measurement import shapes
from measurement.builds import image
from measurement.recipes import profile


#: The build every event is read off: the harness's own instrument, in its
#: target directory (`leg_binaries`' instrument build), never timed.
PLACEMENT_BUILD = release.Build(features=("introspect",))

#: That build's target directory under `image.image_target_dir`.
PLACEMENT_TARGET = "introspect"

#: What every run states: the probe's windows and the chunks' placement, both
#: at `debug`, and nothing else raised (`parsing.PROBE_ENV`'s variable).
PLACEMENT_ENV = "PGDT_LOG=pgdt::probe=debug,pgdt::placement=debug"

#: The warm `parse` legs, as `(input, counts)`: every reader shape the fix may
#: touch -- a `COPY` block's pieces, an `INSERT` run's, and an `.xz` file's
#: decode -- at one, two and stating none (`None`), the counts
#: `parallel-scan-throughput`'s `parse` rows and its unstated row run.
WARM_LEGS: tuple[tuple[str, tuple[int | None, ...]], ...] = (
    ("control", (1, 2, None)),
    ("insert_run", (1, 2, None)),
    ("control_xz", (1, 2, None)),
)

#: The cold leg: `control` stating no count, read off the NVMe after a
#: `drop_caches`, the one device whose read does not drown the placement.
COLD_INPUT = "control"

#: The input both query legs replay: `pgdt query`'s `current_thread` runtime
#: and `sql`'s multi-thread one, each stating no count.
QUERY_INPUT = "control"

#: How many times each leg is read: placement moves run to run, and three runs
#: say how far.
PLACEMENT_REPS = 3

#: The equal-CPU control's input, and the counts each arm is read at: stating
#: none, so the climb's ceiling is the arm's CPUs, and two, the ceiling of two
#: a `COPY` block's climb reads at a pass's opening.
CONTROL_INPUT = "control"
CONTROL_JOBS: tuple[int | None, ...] = (None, 2)

#: The cache-aware scheduling toggle's input and count: `control` stating
#: none, the pass whose windows settle over its opening.
TOGGLE_INPUT = "control"


@dataclass(frozen=True)
class ControlArms:
    """Reading 2's arms, as `(name, cpus)`, and a sentence for each pair left
    out, which the recipe prints where the arms would have run."""

    arms: tuple[tuple[str, frozenset[int]], ...]
    dropped: tuple[str, ...] = ()


def control_arms(
    groups: Sequence[frozenset[int]],
    cores_of: Callable[[frozenset[int]], list[frozenset[int]]] = release.physical_cores,
) -> ControlArms:
    """Reading 2's arms off the machine's L3 groups (`machine_state.l3_groups`)
    and each group's physical cores: two cores without SMT in one L3 against
    two in two, the same first core in each; and one L3's every CPU, SMT
    siblings included, against as many cores without SMT taken from the first
    L3 on into the second. **Each pair differs in the domain count alone**, or
    in it and SMT together.

    **A pair whose arms are one set is dropped, saying why**: on a machine
    without SMT one L3's CPUs are its cores, so the second pair's arms
    coincide, and its question, SMT and the domain count together, has none to
    read; its arms run under their names would read one placement twice.

    Refused (`ValueError`) on a machine that cannot place them: fewer than two
    L3 groups, fewer than two cores in the first or none in the second, or
    too few cores across the two to match the first group's CPUs."""
    if len(groups) < 2:
        raise ValueError(f"the equal-CPU control needs two L3 groups and this machine has {len(groups)}")
    first, second = (cores_of(g) for g in groups[:2])
    if len(first) < 2 or not second:
        raise ValueError("the equal-CPU control needs two cores in the first L3 group and one in the second")
    primary = [min(core) for core in (*first, *second)]
    wide = len(groups[0])
    if len(primary) < wide:
        raise ValueError(f"{len(primary)} cores across two L3 groups cannot match one group's {wide} CPUs")
    pairs = (
        (
            ("two-one-l3", frozenset({min(first[0]), min(first[1])})),
            ("two-two-l3s", frozenset({min(first[0]), min(second[0])})),
        ),
        (("six-one-l3-smt", frozenset(groups[0])), ("six-two-l3s", frozenset(primary[:wide]))),
    )
    arms: list[tuple[str, frozenset[int]]] = []
    dropped: list[str] = []
    for one, other in pairs:
        if one[1] == other[1]:
            dropped.append(
                f"{one[0]} and {other[0]} dropped: both are CPUs {release.cpu_list(one[1])}, "
                "one L3's CPUs being its cores without SMT, so the pair has no difference to read."
            )
        else:
            arms += [one, other]
    return ControlArms(tuple(arms), tuple(dropped))


def sitting_dir(cfg: config.Config, commit: str) -> Path:
    """Where one sitting's logs and their join go: a directory of its own
    under `Config.out_dir`, named for the commit its build reads."""
    return cfg.out_dir / f"placement-{commit[:8]}"


def placement_argv(jobs: int | None, source: Path | str, cache: Path | str) -> list[str]:
    """The `pgdt parse` arguments of `parallel-scan-throughput`'s `parse` row at
    `jobs`, or of its unstated row where `jobs` is `None`, over `source` and
    writing `cache`: `_script`'s `parse-jobs-<n>` and `PARALLEL_UNSTATED`, which
    `test_placement.py` holds them to flag for flag."""
    if jobs is not None and jobs not in shapes.PARALLEL_JOBS:
        raise ValueError(f"{jobs} is not a `parse` row the figure carries")
    return [
        "parse",
        "--source", str(source),
        "--cache", str(cache),
        *(["--jobs", str(jobs)] if jobs is not None else []),
        "--memory", str(memory_model.stated_allowance(shapes.PARALLEL_BUDGET)),
        *shapes.NO_STATISTICS.split(),
    ]


def _counted(jobs: int | None) -> str:
    """A count's name in a log's stem."""
    return "unstated" if jobs is None else str(jobs)


def placement_recipe(cfg: config.Config, commit: str, control: ControlArms | None = None) -> str:
    """The whole sequence, with every path filled in, its logs written into
    `sitting_dir` for `commit`, the commit the build reads.

    **What it answers** is where each chunk's write and scan ran, chunk by
    chunk, on every reader: the mapping pass's pieces, its serial loop, an
    `.xz` file's decode and a query's replay under both runtimes. Each run's
    stderr is its log; the join prints, a window a line, how many of its
    chunks were written and scanned in one L3 and how many crossed.

    **What would falsify the crossing**, stated before any run: a slow
    window's chunks crossing L3 domains no more often than a settled window's
    (reading 1); the domain count, if the two-core pair's arms read alike
    (reading 2, its arms `control`'s, this machine's `control_arms` unless
    named); the kernel's aggregation, if off and on settle alike (reading 3).
    Reading 3's arms are an hour apart in one sitting, and two arms of one
    configuration that far apart have read disjoint, so it reads each arm as
    it ran and never a verdict between them.
    Reading 4's prototype is a throwaway build, read through these same lines,
    which this recipe does not print.

    **Every line running a binary runs it in a container**, the figure's own
    (`shapes.PARALLEL_MEMORY`), so each `parse` resolves the arrangement the
    figure's row did. Warm inputs are staged on tmpfs by a host copy; the cold
    leg's on the NVMe, its page cache dropped before each run. None of it is
    timed, and the events are attribution, never a figure (`measurements.md`,
    "What an instrument can see, and what only a sitting can")."""
    warm = cfg.warm_dir
    out = sitting_dir(cfg, commit)
    target = image.image_target_dir(cfg, PLACEMENT_TARGET)
    binary = PLACEMENT_BUILD.binary(target)
    c = profile.contained_prefix(cfg, shapes.PARALLEL_MEMORY)
    cache = warm / "placement.pgdt"
    staged = list(dict.fromkeys([*(name for name, _ in WARM_LEGS), QUERY_INPUT]))
    control = control_arms(machine_state.l3_groups()) if control is None else control
    enabled = machine_state.LLC_BALANCING / "enabled"
    if cfg.nvme_dir is None:
        raise ValueError("the cold leg reads the NVMe, and PGDT_MEASURE_NVME_DIR names none")
    cold = cfg.nvme_dir / inputs.input_file(COLD_INPUT)

    lines: list[str] = []
    step = 0

    def head(*text: str) -> None:
        """A numbered step, numbered as emitted rather than by literal."""
        nonlocal step
        lines.extend([f"# {step}. {text[0]}", *(f"#    {t}" for t in text[1:])])
        step += 1

    def run(stem: str, argv: str) -> str:
        """`argv` run contained under `PLACEMENT_ENV`, its stderr `stem`'s log."""
        return f"{c} env {PLACEMENT_ENV} {argv} >/dev/null 2>{out / stem}.log"

    head(
        "The introspection build, in the release image and the harness's own",
        "instrument directory; never timed.",
    )
    lines += [profile.recipe_build_line(PLACEMENT_BUILD, target), ""]

    head("Each input generated where its stamp is not the harness's, staged warm, and the cold one on the NVMe.")
    lines.append(f"mkdir -p {warm} {out}")
    for name in staged:
        lines += [
            profile.generate_line(cfg, name),
            f"cp -n {cfg.cache_dir / inputs.input_file(name)} {warm / inputs.input_file(name)}",
        ]
    lines += [f"cp -n {cfg.cache_dir / inputs.input_file(COLD_INPUT)} {cold}", ""]

    head("Reading 1, warm: each input's `parse` at each count, a log apiece.")
    for name, counts in WARM_LEGS:
        dump = warm / inputs.input_file(name)
        for jobs in counts:
            for rep in range(1, PLACEMENT_REPS + 1):
                argv = " ".join(placement_argv(jobs, dump, cache))
                lines += [f"rm -f {cache}", run(f"parse-{name}-{_counted(jobs)}-{rep}", f"{binary} {argv}")]
    lines.append("")

    head("Reading 1, cold: `control` off the NVMe stating no count, its page cache dropped first.")
    for rep in range(1, PLACEMENT_REPS + 1):
        argv = " ".join(placement_argv(None, cold, cache))
        lines += [
            f"rm -f {cache}",
            f"{cfg.sudo} sh -c 'sync; echo 3 > /proc/sys/vm/drop_caches'",
            run(f"parse-{COLD_INPUT}-nvme-unstated-{rep}", f"{binary} {argv}"),
        ]
    lines.append("")

    head(
        "Reading 2: the equal-CPU control, each arm confined by `taskset` inside",
        "its container, at each count.",
        *control.dropped,
    )
    dump = warm / inputs.input_file(CONTROL_INPUT)
    for arm, cpus in control.arms:
        for jobs in CONTROL_JOBS:
            for rep in range(1, PLACEMENT_REPS + 1):
                argv = " ".join(placement_argv(jobs, dump, cache))
                stem = f"parse-{CONTROL_INPUT}-{arm}-{_counted(jobs)}-{rep}"
                lines += [
                    f"rm -f {cache}",
                    f"{c} taskset -c {release.cpu_list(cpus)} env {PLACEMENT_ENV} {binary} {argv} "
                    f">/dev/null 2>{out / stem}.log",
                ]
    lines.append("")

    head(
        "Reading 3: the kernel's cache-aware scheduling off, then on, then as it was;",
        "every sitting records its knobs (`machine_state.llc_balancing`).",
    )
    dump = warm / inputs.input_file(TOGGLE_INPUT)
    lines.append(f"was=$({cfg.sudo} cat {enabled})")
    for state, value in (("off", 0), ("on", 1)):
        lines.append(f"{cfg.sudo} sh -c 'echo {value} > {enabled}'")
        for rep in range(1, PLACEMENT_REPS + 1):
            argv = " ".join(placement_argv(None, dump, cache))
            lines += [f"rm -f {cache}", run(f"parse-{TOGGLE_INPUT}-llc-{state}-unstated-{rep}", f"{binary} {argv}")]
    lines += [f"{cfg.sudo} sh -c \"echo $was > {enabled}\"", ""]

    head(
        "Reading 5: a query's replay over a data-level cache built beside the dump,",
        "under `pgdt query` and under `sql`, each stating no count.",
    )
    dump = warm / inputs.input_file(QUERY_INPUT)
    lines += [
        f"rm -f {dump}.pgdt",
        f"{c} {binary} parse --source {dump} --cache {dump}.pgdt "
        f"--jobs {shapes.SWEEP_JOBS} {shapes.GATHER_STATISTICS} >/dev/null",
    ]
    env, argv = shapes.parallel_scan_invocation(None, str(dump))
    for rep in range(1, PLACEMENT_REPS + 1):
        lines.append(
            run(
                f"query-{QUERY_INPUT}-unstated-{rep}",
                f"{binary} query --source {dump} --cache {dump}.pgdt --table public.perf "
                "--statistics none --schema-mode typed",
            )
        )
        sql = shapes.dfcli_shell(env, f"{binary} sql", argv).lstrip()
        lines.append(f"{c} env {PLACEMENT_ENV} {sql} >/dev/null 2>{out / f'sql-{QUERY_INPUT}-unstated-{rep}'}.log")
    lines.append("")

    head("The join: every log, a window a line (`measurement.placement`).")
    lines += [f"(cd scripts && uv run python -m measurement.placement {out}/*.log) >{out}/joined.txt", ""]

    head("Tear down: tmpfs is 16 G and these inputs do not fit beside a sweep's.")
    lines.append(
        f"rm -f {' '.join(str(warm / inputs.input_file(n)) for n in staged)} {cache} {dump}.pgdt"
    )
    return "\n".join(lines)


def cmd_placement() -> int:
    cfg = config.Config()
    if config.refused(cfg.location_problems(nvme=True), "--placement-recipe"):
        return 2
    commit = git.resolve_commit("HEAD")
    if commit is None:
        print("--placement-recipe refused: HEAD names no commit to name the sitting for.", file=sys.stderr)
        return 2
    try:
        recipe = placement_recipe(cfg, commit)
    except ValueError as exc:
        print(f"--placement-recipe refused: {exc}.", file=sys.stderr)
        return 2
    print(
        "# A placement reading is not a figure: no medians, no apparatus gate, no\n"
        "# marker in measurements.md. Each log is a runs/ artifact, in the\n"
        "# sitting's own directory, read for where each chunk was written and\n"
        "# scanned. Minutes, so not a detached job.\n"
    )
    print(recipe)
    return 0
