#!/usr/bin/env python3
"""The container runtime every container of ours is started with: which one
the machine names, what it is, and what a run on it is given.

**One variable names it**, `PGDT_CONTAINER`, a command line as the shell splits
one (`CONTAINER`, `docker` unless set): `sudo nerdctl` where the runtime needs
root, `podman` where a run is the user's own. The release's runs, `contained.py`'s,
the apparatus's, the generators' and the fixtures' all start theirs with it.

**What it is, is asked of it** (`probe`): its `--version`, once per command
line and only when a run first needs the answer, never at import. A command's
name does not say: Fedora's `docker` is podman's shim, and answers `podman
version`. A runtime is **rootless** (`identify`) where its containers are the
invoking user's on the host: not under `sudo`, the user not root, and the
runtime podman or nerdctl, each rootless when a user other than root runs it.
Docker's daemon is root's, whoever runs its client. No machine of ours runs a
rootless nerdctl, so that half of the rule is read off nerdctl's documentation,
not off a run; a runtime whose `--version` names none of the three is taken
as rootful and given nothing of its own. So is one that does not answer, and
`probe` says so on stderr, once per command line: on podman that guess
surfaces later as a run unable to write the user's own mounts.

**A run on podman is unlabelled** (`run_argv`): SELinux, where the host
enforces it, labels a podman container's process so that it reads no bind mount
of the host's files, and every run of ours mounts some, the tree, the state or
an input. `--security-opt label=disable` lifts that for the run alone. Podman
is the one runtime this project runs under SELinux, so only podman is given
it. A Docker daemon started with `--selinux-enabled` labels its containers too,
and would need it, but no machine of ours runs one, so Docker is given
nothing; nor is nerdctl, whose documentation puts SELinux behind its own
`--selinux-enabled` (or `selinux_enabled` in `nerdctl.toml`) and names no
`label=disable`, and whether a nerdctl so started labels a run is unknown and
untested.

**Every run is killed before the session** (`run_argv`) where the host runs
out of memory: it states `memory_limits.OOM_SCORE_ADJ`
(`docs/design/decisions.md`, "D329"). A run started any other way than through
`run_argv` would carry its runtime's score, so none is
(`test_container_runtime.Score`). CI's runs carry it too, though a runner has
no session to protect: one rule with no exemption. An image build is no run
and states none.

**A cpuset is honoured** (`honours_cpuset`) by a rootful runtime, and by a
rootless one only where systemd delegates the cgroup v2 `cpuset` controller to
the user's manager: its cgroup's `cgroup.controllers`, under `CGROUP_ROOT`,
lists `cpuset`. systemd's default delegates `cpu memory pids` alone, and
there a run given `--cpuset-cpus` fails to start. `cpuset_refusal` says so,
naming the fix (`CPUSET_FIX`), for each script passing one to refuse with
before its container starts, but `rpm.py`, which leaves the cpuset off. The
file is read at each ask, never at import.

**A run as the invoking user** (`user_args`) is `--user uid:gid`, and under a
rootless podman `--userns=keep-id` beside it, without which the container's
`uid` is a subordinate id on the host and the user's own mounts are not
writable inside. **An `exec` into a container started without that**
(`exec_user`) is the user's under a rootless runtime as container root, which
the runtime maps to the user, and as `uid:gid` elsewhere.

**An image a run pulls is named in full** (`qualified`), but for the bases of
`release/`'s two Dockerfiles of a release's images: its registry first,
`docker.io/library/<name>` for an official image and `docker.io/<org>/<name>`
for another. Podman refuses a short name it would have to ask about, and with
no TTY to ask on it fails the run ("short-name resolution enforced but cannot
prompt without a TTY"); nerdctl and Docker take the full name as they take the
short one, so nothing depends on a machine's `registries.conf`. An image we
build is local, and named by its tag alone.

It imports `memory_limits.py`, a leaf, and nothing else of ours, so
`release.py`, `contained.py`, the harness and every generator read it.

Run, it prints what this host's runtime is and what a run on it is given.

Usage:

    cd scripts && uv run container_runtime.py
    cd scripts && uv run python -m unittest test_container_runtime
"""

from __future__ import annotations

import argparse
import functools
import os
import shlex
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Sequence

import memory_limits

#: The variable naming the runtime, and what it names unset.
VARIABLE = "PGDT_CONTAINER"
CONTAINER = os.environ.get(VARIABLE, "docker")

#: The runtimes `identify` tells apart, by the first word of their `--version`.
ENGINES = frozenset({"docker", "nerdctl", "podman"})
#: Those whose containers are the user's own where the user runs them unelevated.
ROOTLESS_ENGINES = frozenset({"nerdctl", "podman"})
#: How long `probe` waits for `--version`.
PROBE_SECONDS = 30
#: The cgroup v2 hierarchy, where a user's manager lists its controllers.
CGROUP_ROOT = Path("/sys/fs/cgroup")
#: What makes a rootless runtime honour `--cpuset-cpus`: the drop-in
#: delegating `cpuset`, which systemd applies to a manager it starts anew.
CPUSET_FIX = "run `python3 scripts/machine_setup.py apply`, then end every session of yours and log in again"


