#!/usr/bin/env python3
"""What a machine needs outside the repository before this project's scripts
run on it: each change checked, made or undone, one at a time.

**Each item is one change to the system** (`items`): what it is for, whether
this machine needs it, whether it is in place, and the commands that make it
and undo it. `check` changes nothing and says what is missing. `apply` prints
each missing item's commands and then runs them, prefixing `sudo` where they
need root, so it asks for a password and is safe to run again: an item in
place is skipped. `undo` removes what `apply` installed. **Run it as
yourself, never under `sudo`**: whether an item is needed is read off your
session and your container runtime, which `sudo` would replace with root's.

`CONTRIBUTING.md`, "Machine-specific setup", lists every change it makes, so
that each can be made by hand instead.

Items:

* `cpuset-delegation` -- a systemd drop-in delegating the cgroup v2 `cpuset`
  controller to every user's manager, so a rootless container runtime can
  honour `--cpuset-cpus` (`release.py`'s `RESERVE_CORES`, a pinned leg of
  the measurement harness), which each refuses to pass without it
  (`container_runtime.cpuset_refusal`). Needed only where the runtime
  `PGDT_CONTAINER` names is rootless; it takes effect at the next login of
  the user, after every session of theirs has ended.

What the runtime is, and whether it honours a cpuset, is
`container_runtime`'s to say, off `PGDT_CONTAINER` as every script reads it
(`mise exec --` sets it from `mise.local.toml`). That module beside the
standard library is all this script imports, so it runs as `python3
scripts/machine_setup.py` from the repository's root as well as from
`scripts/`, the script's own directory being on `sys.path` either way.

Usage:

    python3 scripts/machine_setup.py check
    python3 scripts/machine_setup.py apply [--yes]
    python3 scripts/machine_setup.py undo [--yes]
    cd scripts && uv run python -m unittest test_machine_setup
"""

from __future__ import annotations

import argparse
import dataclasses
import os
import shlex
import subprocess
import sys
from collections.abc import Callable, Sequence
from pathlib import Path

import container_runtime

#: The drop-in `cpuset-delegation` installs, and what it holds: the
#: controllers systemd's own default delegates, and `cpuset`.
DELEGATE_DROPIN = Path("/etc/systemd/system/user@.service.d/pgdt-delegate.conf")
DELEGATE_TEXT = "[Service]\nDelegate=cpu cpuset io memory pids\n"


@dataclasses.dataclass(frozen=True)
class Command:
    """One command an item runs as root, and the text on its standard input."""

    argv: list[str]
    stdin: str | None = None

    def shown(self) -> str:
        line = "sudo " + shlex.join(self.argv)
        return line if self.stdin is None else f"{line}  <<< {self.stdin!r}"


@dataclasses.dataclass(frozen=True)
class Item:
    """One change to the system."""

    name: str
    why: str
    #: Why this machine needs it, or `None` where it does not.
    needed: Callable[[], str | None]
    #: Whether it is in place, and if not what is missing.
    state: Callable[[], tuple[bool, str]]
    #: The commands making it, each run with `sudo` before it.
    make: Callable[[], list[Command]]
    undo: Callable[[], list[Command]]
    #: What the user does after `apply` for it to take effect, or "".
    after: str = ""


def cpuset_delegation(container: Sequence[str], uid: int, root: Path | None = None,
                      dropin: Path = DELEGATE_DROPIN) -> Item:  # fmt: skip
    """The drop-in, for user `uid` running `container`; `root` is the cgroup
    hierarchy read (`container_runtime.CGROUP_ROOT` unless named)."""

    def needed() -> str | None:
        if container_runtime.runtime(container).rootless:
            return f"`{shlex.join(container)}` ({container_runtime.VARIABLE}) runs rootless"
        return None

    def state() -> tuple[bool, str]:
        if container_runtime.honours_cpuset(container, uid, root):
            return True, "your manager is delegated cpuset"
        if dropin.is_file() and dropin.read_text() == DELEGATE_TEXT:
            return False, f"{dropin} is installed; end every session of yours and log in again"
        have = container_runtime.manager_controllers(uid, root)
        if have is None:
            return False, "your manager has no cgroup of its own"
        return False, f"your manager is delegated {' '.join(sorted(have)) or 'nothing'}, not cpuset"

    def make() -> list[Command]:
        install = ["install", "-D", "-o", "root", "-g", "root", "-m", "0644", "/dev/stdin", str(dropin)]
        return [Command(install, DELEGATE_TEXT), Command(["systemctl", "daemon-reload"])]

    def undo() -> list[Command]:
        if not dropin.exists():
            return []
        return [Command(["rm", "-f", str(dropin)]), Command(["systemctl", "daemon-reload"])]

    return Item(
        name="cpuset-delegation",
        why="a rootless runtime honours `--cpuset-cpus` only where systemd delegates cpuset to the user",
        needed=needed,
        state=state,
        make=make,
        undo=undo,
        after="End every session of yours (or reboot) and log in again, then run `check`.",
    )


