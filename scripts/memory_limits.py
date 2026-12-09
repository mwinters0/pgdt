#!/usr/bin/env python3
"""The memory facts every container run of ours reads: a limit as bytes, the
host's memory, and the limit a build or a suite runs under.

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

#: The memory limit of every container run that builds or tests: a
#: whole-workspace test build links dozens of binaries at once, and this
#: machine's rule is a limit on every such run. The smoke run alone has none
#: (`release_ci.py`, `smoke_argv`).
#: It is above an arm64 runner's memory, so running out there loses the runner
#: rather than killing `ld`; nothing has read that job's time, memory or disk,
#: and a runner that cannot hold the build wants a job cap or a lighter test
#: profile, measured first.
MEMORY = os.environ.get("PGDT_RELEASE_MEMORY", "20g")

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


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.parse_args(argv)
    gib = 1024**3
    print(f"MEMORY {MEMORY} ({size_bytes(MEMORY) / gib:.2f} GiB)")
    print(f"MemTotal {machine_bytes() / gib:.2f} GiB")
    print(f"MemAvailable {available_bytes() / gib:.2f} GiB")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
