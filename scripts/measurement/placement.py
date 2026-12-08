"""The placement joiner: each chunk an introspection build heard scanned
(`pgdt_core::instrument`'s placement, `pgdt::placement`), joined to the probe
window it was scanned in (`pgdt::probe`), and per window whether each chunk was
written and scanned in one L3 domain. An attribution, never a figure
(`docs/design/roadmap.md`, "Attribution is introspective; only the gate is
blind"); `measure.py --placement-recipe` prints the runs it reads.

**What a chunk is read as.** Its event names the CPU its write began and ended
on and the CPU its scan began and ended on, and the cache domains are said
once beside them (`cache domains`, `l3=`). A chunk is **one L3** where all four
CPUs share a domain, **crossed** where its write ended in one domain and its
scan began in another, **moved** where neither holds -- a thread changed domain
inside its own span -- and **unknown** where a CPU is `-1` or in no domain
said, or no write was heard. Its buffer's last release is read the same way against its write.

**What a chunk is joined to.** The run's log stamps each event as it is
emitted, a chunk's as its scan ends and a window's as its last piece is
folded, the window having begun `nanos` before. A `rows` chunk belongs to the
`rows` window whose span holds its stamp, a `run` chunk to the `run` window's;
the serial loop's, a back-fill's and a replay's belong to none and are counted
per reader. An `.xz` input's `rows` chunk names the latest write whose region
holds its first byte, so about half of them name another piece's decode of a
block the two share (`docs/design/decisions.md`, "D15"), which no reader
changes.

Usage:

    cd scripts && uv run python -m measurement.placement <run>.log [<run>.log ...]
"""

from __future__ import annotations

import argparse
import calendar
import re
import statistics
import sys
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Sequence

import release

from measurement import parsing

#: The context `tracing`'s format writes before the message of an event
#: inside a span: each span from the root, its name and its fields in braces
#: where it has any, each closed by `:`, then a space. A quoted field may hold
#: a brace. A message whose first word ends in `:` would read as a span's; none
#: the joiner reads does.
SPAN_CONTEXT = r'(?:[^\s{}:]+(?:\{(?:"(?:[^"\\]|\\.)*"|[^}"])*\})?:)+ '

#: An event line of the status output, as `pgdt` writes it under `PGDT_LOG`:
#: its RFC 3339 stamp, its level, any span's context (`SPAN_CONTEXT`), skipped,
#: its message, then its fields.
EVENT_RE = re.compile(
    r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(?:\.(\d+))?Z\s+DEBUG\s+(?:" + SPAN_CONTEXT + r")?(.*)$"
)

#: Each message the joiner reads, and the fields its line must carry.
CHUNK_FIELDS = (
    "reader",
    "offset",
    "len",
    "scan_tid",
    "scan_began",
    "scan_ended",
    "scan_nanos",
    "wrote",
    "write_tid",
    "write_began",
    "write_ended",
    "released",
    "waited_nanos",
)

#: One field of an event line: a name, `_` and digits allowed, and its value,
#: quoted where it is text (a `&str` field) and bare where it is displayed,
#: so a displayed value holding a space is cut at it.
FIELD_RE = re.compile(r'\b([a-z][a-z0-9_]*)=("[^"]*"|\S+)')

#: The fields of a chunk read as text; every other is an integer.
CHUNK_TEXT = frozenset({"reader", "wrote"})

#: The readers whose chunks a probe window holds, and the window shape each
#: reads (`interior/width.rs`, `Shape`).
WINDOWED = {"rows": "rows", "run": "run"}

#: What a chunk is read as, in the order a report lists them.
VERDICTS = ("one L3", "crossed", "moved", "unknown")


def stamp_ns(seconds: str, fraction: str | None) -> int:
    """An event's stamp, in nanoseconds since the epoch."""
    whole = calendar.timegm(time.strptime(seconds, "%Y-%m-%dT%H:%M:%S"))
    digits = (fraction or "").ljust(9, "0")[:9]
    return whole * 1_000_000_000 + int(digits)


def fields(rest: str, message: str) -> dict[str, str]:
    """The fields following `message` on an event line, quotes stripped."""
    return {k: v.strip('"') for k, v in FIELD_RE.findall(rest[len(message) :])}


@dataclass
class Window:
    """One probe window: its shape, its width, its span and what it carried."""

    index: int
    shape: str
    width: int
    began: int
    ended: int
    bytes: int
    nanos: int
    closes: bool
    chunks: list[dict] = field(default_factory=list)

    @property
    def rate(self) -> float:
        """The window's rate, in MB/s."""
        return self.bytes / self.nanos * 1000 if self.nanos else 0.0


@dataclass
class Log:
    """What one run's log said: its cache domains, its windows and its chunks."""

    domains: list[frozenset[int]]
    windows: list[Window]
    chunks: list[dict]


