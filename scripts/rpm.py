#!/usr/bin/env python3
"""`pgdt` as an RPM, built on this machine: the source RPM, the RPM Fedora's
compilers make of it, and a run of what installs.

`release/rpm/pgdt.spec` says what is built and how, `release/rpm/Dockerfile`
the build root, and this script puts the two together: anyone with a container
runtime makes the RPM, on Fedora or not. **It is no part of a release**
(`docs/design/decisions.md`, "D104"): no workflow runs it, nothing here is
published, and `release_ci.py` ships none of it.

**The network ends at the source RPM.** `srpm` fetches the release's source
from the spec's own URL, vendors the crates its `Cargo.lock` names and packs
both; `build` makes the RPM from that file with no network, as `mock` and a
build service do, so a crate or a tool the source RPM lacks fails here first.

**A published release is what is built**, the spec's `Version`, never the
tree: the spec's source is a tag's. The tree gives the spec, and the dump the
smoke run reads with the answer it expects, so an edit to the spec is tried by
building again.

**The build is this machine's architecture's**, Fedora's `rpmbuild` crossing to
none. x86-64's is the one that has been run.

**One physical core is left to the host** by each step but the smoke run,
where the runtime can leave it
(`release.RESERVE_CORES`). Unlike `release.py`'s, a run on a runtime that
cannot is not refused: whoever builds an RPM has not set this machine up for
our work.

Usage:

    python3 scripts/rpm.py build     # the source RPM, the RPM, and its smoke run
    python3 scripts/rpm.py build --with fat_lto --memory 24g   # under the release's own profile
    python3 scripts/rpm.py srpm      # the source RPM alone, for `mock` or a build service
    python3 scripts/rpm.py smoke     # the RPM last built, installed in a bare Fedora and run
    python3 scripts/rpm.py image     # the build root, rebuilt from today's Fedora
    cd scripts && uv run python -m unittest test_rpm
"""

from __future__ import annotations

import argparse
import hashlib
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Sequence

import container_runtime
import memory_limits
import release
import release_ci
from release import ReleaseError

REPO = release.REPO
SPEC = REPO / "release" / "rpm" / "pgdt.spec"
DOCKERFILE = REPO / "release" / "rpm" / "Dockerfile"
#: The Fedora built for and in, unless `--fedora` names another.
FEDORA = "45"
BASE = "registry.fedoraproject.org/fedora"
IMAGE_NAME = "pgdt-rpm"
#: Under `target/`, so ignored, and wherever that directory's disk is. Not
#: `target/rpm`, the directory cargo gives the profile Fedora's macros name.
STATE = REPO / "target" / "rpm-build"
#: The build's memory limit. `--with fat_lto` holds more than this in its link
#: and is given its own `--memory` (`runs/rpm-20261227/README.txt`, on `he`).
MEMORY = "12g"
#: The memory each of a build's parallel jobs is given: a build's peak goes with
#: how many crates compile at once, and `rpmbuild` counts the CPUs and never
#: the container's limit.
JOB_BYTES = 4 * 1024**3 // 3
#: `srpm`'s, which compiles nothing.
SRPM_MEMORY = "4g"

VERSION_RE = re.compile(r"^Version:\s+(\S+)$", re.MULTILINE)
FEDORA_RE = re.compile(r"^\d+$")

#: The source RPM, made of the spec at `/spec` into the state at `/state`.
#: The vendored archive's entries are sorted, owned by root and under one time,
#: whichever machine makes it.
SRPM_SCRIPT = r"""
spectool --get-files --directory /state/SOURCES /spec/pgdt.spec
work=$(mktemp -d)
tar -xf "/state/SOURCES/pgdt-$VERSION.tar.gz" -C "$work"
cd "$work/pgdt-$VERSION"
CARGO_HOME=/state/cargo-home cargo vendor --locked --versioned-dirs vendor > /dev/null
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -cf - vendor \
  | xz -T0 > "/state/SOURCES/pgdt-$VERSION-vendor.tar.xz"
rpmbuild -bs --define '_topdir /state' --define '_sourcedir /state/SOURCES' /spec/pgdt.spec
"""

#: The RPM installed as a user installs one, then run as an unprivileged user
#: on a committed dump: by `chroot`, which a bare Fedora has.
SMOKE_SCRIPT = r"""
dnf -y install /rpms/pgdt-"$VERSION"-*.rpm >&2
rpm --verify pgdt >&2
cd "$(mktemp -d)" && cp /dump.sql dump.sql && chmod 777 . && chmod 644 dump.sql
as_user() { chroot --userspec=1000:1000 --skip-chdir / "$@"; }
as_user pgdt --version
as_user pgdt parse --source dump.sql
as_user pgdt query --source dump.sql --table "$TABLE"
"""


