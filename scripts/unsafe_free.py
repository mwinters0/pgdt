#!/usr/bin/env python3
"""The unsafe-free build's claim, checked against the graph it resolves.

`cargo build -p pgdt-xz-seek --no-default-features --features xz4rust` is a shipped
claim, and this is the sentence it ships -- stated here because this script is
what verifies it:

> **No crate in this configuration's resolved dependency graph, other than the
> standard library, permits `unsafe`: each declares `forbid(unsafe_code)` or
> `deny(unsafe_code)` crate-wide under the features this build resolves.**

Not "no C toolchain", which is a consequence. It is also weaker than "nothing
`unsafe` is compiled" -- a module-level `#[allow]` under a crate-level `deny`
would slip through -- and much stronger than asking whether the token appears.
The crates that make the graph reach it, and the ones whose absence is the
deliverable, are in `docs/design/decisions.md`, "D268".

The graph and its resolved features come from Cargo, never from a reading of
the manifests:

    cargo tree -p pgdt-xz-seek --no-default-features --features xz4rust \\
      -e normal,build --format "{p} {f}"

Each crate is then resolved to its source -- the registry unpack for a
published one, the directory itself for a path one -- and its crate root read
for a crate-wide declaration.

Three scope calls belong to the claim above rather than to its mechanism, and
they are the reason the sentence reads as it does: the standard library is the
floor, since `core`, `alloc` and `std` are full of `unsafe`, and it is absent
from the check only because `cargo tree` never prints the sysroot crates;
`dev-dependencies` are out of scope, which is what `-e normal,build` says,
because the harness shells out to `xz` and a test-only crate is in nobody's
binary; `build-dependencies` are in scope and audited like any other crate,
because a build script's `unsafe` runs on the machine doing the build. `cargo
tree` heads them with a bare `[build-dependencies]` line, read as a section
line (`SECTION`); any other header it might print does not parse and fails the
check, closed. The configuration has none today.

**A package's build script is a second crate root, and it is checked too.** It
is compiled from its own root, so the lib's crate-wide attribute does not reach
it, and the scope call above is about the code a build runs rather than about
which manifest table a dependency was declared in. A package whose build script
carries no declaration therefore fails exactly as a library would. Nothing in
this configuration has one -- `xz4rust` sets `build = false` explicitly -- so
this costs the graph nothing today and fails closed on the day a dependency
grows one.

**A `cfg_attr`-gated declaration counts only when its predicate is true under
the crate's resolved features.** That is the whole difference between a
guarantee and an attribute that happens to be in the source: `xz4rust` declares
`#![cfg_attr(feature = "no_unsafe", deny(unsafe_code))]`, and it is the
manifest's `features = [... "no_unsafe"]` that makes it real. The predicate
evaluator understands `feature = "..."`, `not`, `all` and `any`, and is
three-valued: anything else in a predicate -- a `target_arch`, a `--cfg` flag --
evaluates to *unknown*, and an unknown predicate does not count as a
declaration. Guessing in either direction is worse than refusing: reading an
unknown as true invents the guarantee, and this check exists because that
guarantee is the product.

**It fails closed on a source it cannot read.** `cargo tree` downloads and
unpacks every registry package it prints into the `CARGO_HOME` it runs under,
the host's, so a crate is in the graph with nothing to inspect only where the
homes searched are not that one (`--cargo-home`). That crate's problem names
it and tells the reader to build the configuration first, the check reads every
other crate, and the run fails at the end. It does not skip: a check whose
value is failing closed must never read "I could not look" as "it passed",
which is exactly how a SIMD path added in a patch release would slip by. The
`CARGO_HOME`s it reads are looked in in order (`default_cargo_homes`): the
release image's first, which `check.py`'s feature builds fill, then the
host's -- `$CARGO_HOME`, else `~/.cargo` -- which its own `cargo tree` fills.
Cargo.lock's checksums make the two unpacks of one version the same bytes, so
the order decides only where a crate is found. The error names the commands
that fill either (`resolve_source`). The script writes nothing itself.

*Rejected: running `cargo fetch` first*, which unpacks nothing the `cargo
tree` it runs does not.

**A change to `cargo tree`'s output is loud rather than silent**, which is why
the format is depended on without a register entry. A `{p}` that no longer
parses is reported per line; a `{f}` that stops printing features leaves
`xz4rust`'s gated declaration unresolved and fails it. There is no shape of
that drift in which a crate goes unread and the run still says the graph is
clean.

**The allowlist is empty, and both directions are checked.** An entry in it is a
defect with a `KD<k>` behind it, not a design, so it carries the identifier and
the reason in its value. An entry naming a crate the graph no longer resolves is
an error rather than dead text, for the same reason `deficiencies.py` resolves
its index in both directions: an exception nobody can see the subject of is an
exception that has stopped meaning anything.

*Rejected: `cargo geiger`.* An extra toolchain to install, historically brittle
against new Cargo releases, and it answers with a count where this needs a
pass/fail. *Rejected: a source-token grep with an allowlist.* It fails
`xz4rust`, whose `unsafe` is `cfg`-gated off by `no_unsafe`, so the allowlist
would swallow the one crate the story rests on. *Rejected: "no `unsafe` is
compiled into this configuration" as the claim.* It is the claim a caller wants
and verifying it means evaluating every `cfg` in every source file, which
nothing off the shelf does and a script in `scripts/` will not.

**This script holds the graph half of the claim only.** The other half is that
no call site names a crate outside that graph, and it is held by the
configuration's own build, which `check.py` lints and tests as a feature set
(`FEATURE_BUILDS`), since such a name is a compile error this script never
sees. `check.py` runs this script on every round, through its own test.

*Rejected: copying this reasoning into the design doc set.* The reader who needs
it is a session about to change a dependency edge, a feature, or a `cfg` over
one, and the round that runs this check names it when it fails, so a copy would
sit off the path it was meant to shorten while becoming a second authority on a
claim with one source. `docs/design/decisions.md` keeps only what it needs.

Usage:

    cd scripts
    uv run unsafe_free.py
    uv run python -m unittest test_unsafe_free
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
import tomllib
from dataclasses import dataclass, field
from pathlib import Path
from typing import Sequence

REPO = Path(__file__).resolve().parent.parent

#: The configuration the claim is about. Spelled here rather than passed in:
#: the property belongs to one configuration, and a script that would check any
#: configuration would let a passing run say nothing about the deliverable.
CARGO_TREE = (
    "cargo",
    "tree",
    "-p",
    "pgdt-xz-seek",
    "--no-default-features",
    "--features",
    "xz4rust",
    "-e",
    "normal,build",
    "--format",
    "{p} {f}",
)

#: Crates exempted from the claim, each with the reason and the `KD<k>` that
#: owns it. **Empty is the shipped state.** Keyed by `Crate.id`, so a version
#: bump or a change of source re-fails rather than inheriting an exception
#: granted to code nobody has looked at.
ALLOWLIST: dict[str, str] = {}

#: `cargo tree`'s drawing, stripped before the package is parsed.
TREE_PREFIX_RE = re.compile(r"^[\s│├└─|+\\`-]*")

#: `{p}` is `name vX.Y.Z` plus a parenthesized source for anything that is not
#: a crates.io registry package, and `{f}` is a comma-separated feature list
#: that may be empty. Parenthesized groups are pulled out first, so a path with
#: a space in it cannot be mistaken for the feature field.
PACKAGE_RE = re.compile(r"^(?P<name>\S+)\s+v(?P<version>\S+)(?P<rest>.*)$")
PAREN_RE = re.compile(r"\(([^)]*)\)")

#: The one section header `-e normal,build` makes `cargo tree` print, under
#: which a package's build-dependencies are drawn like any other edge.
SECTION = "[build-dependencies]"

#: The two lint levels that make the claim. `warn` does not: it is a request,
#: not a refusal.
DENYING = ("forbid", "deny")


@dataclass(frozen=True)
class Crate:
    """One package in the resolved graph."""

    name: str
    version: str
    #: The parenthesized source `cargo tree` printed: a directory for a path
    #: package, a URL for a git one, absent for crates.io.
    source: str | None
    #: The features Cargo resolved for it, which is what a `cfg_attr` predicate
    #: is evaluated against.
    features: frozenset[str] = field(default_factory=frozenset)

    @property
    def id(self) -> str:
        """`name version`, then the source in parentheses where there is one,
        as `{p}` prints it: the key the graph, the allowlist and the report
        hold a crate by. Two packages may share a name and version, a path or
        git one beside the published one, and each is its own source to read.
        """
        if self.source is None:
            return f"{self.name} {self.version}"
        return f"{self.name} {self.version} ({self.source})"


@dataclass(frozen=True)
class Declaration:
    """A crate-wide refusal of `unsafe`, and where it was found."""

    #: The crate root, repo- or registry-relative for the report.
    path: str
    line: int
    #: The attribute as written, for the report.
    text: str


@dataclass(frozen=True)
class Root:
    """One compiled crate root of a package."""

    #: "lib" or "build script".
    kind: str
    path: Path


# --------------------------------------------------------------------------
# `cargo tree`
# --------------------------------------------------------------------------


def parse_tree(text: str) -> tuple[list[Crate], list[str]]:
    """The graph `cargo tree` printed, deduplicated, with what failed to parse.

    A crate is one `Crate.id`, its source included. A repeated subtree is
    printed once in full and thereafter as one line marked `(*)`, its features
    included; those lines are skipped, so a crate is read once, from its full
    entry. A `SECTION` line is skipped too, the crates beneath it read like any
    other.
    """
    crates: dict[str, Crate] = {}
    problems: list[str] = []
    for raw in text.splitlines():
        line = TREE_PREFIX_RE.sub("", raw).strip()
        if not line or line == SECTION:
            continue
        m = PACKAGE_RE.match(line)
        if not m:
            problems.append(f"cannot parse `cargo tree` line: {raw!r}")
            continue
        rest = m.group("rest")
        annotations = [a.strip() for a in PAREN_RE.findall(rest)]
        if "*" in annotations:
            continue
        leftover = PAREN_RE.sub("", rest).strip()
        features = frozenset(f for f in leftover.split(",") if f) if leftover else frozenset()
        source = next(
            (a for a in annotations if a and a != "proc-macro"),
            None,
        )
        crate = Crate(m.group("name"), m.group("version"), source, features)
        seen = crates.get(crate.id)
        if seen is None:
            crates[crate.id] = crate
        elif seen.features != crate.features:
            problems.append(
                f"{crate.id} appears twice with different features: "
                f"{sorted(seen.features)} and {sorted(crate.features)}"
            )
    return list(crates.values()), problems


def run_cargo_tree(repo: Path) -> str:
    """The configuration's graph, from Cargo.

    A failure here is not a graph with no problems in it: it is a graph nobody
    read, so it is raised rather than reported as a clean run.
    """
    proc = subprocess.run(
        CARGO_TREE, cwd=repo, capture_output=True, text=True, check=False
    )
    if proc.returncode != 0:
        raise RuntimeError(
            "`cargo tree` failed, so the graph was never read:\n"
            + (proc.stderr.strip() or proc.stdout.strip())
        )
    return proc.stdout


# --------------------------------------------------------------------------
# Sources
# --------------------------------------------------------------------------


def registry_roots(cargo_home: Path) -> list[Path]:
    """Every unpacked-registry directory under a `CARGO_HOME`.

    There is more than one in practice -- a sparse index and a git index hash to
    different directory names -- and which one holds a given crate is not ours
    to predict.
    """
    src = cargo_home / "registry" / "src"
    if not src.is_dir():
        return []
    return sorted(p for p in src.iterdir() if p.is_dir())


def resolve_source(crate: Crate, roots: Sequence[Path]) -> tuple[Path | None, str | None]:
    """The package directory, or why it could not be found.

    A path package is its own directory and is always readable; a registry
    package is unpacked only under a `CARGO_HOME` something downloaded it into,
    which is the fail-closed case this returns a reason for.
    """
    if crate.source is not None:
        if crate.source.startswith("/"):
            directory = Path(crate.source)
            if directory.is_dir():
                return directory, None
            return None, f"{crate.id}: its source is not a directory"
        return None, (
            f"{crate.id}: its source is neither the registry nor a path — this "
            "check reads only those two"
        )
    for root in roots:
        directory = root / f"{crate.name}-{crate.version}"
        if directory.is_dir():
            return directory, None
    return None, (
        f"{crate.id} has no unpacked source under the registry — build the "
        "configuration first, in the release image (`mise run check`, or `cd scripts "
        "&& uv run release.py run -- cargo build -p pgdt-xz-seek --no-default-features "
        "--features xz4rust`)"
    )


def crate_roots(directory: Path) -> tuple[list[Root], list[str]]:
    """Every crate root a build of this package compiles, and what it could not
    read.

    The library root, and the build script when the package has one. Binaries,
    examples, tests and benches are not compiled into a dependent and are not
    the claim's subject.
    """
    manifest = directory / "Cargo.toml"
    problems: list[str] = []
    if not manifest.is_file():
        return [], [f"{directory} has no Cargo.toml"]
    try:
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as exc:
        return [], [f"{manifest} does not parse: {exc}"]

    roots: list[Root] = []
    lib = data.get("lib", {})
    lib_path = lib.get("path")
    if lib_path:
        roots.append(Root("lib", directory / lib_path))
    elif (directory / "src" / "lib.rs").is_file():
        roots.append(Root("lib", directory / "src" / "lib.rs"))

    build = data.get("package", {}).get("build")
    if isinstance(build, str):
        roots.append(Root("build script", directory / build))
    elif build is None and (directory / "build.rs").is_file():
        roots.append(Root("build script", directory / "build.rs"))
    elif build is True:
        roots.append(Root("build script", directory / "build.rs"))

    for root in roots:
        if not root.path.is_file():
            problems.append(f"{root.kind} root {root.path} does not exist")
    return [r for r in roots if r.path.is_file()], problems


# --------------------------------------------------------------------------
# Inner attributes
# --------------------------------------------------------------------------


def inner_attributes(text: str) -> list[tuple[int, str]]:
    """The crate-level inner attributes, each with its 1-based line.

    Rust requires inner attributes at the head of the file, before any item, so
    the scan walks whitespace and comments and stops at the first thing that is
    neither those nor `#!`. That is what keeps a `#![deny(...)]` inside an
    inline `mod` from being read as a crate-wide declaration -- which would be
    the exact false pass this check exists to prevent.
    """
    out: list[tuple[int, str]] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if ch.isspace():
            i += 1
            continue
        if text.startswith("//", i):
            end = text.find("\n", i)
            i = n if end < 0 else end + 1
            continue
        if text.startswith("/*", i):
            depth = 0
            j = i
            while j < n:
                if text.startswith("/*", j):
                    depth += 1
                    j += 2
                elif text.startswith("*/", j):
                    depth -= 1
                    j += 2
                    if depth == 0:
                        break
                else:
                    j += 1
            i = j
            continue
        if text.startswith("#![", i):
            end = _matching_bracket(text, i + 2)
            if end is None:
                break
            out.append((text.count("\n", 0, i) + 1, text[i + 3 : end].strip()))
            i = end + 1
            continue
        break
    return out


def _matching_bracket(text: str, open_at: int) -> int | None:
    """The index of the `]` closing the `[` at `open_at`, or None.

    String literals are skipped, so a `]` inside `reason = "…]…"` does not close
    the attribute early.
    """
    depth = 0
    i = open_at
    n = len(text)
    while i < n:
        ch = text[i]
        if ch == '"':
            i += 1
            while i < n:
                if text[i] == "\\":
                    i += 2
                    continue
                if text[i] == '"':
                    break
                i += 1
        elif ch == "[":
            depth += 1
        elif ch == "]":
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return None


def split_args(text: str) -> list[str]:
    """A comma-separated attribute argument list, split at the top level only."""
    out: list[str] = []
    depth = 0
    start = 0
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if ch == '"':
            i += 1
            while i < n:
                if text[i] == "\\":
                    i += 2
                    continue
                if text[i] == '"':
                    break
                i += 1
        elif ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
        elif ch == "," and depth == 0:
            out.append(text[start:i].strip())
            start = i + 1
        i += 1
    tail = text[start:].strip()
    if tail:
        out.append(tail)
    return [a for a in out if a]


def split_call(text: str) -> tuple[str, str | None]:
    """`forbid(unsafe_code)` into its name and its argument text."""
    text = text.strip()
    open_at = text.find("(")
    if open_at < 0 or not text.endswith(")"):
        return text, None
    return text[:open_at].strip(), text[open_at + 1 : -1]


FEATURE_RE = re.compile(r'^feature\s*=\s*"([^"]*)"$')


def eval_cfg(pred: str, features: frozenset[str]) -> bool | None:
    """A `cfg` predicate over features alone: True, False, or unknown.

    Three-valued on purpose. `not(unknown)` is unknown, an `all` is False as
    soon as one term is, an `any` is True as soon as one term is, and anything
    this does not understand stays unknown all the way out -- where the caller
    declines to count it. Collapsing unknown to True would invent the
    guarantee, and so would collapsing it to False, through a `not`; only the
    caller, at the top, reads unknown as no declaration.
    """
    pred = pred.strip()
    m = FEATURE_RE.match(pred)
    if m:
        return m.group(1) in features
    name, args = split_call(pred)
    if args is None:
        return None
    terms = [eval_cfg(a, features) for a in split_args(args)]
    if name == "not":
        if len(terms) != 1 or terms[0] is None:
            return None
        return not terms[0]
    if name == "all":
        if any(t is False for t in terms):
            return False
        return None if any(t is None for t in terms) else True
    if name == "any":
        if any(t is True for t in terms):
            return True
        return None if any(t is None for t in terms) else False
    return None


def declares_no_unsafe(attr: str, features: frozenset[str]) -> bool:
    """Whether one inner attribute refuses `unsafe` crate-wide."""
    name, args = split_call(attr)
    if args is None:
        return False
    if name in DENYING:
        return any(a.strip() == "unsafe_code" for a in split_args(args))
    if name == "cfg_attr":
        parts = split_args(args)
        if len(parts) < 2:
            return False
        if eval_cfg(parts[0], features) is not True:
            return False
        return any(declares_no_unsafe(p, features) for p in parts[1:])
    return False


def gated_declaration(attr: str) -> bool:
    """Whether an attribute declares behind a `cfg_attr`, whatever its predicate.

    Only used to tell a reader why a crate failed: "it has the attribute, and
    its predicate is not true under this configuration" is a different fix
    from "it has no such attribute at all". The predicate may name a feature
    or something no feature turns on, a `target_arch` or a `--cfg`.
    """
    name, args = split_call(attr)
    if args is None:
        return False
    if name == "cfg_attr":
        parts = split_args(args)
        return len(parts) >= 2 and any(
            declares_no_unsafe(p, frozenset()) or gated_declaration(p) for p in parts[1:]
        )
    return False


# --------------------------------------------------------------------------
# The check
# --------------------------------------------------------------------------


def inspect(root: Root, crate: Crate, repo: Path) -> tuple[Declaration | None, list[str]]:
    """One crate root: its declaration, or the reasons it has none."""
    try:
        text = root.path.read_text(encoding="utf-8", errors="replace")
    except OSError as exc:
        return None, [f"{crate.id}: cannot read {root.kind} root {root.path}: {exc}"]
    attrs = inner_attributes(text)
    for line, attr in attrs:
        if declares_no_unsafe(attr, crate.features):
            return Declaration(_display(root.path, repo), line, _one_line(attr)), []
    for line, attr in attrs:
        if gated_declaration(attr):
            return None, [
                f"{crate.id}: {root.kind} root {_display(root.path, repo)}:{line} "
                f"declares `{_one_line(attr)}`, whose predicate is not true under "
                f"the features this configuration resolves "
                f"({', '.join(sorted(crate.features)) or 'none'})"
            ]
    return None, [
        f"{crate.id}: {root.kind} root {_display(root.path, repo)} declares neither "
        "`forbid(unsafe_code)` nor `deny(unsafe_code)` crate-wide, so it permits "
        "`unsafe`"
    ]


def _one_line(text: str) -> str:
    return " ".join(text.split())


def _display(path: Path, repo: Path) -> str:
    try:
        return str(path.relative_to(repo))
    except ValueError:
        pass
    parts = path.parts
    if "src" in parts:
        i = len(parts) - 1 - parts[::-1].index("src")
        if i >= 1:
            return str(Path(*parts[i - 1 :]))
    return str(path)


@dataclass
class Result:
    crate: Crate
    declarations: list[Declaration] = field(default_factory=list)
    problems: list[str] = field(default_factory=list)
    allowed: str | None = None

    @property
    def ok(self) -> bool:
        return self.allowed is not None or not self.problems


def audit(
    crates: Sequence[Crate],
    roots: Sequence[Path],
    repo: Path,
    allowlist: dict[str, str] | None = None,
) -> tuple[list[Result], list[str]]:
    """Every crate in the graph, one per name, version and source
    (`Crate.id`), and the allowlist entries nothing resolved."""
    allowlist = ALLOWLIST if allowlist is None else allowlist
    results: list[Result] = []
    unused = dict(allowlist)
    for crate in sorted(crates, key=lambda c: (c.name, c.version, c.source or "")):
        result = Result(crate)
        result.allowed = unused.pop(crate.id, allowlist.get(crate.id))
        directory, why = resolve_source(crate, roots)
        if directory is None:
            result.problems.append(why or f"{crate.id}: no source")
        else:
            found, problems = crate_roots(directory)
            result.problems.extend(f"{crate.id}: {p}" for p in problems)
            if not found:
                result.problems.append(
                    f"{crate.id}: no library and no build script under {directory}"
                )
            for root in found:
                declaration, problems = inspect(root, crate, repo)
                if declaration is not None:
                    result.declarations.append(declaration)
                result.problems.extend(problems)
        results.append(result)
    stale = [
        f"the allowlist exempts {name}, which this configuration's graph does not "
        "resolve — an exception with no subject"
        for name in sorted(unused)
    ]
    return results, stale


def report(results: Sequence[Result], problems: Sequence[str], out=sys.stdout) -> None:
    """One row per crate, headed `name version`, its source on a line of its
    own where it has one, so a path's length does not set the column."""
    width = max((len(f"{r.crate.name} {r.crate.version}") for r in results), default=0) + 2
    print(
        f"{len(results)} crates in the graph of "
        "`--no-default-features --features xz4rust`, other than the standard "
        "library.\n",
        file=out,
    )
    for result in results:
        if result.declarations:
            where = "; ".join(
                f"{d.text} at {d.path}:{d.line}" for d in result.declarations
            )
        elif result.allowed is not None:
            where = f"allowlisted — {result.allowed}"
        else:
            where = "no crate-wide declaration"
        label = f"{result.crate.name} {result.crate.version}"
        print(f"  {label:<{width}}{where}", file=out)
        if result.crate.source is not None:
            print(f"  {'':<{width}}source: {result.crate.source}", file=out)
        features = ", ".join(sorted(result.crate.features))
        if features:
            print(f"  {'':<{width}}features: {features}", file=out)
    print(file=out)
    if problems:
        print("The graph does not carry the claim:", file=out)
        for p in problems:
            print(f"  {p}", file=out)
    else:
        print(
            "Nothing in this graph permits `unsafe` but what the allowlist "
            "exempts: every other crate declares `forbid(unsafe_code)` or "
            "`deny(unsafe_code)` crate-wide under the features it resolves.",
            file=out,
        )


