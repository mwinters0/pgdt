"""Where this machine's sessions and scripts write under `runs/`.

**`PGDT_MACHINE` names the machine's own directory there** (`RUNS`), so that
`runs/` can be shared between machines, each writing under its own name and
reading the rest (`CONTRIBUTING.md`, "Working from more than one machine").
The names below it are fixed, a figure's binaries' and a recipe's recordings'
among them, and a pass `check.py` recorded answers for its tree without saying
where it ran: in one directory for two machines, one's would stand for the
other's. Unset, it is `runs/` itself, which is one machine's.

The name is a directory's and no reading's identity: nothing compares by it.
"""

from __future__ import annotations

import os
import re
from pathlib import Path

#: A machine's name: one path component, no separator and no leading dot, so
#: that it is a directory of `runs/` itself and never hidden.
NAME_RE = re.compile(r"[A-Za-z0-9_][A-Za-z0-9._-]*")


def runs_dir(machine: str) -> Path:
    """The directory the machine so named writes in, relative to the
    repository; `runs/` itself for one with no name."""
    if not machine:
        return Path("runs")
    if NAME_RE.fullmatch(machine) is None:
        raise SystemExit(
            f"PGDT_MACHINE is {machine!r}, and it names one directory under `runs/`: "
            "letters, digits, `.`, `_` and `-`, not opening with `.` or `-`"
        )
    return Path("runs") / machine


#: This machine's.
RUNS = runs_dir(os.environ.get("PGDT_MACHINE", ""))