def items(container: Sequence[str], uid: int) -> list[Item]:
    """Every item, in the order `apply` makes them."""
    return [cpuset_delegation(container, uid)]


def _run_all(commands: Sequence[Command], run: Callable[..., subprocess.CompletedProcess], out) -> bool:
    """Each of `commands` run as root, stopping at the first that fails."""
    for command in commands:
        if run(["sudo", *command.argv], input=command.stdin, text=True).returncode != 0:
            print(f"  `{command.shown()}` failed; stopping", file=out)
            return False
    return True


def check(found: Sequence[Item], out=sys.stdout) -> int:
    """1 where a needed item is missing, else 0; each item's state printed."""
    missing = 0
    for item in found:
        why = item.needed()
        if why is None:
            print(f"  -  {item.name}: not needed here", file=out)
            continue
        ok, said = item.state()
        print(f"  {'ok' if ok else 'MISSING'}  {item.name}: {said} ({why})", file=out)
        missing += not ok
    return 1 if missing else 0


def _confirm(prompt: str, yes: bool, ask: Callable[[str], str]) -> bool:
    return yes or ask(f"{prompt} [y/N] ").strip().lower() in ("y", "yes")


def apply(found: Sequence[Item], run: Callable[..., subprocess.CompletedProcess], yes: bool = False,
          ask: Callable[[str], str] = input, out=sys.stdout) -> int:  # fmt: skip
    """Each needed, missing item made: its commands printed, then run."""
    for item in found:
        if item.needed() is None:
            continue
        ok, said = item.state()
        if ok:
            print(f"  ok  {item.name}: {said}", file=out)
            continue
        commands = item.make()
        print(f"{item.name}: {item.why}.\n  {said}. Will run:", file=out)
        for command in commands:
            print(f"    {command.shown()}", file=out)
        if not _confirm("Run them?", yes, ask):
            print("  skipped", file=out)
            continue
        if not _run_all(commands, run, out):
            return 1
        if item.after:
            print(f"  done. {item.after}", file=out)
    return 0


def undo(found: Sequence[Item], run: Callable[..., subprocess.CompletedProcess], yes: bool = False,
         ask: Callable[[str], str] = input, out=sys.stdout) -> int:  # fmt: skip
    """What `apply` installed, removed, last item first."""
    for item in reversed(found):
        commands = item.undo()
        if not commands:
            continue
        print(f"{item.name}: will run:", file=out)
        for command in commands:
            print(f"    {command.shown()}", file=out)
        if not _confirm("Run them?", yes, ask):
            continue
        if not _run_all(commands, run, out):
            return 1
    return 0


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        prog="machine_setup.py",
        description=__doc__.split("\n\n")[0],
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument("action", choices=("check", "apply", "undo"))
    parser.add_argument("--yes", action="store_true", help="run each item's commands without asking")
    args = parser.parse_args(argv)
    if os.getuid() == 0:
        print("machine_setup.py: run it as yourself; it calls sudo where an item needs root", file=sys.stderr)
        return 2
    found = items(container_runtime.container(), os.getuid())
    if args.action == "check":
        return check(found)
    if args.action == "apply":
        return apply(found, subprocess.run, args.yes)
    return undo(found, subprocess.run, args.yes)


if __name__ == "__main__":
    sys.exit(main())