def check(
    repo: Path = REPO,
    cargo_homes: Sequence[Path] | None = None,
    tree_text: str | None = None,
    allowlist: dict[str, str] | None = None,
    out=sys.stdout,
) -> int:
    if tree_text is None:
        try:
            tree_text = run_cargo_tree(repo)
        except RuntimeError as exc:
            print(exc, file=out)
            return 1
    crates, problems = parse_tree(tree_text)
    if not crates:
        print(
            "`cargo tree` resolved no crates, so nothing was checked — that is a "
            "failure, not a clean graph.",
            file=out,
        )
        return 1
    homes = cargo_homes if cargo_homes is not None else default_cargo_homes()
    roots = [root for home in homes for root in registry_roots(home)]
    results, stale = audit(crates, roots, repo, allowlist)
    for result in results:
        if result.allowed is None:
            problems.extend(result.problems)
    problems.extend(stale)
    report(results, problems, out=out)
    return 1 if problems else 0


def default_cargo_homes() -> tuple[Path, Path]:
    """The `CARGO_HOME`s searched, in order: the release image's, then the
    host's."""
    import os

    import release

    host = Path(os.environ.get("CARGO_HOME") or (Path.home() / ".cargo"))
    return release.state_dirs()["cargo-home"], host


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        "--repo", type=Path, default=REPO, help="repository root (tests use this)"
    )
    parser.add_argument(
        "--cargo-home",
        type=Path,
        action="append",
        default=None,
        help="a CARGO_HOME to search, repeated in order; default the release "
        "image's, then the host's",
    )
    args = parser.parse_args(argv)
    return check(args.repo, args.cargo_home)


if __name__ == "__main__":
    raise SystemExit(main())
