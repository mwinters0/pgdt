#!/usr/bin/python3 -I
"""The measurement harness's only work as root, as named actions: each runs
this file's own fixed code on the kernel's own files, and takes no path and
no shell text from its caller.

usage: pgdt_elevate.py identity | drop-caches | governor <governor> <cpu-list> | llc-read | llc-write 0|1

* `identity` -- the SHA-256 of this file, which the harness compares with
  the committed copy's before a sitting's first reading
  (`measurement.preflight.elevation_preflight`), so a stale installed copy
  is refused up front;
* `drop-caches` -- `sync`, then 3 written to `/proc/sys/vm/drop_caches`:
  before every rep of a regime that drops the page cache;
* `governor <governor> <cpu-list>` -- `<governor>` written to each listed
  CPU's `scaling_governor`, the CPUs a kernel CPU list (`0-3,8-11`). Every
  CPU must exist and list the governor in its own
  `scaling_available_governors`, all checked before anything is written
  (`measurement.machine_state.GovernorPin`, which reads each back);
* `llc-read` -- each knob under `/sys/kernel/debug/sched/llc_balancing`, the
  kernel's cache-aware scheduling, as `<name>=<value>` lines, exiting 3
  where the directory is not there (`measurement.machine_state.llc_balancing`);
* `llc-write 0|1` -- that value written to its `enabled` (the placement
  recipe's toggle and restore), exiting 3 likewise.

Anything else exits 2 with the usage line, before touching anything.

**The harness runs it as `$PGDT_MEASURE_SUDO $PGDT_MEASURE_ELEVATE <action>`**
(`measurement.config.Config.elevation`). Where `sudo` is unrestricted, that
is this file, run in place. Where sudo asks for a password, a sudoers rule
for this file would be root for anyone who can write the checkout, so
`machine_setup.py` installs a root-owned copy outside it and a rule naming
that copy alone (`CONTRIBUTING.md`, "System changes").

The standard library is all it imports, and `-I` keeps the environment's
`PYTHONPATH` and the user's site directory out, since it runs as root under
the system `python3`. The paths are constants; `main`'s `root` stands a
directory in for `/` in its tests, and nothing on the command line moves it.

    cd scripts && uv run python -m unittest test_pgdt_elevate
"""

from __future__ import annotations

import hashlib
import os
import re
import sys
from pathlib import Path

DROP_CACHES = Path("/proc/sys/vm/drop_caches")
#: Where each CPU's cpufreq policy is, as `release.CPU_SYSFS` names it.
CPU_SYSFS = Path("/sys/devices/system/cpu")
#: The cache-aware scheduler's knobs (`CONFIG_SCHED_CACHE`): debugfs, which
#: only root reads.
LLC_BALANCING = Path("/sys/kernel/debug/sched/llc_balancing")
#: `llc-read`'s and `llc-write`'s exit where `LLC_BALANCING` is not there.
LLC_ABSENT = 3
#: The exit of a refusal: an unknown action, a wrong argument.
REFUSED = 2

USAGE = (
    "usage: pgdt_elevate.py identity | drop-caches | governor <governor> <cpu-list> "
    "| llc-read | llc-write 0|1"
)
CPU_LIST_RE = re.compile(r"^[0-9]+(-[0-9]+)?(,[0-9]+(-[0-9]+)?)*$")
LLC_VALUES = ("0", "1")


class Refused(Exception):
    """An argument this file does not act on, said before anything is done."""


def identity() -> str:
    """What `identity` prints: this file's SHA-256, as `sha256:<hex>`."""
    return "sha256:" + hashlib.sha256(Path(__file__).read_bytes()).hexdigest()


def _under(root: Path, path: Path) -> Path:
    return root / path.relative_to("/")


def _write(path: Path, value: str) -> None:
    with open(path, "w") as f:
        f.write(value)


def cpus(text: str, root: Path) -> list[int]:
    """The CPUs a kernel CPU list names, each checked to have a cpufreq
    policy under `root`, refused at the first that does not."""
    if not CPU_LIST_RE.match(text):
        raise Refused(f"not a CPU list: {text!r}")
    found: list[int] = []
    for part in text.split(","):
        lo, _, hi = part.partition("-")
        first, last = int(lo), int(hi or lo)
        if last < first:
            raise Refused(f"not a CPU list: {text!r}")
        # One CPU at a time, so a range past the machine is refused at its
        # first missing CPU rather than built whole.
        n = first
        while n <= last:
            if not (_under(root, CPU_SYSFS) / f"cpu{n}" / "cpufreq" / "scaling_governor").is_file():
                raise Refused(f"no CPU {n} with a cpufreq policy")
            if n not in found:
                found.append(n)
            n += 1
    return found


def governor(name: str, cpu_list: str, root: Path) -> None:
    """`name` written to each CPU's `scaling_governor`, once every CPU is
    known to offer it."""
    targets = cpus(cpu_list, root)
    for n in targets:
        try:
            offered = (_under(root, CPU_SYSFS) / f"cpu{n}" / "cpufreq" / "scaling_available_governors").read_text()
        except OSError:
            raise Refused(f"CPU {n} lists no available governors") from None
        if name not in offered.split():
            raise Refused(f"CPU {n} offers no governor {name!r} (it offers {' '.join(offered.split())})")
    for n in targets:
        _write(_under(root, CPU_SYSFS) / f"cpu{n}" / "cpufreq" / "scaling_governor", name)


def llc_read(root: Path, out) -> int:
    """Each knob's `<name>=<value>`, by name; one whose read fails is empty."""
    d = _under(root, LLC_BALANCING)
    if not d.is_dir():
        print(f"pgdt_elevate.py: {LLC_BALANCING} is not there", file=sys.stderr)
        return LLC_ABSENT
    for f in sorted(d.iterdir()):
        if not f.is_file():
            continue
        try:
            value = f.read_text().rstrip("\n")
        except OSError:
            value = ""
        print(f"{f.name}={value}", file=out)
    return 0


def llc_write(value: str, root: Path) -> int:
    if value not in LLC_VALUES:
        raise Refused(f"llc-write takes 0 or 1, not {value!r}")
    d = _under(root, LLC_BALANCING)
    if not d.is_dir():
        print(f"pgdt_elevate.py: {LLC_BALANCING} is not there", file=sys.stderr)
        return LLC_ABSENT
    _write(d / "enabled", value)
    return 0


def run(argv: list[str], root: Path, out) -> int:
    action, args = (argv[0], argv[1:]) if argv else ("", [])
    if action == "identity" and not args:
        print(identity(), file=out)
        return 0
    if action == "drop-caches" and not args:
        os.sync()
        _write(_under(root, DROP_CACHES), "3")
        return 0
    if action == "governor" and len(args) == 2:
        governor(args[0], args[1], root)
        return 0
    if action == "llc-read" and not args:
        return llc_read(root, out)
    if action == "llc-write" and len(args) == 1:
        return llc_write(args[0], root)
    raise Refused("unknown action or wrong arguments")


def main(argv: list[str] | None = None, root: Path = Path("/"), out=None) -> int:
    argv = sys.argv[1:] if argv is None else list(argv)
    out = sys.stdout if out is None else out
    if argv in (["-h"], ["--help"]):
        print(__doc__, file=out)
        return 0
    try:
        return run(argv, root, out)
    except Refused as exc:
        print(f"pgdt_elevate.py: refused: {exc}\n{USAGE}", file=sys.stderr)
        return REFUSED
    except OSError as exc:
        print(f"pgdt_elevate.py: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
