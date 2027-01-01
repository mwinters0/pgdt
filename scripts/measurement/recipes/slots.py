"""The slot-wait recipe: what a plain source's chunk pool keeps readers waiting
for on `parallel-scan-throughput`'s plain legs, read by the introspection
build. An instrument reading is no figure, so printed."""

from __future__ import annotations

import sys
from pathlib import Path

import release

from measurement import config
from measurement import git
from measurement import inputs
from measurement import memory_model
from measurement import parsing
from measurement import shapes
from measurement.builds import image
from measurement.figures import parallel
from measurement.recipes import profile


#: The build every count is read off: the harness's own instrument, in its
#: target directory (`leg_binaries`' instrument build), never timed.
SLOT_BUILD = release.Build(features=("introspect",))

#: That build's target directory under `image.image_target_dir`.
SLOT_TARGET = "introspect"

#: The legs counted, as `(input, family, counts)`: the `INSERT` shape's
#: `parse` along the figure's whole axis, the rows at and below four the
#: control that the pool's floor seats them; and the plain `COPY` `parse` and
#: provider legs at four and eight, where each stops.
SLOT_LEGS: tuple[tuple[str, str, tuple[int, ...]], ...] = (
    (*parallel.PARALLEL_INSERT_LEG[:2], shapes.PARALLEL_JOBS),
    ("control", "parse", (4, 8)),
    ("control", shapes.PARALLEL_SCAN, (4, 8)),
)

#: How many times each count is read: a wait's length moves run to run, and
#: three runs say how far.
SLOT_REPS = 3


def sitting_dir(cfg: config.Config, commit: str) -> Path:
    """Where one sitting's reports and their stderr go: a directory of its own
    under `Config.out_dir`, named for the commit its build reads, so two
    sittings' counts never mingle and each says what it counted."""
    return cfg.out_dir / f"slots-{commit[:8]}"


def slot_argv(family: str, jobs: int, source: Path | str, cache: Path | str) -> list[str]:
    """The `pgdt parse` arguments one `parse` leg of `parallel-scan-throughput`
    runs at `jobs`, over `source` and writing `cache`: `_script`'s
    `parse-jobs-<n>`, which `test_slots.py` holds them to flag for flag."""
    if family != "parse" or jobs not in shapes.PARALLEL_JOBS:
        raise ValueError(f"{family!r} at {jobs} is not a `parse` row the figure carries")
    return [
        "parse",
        "--source", str(source),
        "--cache", str(cache),
        "--jobs", str(jobs),
        "--memory", str(memory_model.stated_allowance(shapes.PARALLEL_BUDGET)),
        *shapes.NO_STATISTICS.split(),
    ]


