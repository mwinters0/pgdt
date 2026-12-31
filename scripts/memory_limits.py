#!/usr/bin/env python3
"""The memory facts every container run of ours reads: a limit as bytes, the
host's memory, the limit a build or a suite runs under, which processes the
kernel kills where the host runs out, and what a container's own counters say
it killed.

A leaf, imported by `release.py`, `check.py`, `contained.py`, `rpm.py`,
`container_runtime.py` and the harness, each of which reads these and none of
which can import another for them: `release.py` imports `check.py`, and
`contained.py` imports `release.py`. Each name is stated here once, and they
import it.

Run, it prints each fact as this host reads it.

Usage:

    cd scripts && uv run memory_limits.py
    cd scripts && uv run python -m unittest test_memory_limits
"""

from __future__ import annotations

import argparse
import os
import re
from dataclasses import dataclass
from pathlib import Path
from typing import Sequence

#: The memory limit of every container run that builds or tests and states none
#: of its own: a whole-workspace test build links dozens of binaries at once,
#: and this machine's rule is a limit on every such run. The smoke runs alone
#: have none (`release_ci.py`, `release_container.py`, `rpm.py`).
#: It is above the memory of either runner CI's suites build on, 16 GB each, so
#: running out there loses the runner rather than killing `ld`. Both have held
#: the build at every release, by a margin nothing has read; one that cannot
#: wants a job cap or a lighter test profile, measured first.
MEMORY = os.environ.get("PGDT_RELEASE_MEMORY", "20g")
#: The limit of a release build for either target, one fat link at a time and
#: no debug information: the most such a build's container has peaked at, with
#: room (`runs/m422-build-peaks/`, `runs/m421-arm64-link/`). arm64's fits
#: only as `release.TARGET_RUSTFLAGS` has it built.
BUILD_MEMORY = os.environ.get("PGDT_RELEASE_MEMORY", "14g")

#: What is left of the memory the host has available as containers start, for
#: the host's own load to grow by while they run (`host_room`).
HOST_MARGIN = "2g"

#: The `oom_score_adj` each container the scripts start states
#: (`container_runtime.run_argv`), which every process in it inherits. The kernel kills the highest
#: score first, and this one is above any a login session's processes carry,
#: where a container stating none takes its runtime's: nerdctl's is below them
#: all, and Docker's level with them
#: (`docs/design/runtime-invariants.md`, "RT38").
OOM_SCORE_ADJ = 500

MEMINFO = Path("/proc/meminfo")
#: A container's own cgroup v2 counters, as a process inside it reads them.
MEMORY_EVENTS = Path("/sys/fs/cgroup/memory.events")

_SIZE_RE = re.compile(r"^(\d+)([kmgt]?)b?$", re.IGNORECASE)


def size_bytes(size: str) -> int:
    """A container limit as bytes: `512m`, `4g`, `1073741824`."""
    match = _SIZE_RE.match(size.strip())
    if match is None:
        raise ValueError(f"not a memory size: {size!r}")
    number, unit = match.groups()
    return int(number) * 1024 ** "_kmgt".index(unit.lower() or "_")


def _meminfo(field: str, meminfo: Path) -> int:
    for line in meminfo.read_text().splitlines():
        if line.startswith(f"{field}:"):
            return int(line.split()[1]) * 1024
    raise ValueError(f"no {field} in {meminfo}")


def machine_bytes(meminfo: Path = MEMINFO) -> int:
    """The machine's memory, off `MemTotal`."""
    return _meminfo("MemTotal", meminfo)


def available_bytes(meminfo: Path = MEMINFO) -> int:
    """What the machine can give a new process now, off `MemAvailable`: the
    host's own load, its tmpfs and its other containers, taken off
    (`docs/design/runtime-invariants.md`, "RT8")."""
    return _meminfo("MemAvailable", meminfo)


def host_room(meminfo: Path = MEMINFO) -> int:
    """The bytes containers started now may hold between them: what the host
    has available, less `HOST_MARGIN`; negative where it has less."""
    return available_bytes(meminfo) - size_bytes(HOST_MARGIN)