def spec_version(text: str) -> str:
    """The release the spec builds."""
    found = VERSION_RE.findall(text)
    if len(found) != 1:
        raise ReleaseError(f"{SPEC.relative_to(REPO)} states {len(found)} versions, not one")
    return found[0]


def image_tag(fedora: str, inputs: Sequence[bytes]) -> str:
    """The build root's tag, by its Fedora and the two files it is made of."""
    h = hashlib.sha256()
    for data in inputs:
        h.update(len(data).to_bytes(8, "big") + data)
    return f"{IMAGE_NAME}:f{fedora}-{h.hexdigest()[:16]}"


def ensure_image(container: Sequence[str], fedora: str, *, fresh: bool = False) -> str:
    """The build root's tag, built first where no image carries it, and from
    today's Fedora whether or not one does under `fresh`."""
    dockerfile, spec = DOCKERFILE.read_bytes(), SPEC.read_bytes()
    tag = image_tag(fedora, (dockerfile, spec))
    if not fresh:
        have = subprocess.run([*container, "image", "inspect", tag], capture_output=True, text=True)
        if have.returncode == 0:
            return tag
    # Not in `/tmp`, which may be private to this shell and unseen by the
    # runtime (`release_ci.step_smoke`).
    STATE.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="context-", dir=STATE) as ctx:
        (Path(ctx) / "Dockerfile").write_bytes(dockerfile)
        (Path(ctx) / "pgdt.spec").write_bytes(spec)
        run([
            *container, "build", *(["--pull", "--no-cache"] if fresh else []),
            "--build-arg", f"FEDORA={fedora}", "-t", tag, ctx,
        ])  # fmt: skip
    return tag


def run(argv: Sequence[str]) -> None:
    print(f"$ {shlex.join(argv)}", file=sys.stderr, flush=True)
    done = subprocess.run(list(argv))
    if done.returncode != 0:
        raise ReleaseError(f"`{argv[0]}` exited {done.returncode}")


def cpuset_args(container: Sequence[str], reserve: int) -> list[str]:
    """The `--cpuset-cpus` leaving the host `reserve` cores, or nothing where
    the runtime would fail to start under one."""
    cpus = release.run_cpus(reserve)
    if cpus is None or not container_runtime.honours_cpuset(container):
        return []
    return ["--cpuset-cpus", release.cpu_list(cpus)]


def step_argv(
    container: Sequence[str], tag: str, script: str, *,
    version: str, memory: str, state: Path, network: bool,
    args: Sequence[str] = (), reserve: int = release.RESERVE_CORES,
) -> list[str]:  # fmt: skip
    """A `script` run in the build root as the invoking user, the spec's
    directory mounted read-only and the state writable; `args` are its
    positional parameters."""
    return [
        *container_runtime.run_argv(container), "--rm",
        "-m", memory, "--memory-swap", memory, *cpuset_args(container, reserve),
        *([] if network else ["--network", "none"]),
        *container_runtime.user_args(container, os.getuid(), os.getgid()),
        "-e", "HOME=/tmp", "-e", f"VERSION={version}",
        "-v", f"{SPEC.parent}:/spec:ro", "-v", f"{state}:/state",
        tag, "bash", "-euo", "pipefail", "-c", script, "rpm.py", *args,
    ]  # fmt: skip


