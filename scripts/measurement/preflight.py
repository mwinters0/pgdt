"""What is refused before the first reading: an apparatus that cannot run, a container limit the
machine cannot hold, a mount the container cannot see, a counter that does not count, a cpuset the
runtime cannot honour, an elevation that does not run the committed helper, a quiet command without
its undo."""

from __future__ import annotations

import os
import shlex
import shutil
import subprocess
import time
from pathlib import Path
from typing import Callable, Sequence
from typing import TYPE_CHECKING

import contained
import container_runtime
import pgdt_elevate
import release

from measurement import formatting
from measurement import machine_state
from measurement import parsing
from measurement import quieting
from measurement.builds import image

if TYPE_CHECKING:
    from measurement.config import Config
    from measurement.figures.declaration import Figure


def counter_preflight(cfg: Config, log: Callable[[str], None]) -> list[str]:
    """`count-instructions` around `/bin/true` in the pinned image, under
    `COUNT_INSTRUCTIONS_CAPS`, before a counted figure's first reading: one
    problem line where it does not count there.

    **Run only where a selected figure counts**, so a machine whose kernel or
    runtime refuses the counter can still take every figure that reads none.
    The count is logged, never published: it is the dynamic loader's and
    `true`'s, the floor no counted leg stands on, since the counter is enabled
    at the command's `exec` and counts nothing of its own."""
    try:
        counter = image.ensure_count_instructions_binary(cfg, log)
    except (RuntimeError, subprocess.CalledProcessError, release.ReleaseError) as exc:
        return [f"`count-instructions` could not be built: {exc}"]
    if cfg.dry_run:
        return []
    argv = [
        *cfg.run_argv(), "--rm",
        *(a for cap in parsing.COUNT_INSTRUCTIONS_CAPS for a in ("--cap-add", cap)),
        "-v", f"{counter}:{parsing.COUNT_INSTRUCTIONS}:ro",
        cfg.image, parsing.COUNT_INSTRUCTIONS, "/bin/true",
    ]
    proc = subprocess.run(argv, text=True, capture_output=True)
    try:
        count = parsing.parse_instructions(proc.stderr)
    except ValueError:
        count = None
    if proc.returncode != 0 or count is None:
        tail = " / ".join(proc.stderr.strip().splitlines()[-PREFLIGHT_STDERR_LINES:])
        return [
            f"`count-instructions` around /bin/true does not count in {cfg.image} "
            f"(exit {proc.returncode}: {tail}): the kernel's `perf_event_paranoid` or the "
            "runtime's seccomp profile refuses `perf_event_open`, so no counted figure can be taken"
        ]
    log(
        f"count-instructions floor: {count} instructions:u around /bin/true in the pinned "
        "image — never published"
    )
    return []

#: What `apparatus_preflight` quotes of a refused start: the tail of its
#: stderr, which is where the loader names the symbol version it lacks.
PREFLIGHT_STDERR_LINES = 3