def slot_recipe(cfg: config.Config, commit: str) -> str:
    """The whole sequence, with every path filled in, its reports written
    into `sitting_dir` for `commit`, the commit the build reads.

    **What it answers** is whether a plain source's readers wait in
    `BufferPool::obtain` for a chunk slot, the pool seating every reader
    announced (`docs/design/decisions.md`, "D4").
    Each run writes `slots_chunk_*` (`crates/pgdt/src/introspect.rs`): how
    many acquisitions were charged a slot, how many waited and for how long,
    and the span the pool was charged over. `waited_ns / span_ns` is how many
    readers stood waiting on average.

    **What would falsify D4's seating**, stated before any run: a wait at
    any count, however many readers ran (`shapes.PARSE_READER_CAP`, each
    run's own `scan arrangement` line in its log), is a reader the pool
    does not seat, `slots_chunk_slots_peak` saying how many it did. At two
    the pool seats every reader, so a wait there is a reader holding more
    than one slot, which
    `slots_chunk_charged_peak` then says. **A provider leg grants no wait**
    (`interior::granting_wait` is the interior split's alone, which no
    provider scan reaches), so its count must
    read every acquisition uncharged: a charged one there is a path this
    account has not named.

    **Every line running a binary runs it in a container**, the figure's own
    (`shapes.PARALLEL_MEMORY`), so each run resolves the arrangement the
    figure's row did; each run's stderr is kept beside its report, the
    `scan arrangement` line among it. **Warm, as the figure's warm column
    is**: inputs staged on tmpfs by a host copy. None of it is timed, and the
    counts are attribution, never a figure (`measurements.md`, "What an
    instrument can see, and what only a sitting can")."""
    warm = cfg.warm_dir
    out = sitting_dir(cfg, commit)
    target = image.image_target_dir(cfg, SLOT_TARGET)
    binary = SLOT_BUILD.binary(target)
    c = profile.contained_prefix(cfg, shapes.PARALLEL_MEMORY)
    cache = warm / "slots.pgdt"
    staged = list(dict.fromkeys(name for name, _, _ in SLOT_LEGS))

    lines: list[str] = [cfg.mkdir_line(), ""]
    step = 0

    def head(*text: str) -> None:
        """A numbered step, numbered as emitted rather than by literal."""
        nonlocal step
        lines.extend([f"# {step}. {text[0]}", *(f"#    {t}" for t in text[1:])])
        step += 1

    head(
        "The introspection build, in the release image and the harness's own",
        "instrument directory; never timed.",
    )
    lines += [profile.recipe_build_line(SLOT_BUILD, target), ""]

    head("Each input generated where its stamp is not the harness's, and staged warm.")
    lines.append(f"mkdir -p {warm} {out}")
    for name in staged:
        lines += [
            profile.generate_line(cfg, name),
            f"cp -n {cfg.cache_dir / inputs.input_file(name)} {warm / inputs.input_file(name)}",
        ]
    lines.append("")

    head(
        "The counts: each leg at each count, a report and its stderr apiece.",
        "A provider leg reads a cache its figure's builder writes beside the dump.",
    )
    for name, family, counts in SLOT_LEGS:
        dump = warm / inputs.input_file(name)
        if family == shapes.PARALLEL_SCAN:
            lines += [
                "",
                f"rm -f {dump}.pgdt",
                f"{c} {binary} parse --source {dump} --cache {dump}.pgdt "
                f"--jobs {shapes.SWEEP_JOBS} {shapes.GATHER_STATISTICS} >/dev/null",
            ]
        for jobs in counts:
            for rep in range(1, SLOT_REPS + 1):
                stem = out / f"introspect-slots-{family}-{name}-{jobs}-{rep}"
                report = f"{parsing.INSTRUMENT_OUT_VAR}={stem}.txt"
                if family == shapes.PARALLEL_SCAN:
                    env, argv = shapes.parallel_scan_invocation(jobs, str(dump))
                    run = shapes.dfcli_shell([report, *env], f"{binary} sql", argv).lstrip()
                    lines.append(f"{c} env {run} >/dev/null 2>{stem}.log")
                else:
                    argv = " ".join(slot_argv(family, jobs, dump, cache))
                    lines += [
                        f"rm -f {cache}",
                        f"{c} env {report} {binary} {argv} >/dev/null 2>{stem}.log",
                    ]
    lines.append("")

    head("Tear down: tmpfs is 16 G and these inputs do not fit beside a sweep's.")
    lines.append(
        f"rm -f {' '.join(str(warm / inputs.input_file(n)) for n in staged)} {cache} "
        f"{' '.join(str(warm / inputs.input_file(n)) + '.pgdt' for n in staged)}"
    )
    return "\n".join(lines)


def cmd_slots() -> int:
    cfg = config.Config()
    if config.refused(cfg.location_problems(), "--slot-recipe"):
        return 2
    commit = git.resolve_commit("HEAD")
    if commit is None:
        print("--slot-recipe refused: HEAD names no commit to name the sitting for.", file=sys.stderr)
        return 2
    print(
        "# A slot count is not a figure: no medians, no apparatus gate, no marker\n"
        "# in measurements.md. Each report is a runs/ artifact, in the sitting's\n"
        "# own directory, read for what keeps a plain source's readers waiting\n"
        "# (D4). Minutes, so not a detached job.\n"
    )
    print(slot_recipe(cfg, commit))
    return 0