def shortfall(limit: str, room: int) -> str | None:
    """What `room` lacks of `limit`, as a clause, or `None` where it fits."""
    short = size_bytes(limit) - room
    if short <= 0:
        return None
    gib = 1024**3
    return (
        f"its limit of {limit} is {short / gib:.1f} GiB past the {max(room, 0) / gib:.1f} GiB "
        f"this host has available less {HOST_MARGIN}"
    )


@dataclass(frozen=True)
class Events:
    """A container's two out-of-memory counters
    (`docs/design/runtime-invariants.md`, "RT9")."""

    #: The times it ran out of memory at its own limit, a process killed or not.
    oom: int
    #: The processes killed in it by any out-of-memory kill, the host's included.
    oom_kill: int

    @property
    def host_kill(self) -> bool:
        """Whether a process was killed with the container never at its own
        limit: for want of the host's memory."""
        return self.oom_kill > 0 and self.oom == 0


_EVENT_RE = re.compile(r"^(oom|oom_kill) (\d+)$", re.MULTILINE)


def parse_events(text: str) -> Events | None:
    """The counters a `memory.events` holds, or `None` where `text` lacks
    either: unknown, which is not zero."""
    counts = {name: int(n) for name, n in _EVENT_RE.findall(text)}
    return Events(**counts) if len(counts) == 2 else None


#: What opens the line `events_line` makes, and the line, wherever it falls in
#: a log: what a command printed last may not have ended its own.
_EVENTS_PREFIX = "the container's memory.events: "
_EVENTS_LINE_RE = re.compile(re.escape(_EVENTS_PREFIX) + r"(.*)\n?")


def events_line(path: Path = MEMORY_EVENTS) -> str:
    """This container's counters as one line of a log, read inside it once its
    command has ended; `take_events` reads the line back."""
    try:
        held = ", ".join(path.read_text().splitlines())
    except OSError as exc:
        held = f"unreadable ({exc.strerror or exc})"
    return _EVENTS_PREFIX + held


def take_events(log: str) -> tuple[str, Events | None]:
    """A container's output without its `events_line`, and the counters that
    line holds; `None` where it left none, killed whole or never started."""
    lines = _EVENTS_LINE_RE.findall(log)
    events = parse_events(lines[-1].replace(", ", "\n")) if lines else None
    return _EVENTS_LINE_RE.sub("", log), events


def kills(events: Events | None, limit: str, where: str) -> str | None:
    """What a container's counters say the kernel killed in it, as a line
    naming the container `where` and its `limit`, or `None` where it killed
    nothing. It claims no more than the two bear: a container that ran out at
    its limit may have lost a process to the host's want of memory as well."""
    if events is None:
        return f"whether the kernel killed a process in {where} is unknown: it left no count"
    if events.oom_kill == 0:
        return None
    killed = "1 process" if events.oom_kill == 1 else f"{events.oom_kill} processes"
    if events.host_kill:
        return (
            f"the kernel killed {killed} in {where} for want of the host's memory: "
            f"it never ran out at its own limit of {limit}"
        )
    times = "once" if events.oom == 1 else f"{events.oom} times"
    return f"the kernel killed {killed} in {where}, which ran out of memory at its limit of {limit} {times}"


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.parse_args(argv)
    gib = 1024**3
    print(f"MEMORY {MEMORY} ({size_bytes(MEMORY) / gib:.2f} GiB)")
    print(f"BUILD_MEMORY {BUILD_MEMORY} ({size_bytes(BUILD_MEMORY) / gib:.2f} GiB)")
    print(f"HOST_MARGIN {HOST_MARGIN}")
    print(f"OOM_SCORE_ADJ {OOM_SCORE_ADJ}")
    print(f"MemTotal {machine_bytes() / gib:.2f} GiB")
    print(f"MemAvailable {available_bytes() / gib:.2f} GiB")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