def apparatus_preflight(cfg: Config, log: Callable[[str], None]) -> list[str]:
    """The two binaries every figure mounts, started in the pinned image before
    the first reading, one problem line for each that does not start.

    **`pgdt --version` must start there.** The image is the release image's
    base (`register_image`), so a binary the release image built links
    against the glibc it runs under and starts by construction; what fails
    here is a binary built anywhere else — `PGDT_MEASURE_BIN` naming a host
    build — which would fail every leg, so it is refused before the first.

    **`peak-rss` around `/bin/true`** proves it starts there, and its reading
    is the floor every resident reading stands on — the spawning side's share
    it bounds (`crates/peak-rss/src/main.rs`) — logged, never published.

    **A build the release image refuses is a problem here**, as one that
    fails is: the host short of its memory (`release.refuse_short`), or a
    runtime that cannot honour the cpuset leaving the host its reserved cores
    (`release.refuse_cpuset`)."""
    if cfg.dry_run:
        image.ensure_peak_rss_binary(cfg, log)
        return []
    try:
        peak = image.ensure_peak_rss_binary(cfg, log)
    except (RuntimeError, subprocess.CalledProcessError, release.ReleaseError) as exc:
        return [f"`peak-rss` could not be built: {exc}"]
    base = [
        *cfg.run_argv(), "--rm",
        "-v", f"{cfg.bin_pgdt}:/pgdt:ro",
        "-v", f"{peak}:{parsing.PEAK_RSS}:ro",
        cfg.image,
    ]

    def start(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        return subprocess.run([*base, *argv], text=True, capture_output=True)

    def tail(proc: subprocess.CompletedProcess[str]) -> str:
        return " / ".join(proc.stderr.strip().splitlines()[-PREFLIGHT_STDERR_LINES:])

    problems = []
    pgdt = start(["/pgdt", "--version"])
    if pgdt.returncode != 0:
        problems.append(
            f"{cfg.bin_pgdt} does not start in the pinned image {cfg.image} "
            f"(exit {pgdt.returncode}: {tail(pgdt)}): it was not built in the release image, "
            "whose base this is — unset PGDT_MEASURE_BIN and let the harness build it there, "
            "or point it at a binary `release.py build` made"
        )
    floor = start([parsing.PEAK_RSS, "/bin/true"])
    readings = parsing.MAXRSS_RE.findall(floor.stderr)
    if floor.returncode != 0 or len(readings) != 1:
        problems.append(
            f"`peak-rss` around /bin/true does not report one reading in {cfg.image} "
            f"(exit {floor.returncode}: {tail(floor)})"
        )
    else:
        log(
            f"peak-rss floor: {formatting.fmt_mib(int(readings[0]))} around /bin/true in the pinned "
            "image — what a resident reading stands on, never published"
        )
    return problems


def cpuset_preflight(cfg: Config) -> list[str]:
    """A sitting pinning legs (`--pin-cpus`, `Arm.pinned`) held to a runtime
    that honours `--cpuset-cpus`, which pins each (`Session.leg_cpus`): one
    problem line where it does not (`container_runtime.cpuset_refusal`).

    **Before the first reading, not at the first pinned leg**: a rootless
    runtime without `cpuset` delegated starts no container given one, so the
    sitting would end at that leg. It starts nothing, so a dry run is held to
    it too."""
    if not any(arm.pinned for arm in cfg.arms):
        return []
    refusal = container_runtime.cpuset_refusal(cfg.container_argv())
    if refusal is None:
        return []
    return [f"`--pin-cpus {cfg.pin_cpus}` pins legs by `--cpuset-cpus`; {refusal}"]


def quiet_preflight(cfg: Config) -> list[str]:
    """The quiet command and its undo (`quieting.Quieting`), held to being
    both set or neither, each to splitting as a command line whose program is
    there: one problem line for each that is not.

    An undo that could not start would be found only at the sitting's end,
    with the machine left quieted. It runs neither, so a dry run is held to it
    too."""
    problems: list[str] = []
    empty: dict[str, bool] = {}
    for var, command in ((quieting.QUIET_VAR, cfg.quiet), (quieting.UNQUIET_VAR, cfg.unquiet)):
        try:
            argv = shlex.split(command)
        except ValueError as exc:
            problems.append(f"{var} does not split as a command line ({exc}): {command}")
            continue
        empty[var] = not argv
        if argv and shutil.which(argv[0]) is None:
            problems.append(f"{var} runs {argv[0]!r}, which is no program on this machine's PATH")
    if len(empty) == 2 and len(set(empty.values())) == 2:
        unset, given = sorted(empty, key=empty.__getitem__, reverse=True)
        problems.append(
            f"{given} is set and {unset} is not: one quiets the machine for a sitting and the other "
            "undoes it, so set both or neither"
        )
    return problems


#: What a refused elevation is told to do: where sudo asks for a password,
#: the helper's root-owned copy and the rule naming it, and the two variables
#: pointing the harness at them.
ELEVATION_FIX = (
    "where sudo asks for a password, run `python3 scripts/machine_setup.py apply` to install "
    "the helper's root-owned copy and the sudoers rule naming it, then set "
    'PGDT_MEASURE_SUDO="sudo -n" and PGDT_MEASURE_ELEVATE=/usr/local/libexec/pgdt-elevate '
    "(`CONTRIBUTING.md`, \"System changes\")"
)


def drops_caches(figures: Sequence[Figure]) -> bool:
    """Whether any of `figures` is taken in a regime that drops the page cache
    before every rep (`Regime.drops_caches`): the one elevation a sitting
    cannot go on without."""
    return any(
        machine_state.regime_spec(token).drops_caches
        for fig in figures
        for token in fig.stage.split("+")
        if token not in machine_state.NON_REGIME_STAGES
    )


def elevation_preflight(cfg: Config, log: Callable[[str], None], required: bool) -> list[str]:
    """The elevation helper's `identity` action, run as every elevation is
    (`Config.elevation`), before the first reading: a problem line where what
    ran is not the committed `pgdt_elevate.py`, and, where the sitting
    `required` elevation, where it does not run.

    **Required only where a regime drops the page cache** (`drops_caches`;
    `--count-cells` where a cell does), which fails the figure at its first
    cold rep otherwise. The sitting's other elevations are best-effort and
    stay so: the scheduler's knobs are recorded as not read
    (`machine_state.llc_balancing`), and a `--pin-governor` that fails leaves
    the sitting unpinned and unpublishable. So where nothing requires it, a
    helper that does not run is logged and the sitting goes on. **A stale
    copy is refused wherever it runs**, required or not: it would answer the
    knobs' read, or pin the governor, by code the checkout no longer holds. A
    dry run elevates nothing, and says what it would have run."""
    argv = [*cfg.elevation, "identity"]
    if cfg.dry_run:
        log(f"elevation: `{shlex.join(argv)}` not run: a dry run elevates nothing")
        return []
    try:
        proc = subprocess.run(argv, text=True, capture_output=True, stdin=subprocess.DEVNULL)
    except OSError as exc:
        failure = f"the elevation helper did not start (`{shlex.join(argv)}`: {exc})"
    else:
        tail = " / ".join(proc.stderr.strip().splitlines()[-PREFLIGHT_STDERR_LINES:])
        failure = f"`{shlex.join(argv)}` failed (exit {proc.returncode}: {tail})" if proc.returncode else None
    if failure is not None:
        if required:
            return [f"{failure}, so no cold rep can drop the page cache; {ELEVATION_FIX}"]
        log(
            f"elevation: {failure}; nothing selected drops the page cache, so the sitting goes on "
            "and the scheduler's knobs are recorded as not read"
        )
        return []
    want = pgdt_elevate.identity()
    got = proc.stdout.strip()
    if got != want:
        return [
            f"{cfg.elevate} is not the committed scripts/pgdt_elevate.py: it answers {got or 'nothing'}, "
            f"the checkout's is {want}; run `python3 scripts/machine_setup.py apply` to install the "
            "checkout's"
        ]
    log(f"elevation: `{shlex.join(cfg.elevation)}`, the committed helper")
    return []


def memory_preflight(cfg: Config, figures: Sequence[Figure], machine: int) -> list[str]:
    """Each container a selected figure's legs run in — the sweep's
    (`Config.memory`), the figure's own (`Figure.memory`) or a leg's own
    (`Figure.leg_memory`) — held to `contained.MAX_FRACTION` of `machine`, the
    memory of the machine the sweep runs on: one problem line for each past it,
    as `contained.py` refuses its own `--memory`.

    **One ceiling for every container a reading runs in**: a limit near the
    machine's is no limit, whether a figure, a leg or a hand run states it, and
    a container sized on a larger machine is refused here rather than run past
    it."""
    problems: list[str] = []
    for what, memory in (
        ("the sweep's container (PGDT_MEASURE_MEMORY)", cfg.memory),
        *((f"{fig.id}'s container", fig.memory) for fig in figures if fig.memory),
        *(
            (f"a {fig.id} leg's own container", memory)
            for fig in figures
            for memory in fig.leg_memory
        ),
    ):
        try:
            contained.check_memory(memory, machine, what)
        except ValueError as exc:
            problems.append(str(exc))
    return problems


def mount_preflight(cfg: Config, dirs: Sequence[Path]) -> list[str]:
    """Each staging directory read back from inside a container before the
    first reading, one problem line for each whose contents it does not see.

    **The harness stages in its own mount namespace and the container runtime
    mounts from the daemon's**, and the two need not agree: a process with a
    private `/tmp` or `/var/tmp` stages, and unlinks, in its own copy, while
    every container reads the runtime's — inputs an earlier sitting left, and
    a cache an earlier build wrote, found twenty minutes in or never. A nonce
    written from here and read there is the one test of that, and it costs one
    container start. A session under a `PrivateTmp` unit sits in PID 1's mount
    namespace instead (`sudo nsenter -t 1 -m`, `setpriv` back to the user)."""
    if cfg.dry_run:
        return []
    nonce = f"{os.getpid()}-{time.time_ns()}"
    probe = f".mount-probe-{nonce}"
    problems: list[str] = []
    written: list[Path] = []
    for d in dict.fromkeys(dirs):
        try:
            d.mkdir(parents=True, exist_ok=True)
            (d / probe).write_text(nonce)
            written.append(d)
        except OSError as exc:
            problems.append(f"{d} could not take the mount probe: {exc}")
    if not written:
        return problems
    argv = [*cfg.run_argv(), "--rm"]
    for i, d in enumerate(written):
        argv += ["-v", f"{d}:/probe/{i}:ro"]
    script = "; ".join(f"cat /probe/{i}/{probe} 2>/dev/null; echo" for i in range(len(written)))
    try:
        proc = subprocess.run([*argv, cfg.image, "bash", "-c", script], text=True, capture_output=True)
    finally:
        for d in written:
            (d / probe).unlink(missing_ok=True)
    if proc.returncode != 0:
        tail = " / ".join(proc.stderr.strip().splitlines()[-PREFLIGHT_STDERR_LINES:])
        return [*problems, f"the mount probe did not start in {cfg.image} (exit {proc.returncode}: {tail})"]
    seen = proc.stdout.split("\n")
    for i, d in enumerate(written):
        got = seen[i] if i < len(seen) else ""
        if got != nonce:
            problems.append(
                f"{d} is not what a container mounts at that path: a probe written there "
                f"reads back {'nothing' if not got else repr(got)} inside one. This process "
                "and the container runtime see different directories — a private /tmp or "
                "/var/tmp, say — so every run would read the runtime's copy instead of what "
                "is staged. Run the sweep from a shell sharing the runtime's mount namespace"
            )
    return problems
