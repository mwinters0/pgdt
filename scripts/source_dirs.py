#!/usr/bin/env python3
"""The upstream source checkouts a script or a doc reads, each named by one
environment variable, `<NAME>_SOURCE_DIR`.

Where a checkout sits is a fact about one machine, so nothing checked in names
the path: a script reads the variable, a doc's command writes it, and each
machine sets it, usually in `mise.local.toml`'s `[env]`. A checkout read at a
version gets one variable per version -- `POSTGRES_18_SOURCE_DIR` -- rather
than a root the reader appends a release to, so no layout of the checkouts is
assumed either.

This module is the register: `REGISTER` is every variable, and
`CONTRIBUTING.md`, "Source checkouts", lists the same ones for a reader.
`test_source_dirs` holds the two together, and holds every `*_SOURCE_DIR` a
checked-in file names to the register.

A script resolves one through `require`, which stops it with the variable and
the remedy named, or `available`, for a source the script can do without: it
warns loudly and returns `None`, and the script carries on with what needs no
source.

Run, it reports each variable's state on this machine; it exits 1 only when a
variable is set and names no directory, an unset one being a choice.

Usage:

    cd scripts
    uv run source_dirs.py
    uv run python -m unittest test_source_dirs
"""

from __future__ import annotations

import argparse
import os
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Mapping, Sequence, TextIO

#: Where a reader finds the list, cited by every message naming a variable.
LISTED_AT = 'CONTRIBUTING.md, "Source checkouts"'


@dataclass(frozen=True)
class SourceDir:
    """One checkout: the variable naming it, and what it must be."""

    var: str
    holds: str
    read_by: str


#: Every Postgres major a doc or a script reads the source of: the fixtures'
#: (`generate_fixtures.ROUTINE_VERSIONS`), and 19, which the invariants read
#: ahead of the fixtures.
POSTGRES_MAJORS = ("13", "14", "15", "16", "17", "18", "19")


def postgres(major: str) -> SourceDir:
    """The checkout of `major`, at the minor the fixtures pin there."""
    if major not in POSTGRES_MAJORS:
        raise KeyError(f"no source variable for Postgres {major}")
    return SourceDir(
        f"POSTGRES_{major}_SOURCE_DIR",
        f"a Postgres {major} source tree at the minor "
        "generate_fixtures.ROUTINE_VERSIONS pins, else the newest",
        "emitter_register.py --extract; postgres-invariants.md's and "
        "postgres-major-differences.md's Re-verify",
    )


TIMESCALEDB = SourceDir(
    "TIMESCALEDB_SOURCE_DIR",
    "a TimescaleDB clone holding every release tag, read with `git show <tag>:<path>`",
    "timescaledb-invariants.md's Re-verify",
)

XZ_SEEK = SourceDir(
    "XZ_SEEK_SOURCE_DIR",
    "the xz-seek git checkout vendor/xz-seek/ is synced from",
    "vendor_xz_seek.py",
)

REGISTER: tuple[SourceDir, ...] = (
    *(postgres(m) for m in POSTGRES_MAJORS),
    TIMESCALEDB,
    XZ_SEEK,
)


def problem(source: SourceDir, environ: Mapping[str, str] | None = None) -> str | None:
    """Why `source` cannot be read here, or `None` when it can."""
    env = os.environ if environ is None else environ
    value = env.get(source.var)
    if not value:
        return f"${source.var} is unset; it names {source.holds}"
    if not Path(value).is_dir():
        return f"${source.var} is {value!r}, which is not a directory"
    return None


def require(
    source: SourceDir, prog: str, environ: Mapping[str, str] | None = None
) -> Path:
    """The checkout, or the script stopped with the variable and the remedy."""
    why = problem(source, environ)
    if why is not None:
        raise SystemExit(f"{prog}: {why}. Set it ({LISTED_AT}).")
    env = os.environ if environ is None else environ
    return Path(env[source.var])


def available(
    source: SourceDir,
    prog: str,
    skipped: str,
    environ: Mapping[str, str] | None = None,
    err: TextIO | None = None,
) -> Path | None:
    """The checkout, or `None` after a warning naming what goes undone."""
    why = problem(source, environ)
    if why is None:
        env = os.environ if environ is None else environ
        return Path(env[source.var])
    rule = "!" * 72
    print(
        f"{rule}\n!! {prog}: WARNING: {why}.\n!! Skipped: {skipped}.\n"
        f"!! Set it ({LISTED_AT}); the rest goes ahead.\n{rule}",
        file=sys.stderr if err is None else err,
    )
    return None


def report(environ: Mapping[str, str] | None = None) -> tuple[list[str], bool]:
    """One line a variable, and whether any is set to no directory."""
    env = os.environ if environ is None else environ
    lines, bad = [], False
    width = max(len(s.var) for s in REGISTER)
    for source in REGISTER:
        value = env.get(source.var)
        if not value:
            state = "unset"
        elif Path(value).is_dir():
            state = f"ok      {value}"
        else:
            state, bad = f"NOT A DIRECTORY  {value}", True
        lines.append(f"{source.var:<{width}}  {state}")
    return lines, bad


def main(argv: Sequence[str] | None = None, out: TextIO = sys.stdout) -> int:
    parser = argparse.ArgumentParser(
        description="Report each <NAME>_SOURCE_DIR variable's state on this machine.",
        epilog=f"The variables and what reads each: {LISTED_AT}.",
    )
    parser.parse_args(argv)
    lines, bad = report()
    print("\n".join(lines), file=out)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