def qualified(image: str) -> bool:
    """Whether `image` names its registry: a first component, before a `/`,
    that is a host, as the runtimes read one (a `.` or a `:` in it, or
    `localhost`)."""
    host, slash, _ = image.partition("/")
    return bool(slash) and ("." in host or ":" in host or host == "localhost")


def container() -> list[str]:
    """The runtime's command line, as `PGDT_CONTAINER` names it."""
    return shlex.split(CONTAINER)


@dataclass(frozen=True)
class Runtime:
    """What a runtime's command line runs: `engine` is one of `ENGINES`, or
    `None` where its `--version` names none."""

    engine: str | None
    rootless: bool


def identify(command: Sequence[str], version: str, euid: int) -> Runtime:
    """The runtime `command` is, from what its `--version` printed, run by
    the effective user `euid`."""
    words = version.split()
    engine = words[0].lower() if words and words[0].lower() in ENGINES else None
    elevated = bool(command) and os.path.basename(command[0]) == "sudo"
    return Runtime(engine, engine in ROOTLESS_ENGINES and not elevated and euid != 0)


@functools.cache
def probe(command: tuple[str, ...]) -> Runtime:
    """The runtime `command` is, its `--version` asked once a process. One that
    does not answer is said so on stderr, and taken as rootful."""
    try:
        ran = subprocess.run(
            [*command, "--version"], capture_output=True, text=True, timeout=PROBE_SECONDS
        )
    except subprocess.TimeoutExpired:
        failed = f"did not answer in {PROBE_SECONDS}s"
    except OSError as exc:
        failed = f"could not be run ({exc.strerror or exc})"
    else:
        if ran.returncode == 0:
            return identify(command, ran.stdout, os.geteuid())
        failed = f"exited {ran.returncode}"
    print(
        f"container_runtime: `{shlex.join([*command, '--version'])}` {failed}; "
        "the runtime is taken as rootful and given no arguments of its own",
        file=sys.stderr,
    )
    return identify(command, "", os.geteuid())


def runtime(command: Sequence[str]) -> Runtime:
    return probe(tuple(command))


def manager_controllers(uid: int, root: Path | None = None) -> frozenset[str] | None:
    """The controllers user `uid`'s systemd manager was delegated, under
    `root` (`CGROUP_ROOT` unless named), or `None` where it has no cgroup of
    its own: no systemd, cgroup v1, or the user not logged in."""
    root = CGROUP_ROOT if root is None else root
    path = root / "user.slice" / f"user-{uid}.slice" / f"user@{uid}.service" / "cgroup.controllers"
    try:
        return frozenset(path.read_text().split())
    except OSError:
        return None


def honours_cpuset(command: Sequence[str], uid: int | None = None, root: Path | None = None) -> bool:
    """Whether a run on `command` given `--cpuset-cpus` starts: rootful, or
    rootless with `cpuset` delegated to the manager of `uid`, the invoking
    user unless named."""
    if not runtime(command).rootless:
        return True
    have = manager_controllers(os.getuid() if uid is None else uid, root)
    return have is not None and "cpuset" in have


def cpuset_refusal(command: Sequence[str], uid: int | None = None, root: Path | None = None) -> str | None:
    """Why a run on `command` cannot be given `--cpuset-cpus`, naming the
    fix, or `None` where it can (`honours_cpuset`)."""
    if honours_cpuset(command, uid, root):
        return None
    have = manager_controllers(os.getuid() if uid is None else uid, root)
    said = "has no cgroup of its own" if have is None else f"is delegated {' '.join(sorted(have)) or 'nothing'}"
    return (
        f"`{shlex.join(command)}` runs rootless, and your systemd manager {said}, not cpuset, "
        f"so it cannot honour `--cpuset-cpus`: {CPUSET_FIX}"
    )


def run_argv(command: Sequence[str]) -> list[str]:
    """`command`'s `run`, with what every run on it takes: what the runtime
    needs, then the score that has it killed before the session."""
    extra = ["--security-opt", "label=disable"] if runtime(command).engine == "podman" else []
    return [*command, "run", *extra, "--oom-score-adj", str(memory_limits.OOM_SCORE_ADJ)]


def user_args(command: Sequence[str], uid: int, gid: int) -> list[str]:
    """A run as `uid:gid` on `command`. Only a run naming a user gets
    `--userns=keep-id`: one naming none keeps the runtime's default, container
    root, which a rootless runtime maps to the invoking user already."""
    out = ["--user", f"{uid}:{gid}"]
    found = runtime(command)
    if found.engine == "podman" and found.rootless:
        out.append("--userns=keep-id")
    return out


def exec_user(command: Sequence[str], uid: int | None = None, gid: int | None = None) -> str:
    """The `--user` of an `exec` whose writes are the invoking user's, into a
    container `command` started without `user_args`."""
    if runtime(command).rootless:
        return "0:0"
    return f"{os.getuid() if uid is None else uid}:{os.getgid() if gid is None else gid}"


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.parse_args(argv)
    command = container()
    found = runtime(command)
    print(f"{VARIABLE} {shlex.join(command)}")
    print(f"engine {found.engine or 'unknown'}, {'rootless' if found.rootless else 'rootful'}")
    print(f"run {shlex.join(run_argv(command))}")
    print(f"user {shlex.join(user_args(command, os.getuid(), os.getgid()))}")
    print(f"exec --user {exec_user(command)}")
    print(f"cpuset {cpuset_refusal(command) or 'honoured'}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