def parse_log(text: str) -> Log:
    """Every `cache domains`, `scan window` and `chunk` event of a log.

    **A chunk or window line missing a field is refused**, not skipped: the
    event changed shape, and a join reading the rest would describe fewer
    chunks than the run scanned. So is a log holding chunks and no domains."""
    domains: list[frozenset[int]] = []
    windows: list[Window] = []
    chunks: list[dict] = []
    for line in text.splitlines():
        match = EVENT_RE.match(line)
        if not match:
            continue
        at = stamp_ns(match.group(1), match.group(2))
        rest = match.group(3)
        if rest.startswith("cache domains"):
            l3 = fields(rest, "cache domains").get("l3", "")
            domains = [release.parse_cpu_list(group) for group in l3.split()]
        elif rest.startswith("scan window"):
            got = fields(rest, "scan window")
            missing = [name for name in parsing.PROBE_FIELDS if name not in got]
            if missing:
                raise ValueError(f"a `scan window` line lacks {missing}: {line!r}")
            read = {name: kind(got[name]) for name, kind in parsing.PROBE_FIELDS.items()}
            windows.append(
                Window(
                    index=len(windows),
                    shape=read["shape"],
                    width=read["width"],
                    began=at - read["nanos"],
                    ended=at,
                    bytes=read["bytes"],
                    nanos=read["nanos"],
                    closes=read["closes"],
                )
            )
        elif rest.startswith("chunk "):
            got = fields(rest, "chunk")
            missing = [name for name in CHUNK_FIELDS if name not in got]
            if missing:
                raise ValueError(f"a `chunk` line lacks {missing}: {line!r}")
            chunk = {n: got[n] if n in CHUNK_TEXT else int(got[n]) for n in CHUNK_FIELDS}
            chunk["at"] = at
            chunks.append(chunk)
    if chunks and not domains:
        raise ValueError("the log holds chunks and no `cache domains` line to read their CPUs by")
    return Log(domains, windows, chunks)


def domain_of(cpu: int, domains: Sequence[frozenset[int]]) -> int | None:
    """The index of the domain holding `cpu`, or `None`."""
    if cpu < 0:
        return None
    return next((i for i, group in enumerate(domains) if cpu in group), None)


def verdict(chunk: dict, domains: Sequence[frozenset[int]]) -> str:
    """What `chunk` is read as (`VERDICTS`)."""
    cpus = [chunk[k] for k in ("write_began", "write_ended", "scan_began", "scan_ended")]
    held = [domain_of(cpu, domains) for cpu in cpus]
    if chunk["wrote"] == "unknown" or None in held:
        return "unknown"
    if len(set(held)) == 1:
        return "one L3"
    if held[1] != held[2]:
        return "crossed"
    return "moved"


def released_crossed(chunk: dict, domains: Sequence[frozenset[int]]) -> bool | None:
    """Whether `chunk`'s buffer was last released in another domain than its
    write began in, `None` where either is unknown."""
    released = domain_of(chunk["released"], domains)
    began = domain_of(chunk["write_began"], domains)
    if released is None or began is None:
        return None
    return released != began


def join(log: Log) -> list[dict]:
    """Each chunk placed in the window holding it, where its reader is
    windowed, and handed back with nowhere to go otherwise."""
    by_shape: dict[str, list[Window]] = {}
    for window in log.windows:
        by_shape.setdefault(window.shape, []).append(window)
    loose = []
    for chunk in log.chunks:
        shape = WINDOWED.get(chunk["reader"])
        home = next(
            (w for w in by_shape.get(shape or "", []) if w.began <= chunk["at"] <= w.ended),
            None,
        )
        if home is None:
            loose.append(chunk)
        else:
            home.chunks.append(chunk)
    return loose


def counts(chunks: Sequence[dict], domains: Sequence[frozenset[int]]) -> dict[str, int]:
    """How many of `chunks` are read as each verdict."""
    out = {v: 0 for v in VERDICTS}
    for chunk in chunks:
        out[verdict(chunk, domains)] += 1
    return out


def report(log: Log) -> str:
    """The joined log: a line a window, then each reader's chunks outside any
    window, then each window width's median rate apart by whether every chunk
    it held stayed in one L3, any crossed, or neither."""
    loose = join(log)
    lines = [
        f"cache domains: {' '.join(release.cpu_list(g) for g in log.domains) or 'none said'}",
        "",
        "window | shape | width | MB/s | closes | chunks | " + " | ".join(VERDICTS) + " | released elsewhere",
    ]
    for w in log.windows:
        c = counts(w.chunks, log.domains)
        elsewhere = sum(1 for chunk in w.chunks if released_crossed(chunk, log.domains))
        lines.append(
            f"{w.index} | {w.shape} | {w.width} | {w.rate:.0f} | {str(w.closes).lower()} | "
            f"{len(w.chunks)} | " + " | ".join(str(c[v]) for v in VERDICTS) + f" | {elsewhere}"
        )
    lines += ["", "reader (outside any window) | chunks | " + " | ".join(VERDICTS)]
    readers: dict[str, list[dict]] = {}
    for chunk in loose:
        readers.setdefault(chunk["reader"], []).append(chunk)
    for reader, chunks in sorted(readers.items()):
        c = counts(chunks, log.domains)
        lines.append(f"{reader} | {len(chunks)} | " + " | ".join(str(c[v]) for v in VERDICTS))
    lines += ["", "shape | width | windows' chunks | windows | median MB/s"]
    groups: dict[tuple[str, int, str], list[float]] = {}
    for w in log.windows:
        if not w.chunks:
            continue
        held = {verdict(chunk, log.domains) for chunk in w.chunks}
        kind = "all one L3" if held == {"one L3"} else "any crossed" if "crossed" in held else "other"
        groups.setdefault((w.shape, w.width, kind), []).append(w.rate)
    for (shape, width, kind), rates in sorted(groups.items()):
        lines.append(f"{shape} | {width} | {kind} | {len(rates)} | {statistics.median(rates):.0f}")
    return "\n".join(lines)


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("logs", nargs="+", type=Path, help="a run's stderr, under PGDT_LOG naming both targets")
    args = parser.parse_args(argv)
    for path in args.logs:
        print(f"== {path}")
        try:
            print(report(parse_log(path.read_text())))
        except ValueError as exc:
            print(f"refused: {exc}", file=sys.stderr)
            return 1
        print()
    return 0


if __name__ == "__main__":
    sys.exit(main())
