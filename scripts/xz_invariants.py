#!/usr/bin/env python3
"""The `xz: XZ<n>` markers resolved against the invariants they name.

`docs/design/xz-invariants.md` is walked at each XZ Utils, `liblzma` crate or
`xz4rust` release, and the walk finds every site a release may break only if
each is held to its entry. A site relying on an entry -- a function in a `.rs`
file of `pgdt-xz-seek` or its three sibling packages -- carries an `xz: XZ<n>`
comment, and the entry's "Relied on by" field names it. This holds the two
halves to each other, both ways, exactly as `timescaledb_invariants.py` holds
`TS<n>`:

* every marker in a tracked `.rs` file sits inside or attached to a function,
  a marker in any other file going unread;
* every marker names an entry of `xz-invariants.md`;
* every marker's site is named in that entry's "Relied on by", as a code span
  holding an identifier or a path ending in one (`` `push_trailer` ``,
  `` `BlockDecode::read` ``);
* every such code span in an entry's "Relied on by" is the site of a marker
  naming that entry. A code span holding anything else -- a file, a document,
  a flag (`` `-T4` ``) -- names no site, so the field spells what is not a site
  as no bare identifier.

**The site is the function**, resolved as `pg_refuses.py` resolves its
markers' (`pg_refuses.site_of`).

Usage:

    cd scripts
    uv run xz_invariants.py
    uv run python -m unittest test_xz_invariants
"""

from __future__ import annotations

import argparse
import re
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Sequence

import pg_refuses
import upstream

REPO = Path(__file__).resolve().parent.parent
INVARIANTS = REPO / "docs" / "design" / "xz-invariants.md"

MARKER_RE = re.compile(r"\bxz: (XZ\d+)\b")
HEADING_RE = re.compile(r"^## (XZ\d+) — ")
#: A code span naming a site: an identifier, or a path ending in one.
SITE_SPAN_RE = re.compile(r"^(?:[A-Za-z_][A-Za-z0-9_]*::)*([A-Za-z_][A-Za-z0-9_]*)$")
#: Files not scanned for markers. Dead: neither holds a string `MARKER_RE`
#: matches, and `SUFFIXES` already excludes them as `.py` files.
SKIP = ("scripts/xz_invariants.py", "scripts/test_xz_invariants.py")
SUFFIXES = (".rs",)


@dataclass(frozen=True)
class Marker:
    id: str
    path: str
    line: int
    #: The function the marker marks, or `None` where none was found.
    site: str | None


def sites(text: str) -> dict[str, set[str]]:
    """Each entry's id to the functions its "Relied on by" field names."""
    out: dict[str, set[str]] = {}
    for id, spans in pg_refuses.relied_on_spans(text, HEADING_RE).items():
        out[id] = {m.group(1) for m in map(SITE_SPAN_RE.match, spans) if m}
    return out


def markers(repo: Path, paths: Sequence[str]) -> list[Marker]:
    found: list[Marker] = []
    for rel in paths:
        if rel in SKIP or not rel.endswith(SUFFIXES):
            continue
        path = repo / rel
        if not path.is_file():
            continue
        lines = path.read_text().splitlines()
        for n, line in enumerate(lines):
            for m in MARKER_RE.finditer(line):
                site = pg_refuses.site_of(lines, n, python=False)
                found.append(Marker(m.group(1), rel, n + 1, site))
    return found


def reconcile(entries: dict[str, set[str]], found: Sequence[Marker]) -> list[str]:
    problems: list[str] = []
    for m in found:
        where = f"{m.path}:{m.line}"
        if m.id not in entries:
            problems.append(f"{where}: marker names {m.id}, which xz-invariants.md does not carry")
        elif m.site is None:
            problems.append(f"{where}: no function holds the marker, so it names no site")
        elif m.site not in entries[m.id]:
            problems.append(f"{where}: {m.id}'s \"Relied on by\" does not name `{m.site}`, the site it marks")
    for id, named in sorted(entries.items()):
        marked = {m.site for m in found if m.id == id}
        for site in sorted(named - marked):
            problems.append(f"{id}'s \"Relied on by\" names `{site}`, which no `xz: {id}` marker marks")
    return problems


def check(repo: Path = REPO, out=sys.stdout) -> int:
    register = repo / INVARIANTS.relative_to(REPO)
    entries = sites(register.read_text() if register.exists() else "")
    found = markers(repo, upstream.tracked_files(repo))
    problems = reconcile(entries, found)
    for id in sorted({m.id for m in found}, key=lambda i: int(i[2:])):
        listed = sorted({f"{m.path}::{m.site}" for m in found if m.id == id})
        print(f"{id}  {', '.join(listed)}", file=out)
    if problems:
        for p in problems:
            print(f"error: {p}", file=out)
        print(f"xz: {len(problems)} problem(s)", file=out)
        return 1
    print(f"xz: {len(found)} marker(s), every one resolved both ways", file=out)
    return 0


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--repo", type=Path, default=REPO, help="repository root (tests use this)")
    args = parser.parse_args(argv)
    return check(args.repo)


if __name__ == "__main__":
    raise SystemExit(main())
