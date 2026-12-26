#!/usr/bin/env python3
"""The memory facts every container run of ours reads: a limit as bytes, the
host's memory, the limit a build or a suite runs under, and which processes
the kernel kills where the host runs out.

A leaf, imported by `release.py`, `check.py` and `contained.py`, each of which
reads these and none of which can import another for them: `release.py`
imports `check.py`, and `contained.py` imports `release.py`. Each name is
stated here once, and the three import it.

Run, it prints each fact as this host reads it.

Usage:

    cd scripts && uv run memory_limits.py
    cd scripts && uv run python -m unittest test_memory_limits
"""

from __future__ import annotations

import argparse
import os
import re
from pathlib import Path
from typing import Sequence

#: The memory limit of every container run that builds or tests and states none
#: of its own: a whole-workspace test build links dozens of binaries at once,
#: and this machine's rule is a limit on every such run. The smoke run alone has
#: none (`release_ci.py`, `smoke_argv`).
#: It is above an arm64 runner's memory, so running out there loses the runner
#: rather than killing `ld`; nothing has read that job's time, memory or disk,
#: and a runner that cannot hold the build wants a job cap or a lighter test
#: profile, measured first.
MEMORY = os.environ.get("PGDT_RELEASE_MEMORY", "20g")
#: The limit of a release build for either target, one fat link at a time and
#: no debug information: the most such a build's container has peaked at, with
#: room (`runs/m422-build-peaks/`, `runs/m421-arm64-link/`). arm64's fits
#: only as `release.TARGET_RUSTFLAGS` has it built.
BUILD_MEMORY = os.environ.get("PGDT_RELEASE_MEMORY", "14g")

#: What is left of the memory the host has available as containers start, for
#: the host's own load to grow by while they run (`host_room`).
HOST_MARGIN = "2g"

#: The `oom_score_adj` each container `release.py` and `contained.py` start
#: states, which every process in it inherits. The kernel kills the highest
#: score first, and this one is above any a login session's processes carry,
#: where a container stating none takes its runtime's, below them all
#: (`docs/design/runtime-invariants.md`, "RT38").
OOM_SCORE_ADJ = 500

MEMINFO = Path("/proc/meminfo")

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