def jobs(memory: str, cpus: int) -> int:
    """How many jobs a build under `memory` runs on `cpus` CPUs."""
    return max(1, min(cpus, memory_limits.size_bytes(memory) // JOB_BYTES))


def only(directory: Path, pattern: str) -> Path:
    """The one file `pattern` names under `directory`."""
    found = sorted(directory.glob(pattern))
    if len(found) != 1:
        raise ReleaseError(f"{directory} holds {len(found)} files named {pattern}, not one")
    return found[0]


def emptied(directory: Path) -> Path:
    """`directory`, holding nothing an earlier build left in it."""
    shutil.rmtree(directory, ignore_errors=True)
    directory.mkdir(parents=True)
    return directory


def step_srpm(container: Sequence[str], tag: str, version: str, state: Path = STATE) -> Path:
    for name in ("SOURCES", "SRPMS"):
        emptied(state / name)
    (state / "cargo-home").mkdir(exist_ok=True)
    run(step_argv(container, tag, SRPM_SCRIPT, version=version, memory=SRPM_MEMORY, state=state, network=True))
    return only(state / "SRPMS", f"pgdt-{version}-*.src.rpm")


def step_build(
    container: Sequence[str], tag: str, version: str, srpm: Path, *,
    memory: str, bconds: Sequence[str] = (), state: Path = STATE,
) -> list[Path]:  # fmt: skip
    """The RPMs `srpm` makes, off the network and under `memory`."""
    release.refuse_short(memory, release.RESERVE_CORES)
    for name in ("BUILD", "RPMS"):
        emptied(state / name)
    # `rpmbuild` takes its job count from this variable where one is set.
    cpus = release.run_cpus(release.RESERVE_CORES) or range(os.cpu_count() or 1)
    script = f"export RPM_BUILD_NCPUS={jobs(memory, len(cpus))}\nrpmbuild --rebuild --define '_topdir /state' \"$@\""
    args = [*bconds, f"/state/SRPMS/{srpm.name}"]
    run(step_argv(container, tag, script, version=version, memory=memory, state=state, network=False, args=args))
    return sorted((state / "RPMS").rglob("*.rpm"))


def smoke_argv(container: Sequence[str], fedora: str, version: str, rpms: Path, dump: Path) -> list[str]:
    """`SMOKE_SCRIPT` in a bare Fedora, as the container's root, which
    installs. Unlimited, as `release_ci.smoke_argv` is and for its reason."""
    return [
        *container_runtime.run_argv(container), "--rm",
        "-e", f"VERSION={version}", "-e", f"TABLE={release_ci.SMOKE_TABLE}",
        "-v", f"{rpms}:/rpms:ro", "-v", f"{dump}:/dump.sql:ro",
        f"{BASE}:{fedora}", "bash", "-euo", "pipefail", "-c", SMOKE_SCRIPT,
    ]  # fmt: skip


def step_smoke(container: Sequence[str], fedora: str, version: str, state: Path = STATE) -> None:
    """The RPM installed and run, held to what a release's archive is
    (`release_ci.step_smoke`) but its version line: a build from source says
    `(unreleased)`, this one too."""
    rpm = only(state / "RPMS", f"*/pgdt-{version}-*.rpm")
    argv = smoke_argv(container, fedora, version, rpm.parent, REPO / release_ci.SMOKE_FIXTURE)
    print(f"$ {shlex.join(argv)}", file=sys.stderr, flush=True)
    done = subprocess.run(argv, stdout=subprocess.PIPE, text=True)
    if done.returncode != 0:
        raise ReleaseError(f"the smoke run exited {done.returncode}:\n{done.stdout}")
    wanted = [f"pgdt {version} ", release_ci.SMOKE_PARSE_LINE, *release_ci.SMOKE_QUERY_ROWS]
    release_ci.check_output_has("the smoke run", done.stdout, wanted)
    print(f"{rpm.name} installed and ran in {BASE}:{fedora}: {done.stdout.splitlines()[0]}", flush=True)


def fedora_release(text: str) -> str:
    if not FEDORA_RE.match(text):
        raise argparse.ArgumentTypeError(f"{text!r} is not a Fedora release's number")
    return text


def memory_limit(text: str) -> str:
    try:
        memory_limits.size_bytes(text)
    except ValueError as e:
        raise argparse.ArgumentTypeError(str(e)) from e
    return text


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(
        prog="rpm.py",
        description=__doc__.split("\n\n")[0],
        epilog=f"The runtime is {container_runtime.VARIABLE}'s (now `{container_runtime.CONTAINER}`), "
        f"and what is made is left under {STATE.relative_to(REPO)}/.",
    )
    sub = p.add_subparsers(dest="cmd", required=True)
    for name, what in (
        ("image", "the build root, rebuilt from today's Fedora"),
        ("srpm", "the source RPM: the release's source and its vendored crates"),
        ("build", "the source RPM, the RPM and its smoke run"),
        ("smoke", "the RPM last built, installed in a bare Fedora and run"),
    ):
        s = sub.add_parser(name, help=what, description=what)
        s.add_argument("--fedora", type=fedora_release, default=FEDORA, help=f"the Fedora (default: {FEDORA})")
        if name == "build":
            s.add_argument(
                "--memory", type=memory_limit, default=MEMORY, help=f"the build's memory limit (default: {MEMORY})"
            )
            for flag in ("with", "without"):
                s.add_argument(
                    f"--{flag}", dest="bconds", action="append", metavar="CONDITION", default=[],
                    type=lambda value, flag=flag: f"--{flag}={value}",
                    help=f"a build condition of the spec's turned {'on' if flag == 'with' else 'off'}, as rpmbuild takes it",
                )  # fmt: skip
    return p


def main(argv: Sequence[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    container = container_runtime.container()
    try:
        version = spec_version(SPEC.read_text())
        if args.cmd == "smoke":
            step_smoke(container, args.fedora, version)
            return 0
        tag = ensure_image(container, args.fedora, fresh=args.cmd == "image")
        if args.cmd == "image":
            print(tag)
            return 0
        made = [step_srpm(container, tag, version)]
        if args.cmd == "build":
            made += step_build(container, tag, version, made[0], memory=args.memory, bconds=args.bconds)
            step_smoke(container, args.fedora, version)
    except ReleaseError as e:
        print(f"rpm.py: {e}", file=sys.stderr)
        return 2
    print(*made, sep="\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
