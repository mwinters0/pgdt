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
* `elevate-helper` -- a root-owned copy of `scripts/pgdt_elevate.py`, the
  measurement harness's only work as root as named actions, at
  `/usr/local/libexec/pgdt-elevate`, outside the checkout: a sudoers rule
  naming a file the user can write would be root for that user.
* `elevate-sudoers` -- `/etc/sudoers.d/pgdt-elevate`, letting the user run
  that copy as root without a password, so a sitting dropping the page cache
  runs unattended; the rule is checked by `visudo` before it is installed.

  Both are needed only where the user's sudo asks for a password (`sudo -n
  -k true` fails): where it does not, the harness runs the committed helper
  through `sudo` itself. The installed copy is in place only while it is the
  committed file byte for byte, root's and mode 0755; the harness refuses a
  sitting where it is not the committed file
  (`measurement.preflight.elevation_preflight`).

What the runtime is, and whether it honours a cpuset, is
`container_runtime`'s to say, off `PGDT_CONTAINER` as every script reads it
(`mise exec --` sets it from `mise.local.toml`, a machine's copy of the
committed `mise.local.toml.example`, which `test_machine_setup` holds to
every variable the scripts read). That module beside the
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
import pwd
import shlex
import shutil
import subprocess
import sys
from collections.abc import Callable, Sequence
from pathlib import Path

import container_runtime

#: The drop-in `cpuset-delegation` installs, and what it holds: the
#: controllers systemd's own default delegates, `io` and `cpuset`.
DELEGATE_DROPIN = Path("/etc/systemd/system/user@.service.d/pgdt-delegate.conf")
DELEGATE_TEXT = "[Service]\nDelegate=cpu cpuset io memory pids\n"

#: The elevation helper as committed, its root-owned copy, and the sudoers
#: drop-in naming that copy.
ELEVATE_SOURCE = Path(__file__).resolve().parent / "pgdt_elevate.py"
ELEVATE_INSTALLED = Path("/usr/local/libexec/pgdt-elevate")
ELEVATE_SUDOERS = Path("/etc/sudoers.d/pgdt-elevate")
#: Where `restorecon` is looked for, sudo's own `secure_path` included: the
#: user's `PATH` need not hold an `sbin`.
RESTORECON_PATH = os.pathsep.join([os.environ.get("PATH", ""), "/usr/local/sbin", "/usr/sbin", "/sbin"])


def sudoers_rule(user: str, helper: Path = ELEVATE_INSTALLED) -> str:
    """The one line `elevate-sudoers` installs: `user` runs `helper`, and
    nothing else, as root without a password."""
    return f"{user} ALL=(root) NOPASSWD: {helper}\n"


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


def _succeeds(argv: Sequence[str]) -> bool:
    try:
        return subprocess.run(list(argv), stdin=subprocess.DEVNULL, capture_output=True).returncode == 0
    except OSError:
        return False


def sudo_unrestricted(run: Callable[[Sequence[str]], bool] = _succeeds) -> bool:
    """Whether sudo runs anything as root without asking: `sudo -n -k true`,
    `-k` so a password typed a minute ago, by `apply` say, does not answer
    for one."""
    return run(["sudo", "-n", "-k", "true"])


def _needs_password(unrestricted: Callable[[], bool]) -> str | None:
    if unrestricted():
        return None
    return "your sudo asks for a password (`sudo -n -k true` fails), so a sitting cannot elevate unattended"


def _relabel(path: Path, restorecon: bool) -> list[Command]:
    """`restorecon` on `path` where SELinux's tools are installed: a file
    `install` writes takes the label of where it came from or none."""
    return [Command(["restorecon", str(path)])] if restorecon else []


def restorecon_present() -> bool:
    return shutil.which("restorecon", path=RESTORECON_PATH) is not None


def elevate_helper(unrestricted: Callable[[], bool] = sudo_unrestricted, restorecon: bool = False,
                   source: Path = ELEVATE_SOURCE, installed: Path = ELEVATE_INSTALLED) -> Item:  # fmt: skip
    """The helper's root-owned copy: `source` installed at `installed`."""

    def state() -> tuple[bool, str]:
        try:
            st = installed.stat()
            same = installed.read_bytes() == source.read_bytes()
        except FileNotFoundError:
            return False, f"{installed} is not installed"
        except OSError as exc:
            return False, f"{installed} is not readable: {exc.strerror or exc}"
        if not same:
            return False, f"{installed} is not the committed {source.name}"
        if st.st_uid != 0 or st.st_gid != 0 or st.st_mode & 0o7777 != 0o755:
            return False, f"{installed} is not root:root 0755"
        return True, f"{installed} is the committed {source.name}"

    def make() -> list[Command]:
        install = ["install", "-D", "-o", "root", "-g", "root", "-m", "0755", str(source), str(installed)]
        return [Command(install), *_relabel(installed, restorecon)]

    def undo() -> list[Command]:
        return [Command(["rm", "-f", str(installed)])] if installed.exists() else []

    return Item(
        name="elevate-helper",
        why="the harness's work as root is named actions of a helper, and a sudoers rule may name "
        "only a copy that is root's to write",
        needed=lambda: _needs_password(unrestricted),
        state=state,
        make=make,
        undo=undo,
    )


def elevate_sudoers(user: str, unrestricted: Callable[[], bool] = sudo_unrestricted,
                    grants: Callable[[Sequence[str]], bool] = _succeeds, restorecon: bool = False,
                    installed: Path = ELEVATE_INSTALLED, dropin: Path = ELEVATE_SUDOERS) -> Item:  # fmt: skip
    """The sudoers drop-in letting `user` run `installed` as root, no
    password asked. The drop-in is root's alone to read, so whether it is in
    place is whether sudo runs the helper's `identity`, which only prints,
    unasked: `sudo -n -k <installed> identity`, `-n` failing where a password
    is required and `-k` keeping a password typed a minute ago from
    answering. Never `sudo -l`: sudoers' default `listpw=any` lists without a
    password once any one of the user's entries is NOPASSWD, and `-l
    <command>` succeeds for a command allowed only with one. What the copy
    answers is not compared here: whether it is the committed file is
    `elevate-helper`'s state, read off its bytes."""
    rule = sudoers_rule(user, installed)

    def granted() -> bool:
        return grants(["sudo", "-n", "-k", str(installed), "identity"])

    def state() -> tuple[bool, str]:
        if granted():
            return True, f"sudo runs {installed} for {user} without a password"
        return False, f"sudo does not run {installed} for {user} without a password"

    def make() -> list[Command]:
        install = ["install", "-o", "root", "-g", "root", "-m", "0440", "/dev/stdin", str(dropin)]
        return [Command(["visudo", "-cf", "-"], rule), Command(install, rule), *_relabel(dropin, restorecon)]

    def undo() -> list[Command]:
        # Installed with the helper, which `undo` removes after it: the probe
        # runs the helper, so where the copy is gone it cannot say the rule is
        # there; a rule left naming a missing copy grants nothing until root
        # writes that path.
        return [Command(["rm", "-f", str(dropin)])] if installed.exists() else []

    return Item(
        name="elevate-sudoers",
        why="a sitting elevates unattended only where sudo asks no password for the helper",
        needed=lambda: _needs_password(unrestricted),
        state=state,
        make=make,
        undo=undo,
        after='Set PGDT_MEASURE_SUDO="sudo -n" and '
        f"PGDT_MEASURE_ELEVATE={installed} in mise.local.toml, then run `check`.",
    )


def items(container: Sequence[str], uid: int) -> list[Item]:
    """Every item, in the order `apply` makes them: the helper before the
    rule naming it."""
    restorecon = restorecon_present()
    user = pwd.getpwuid(uid).pw_name
    return [
        cpuset_delegation(container, uid),
        elevate_helper(restorecon=restorecon),
        elevate_sudoers(user, restorecon=restorecon),
    ]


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
