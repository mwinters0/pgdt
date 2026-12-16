"""`cache-written`: a finished cache's size over a compressed dump, every byte
a parse writes to make it, and a repeat query over the zstd one."""

from __future__ import annotations

import re
import shlex
import subprocess
import tempfile
from dataclasses import dataclass
from pathlib import Path
from typing import TYPE_CHECKING, Callable, Sequence

import contained

from measurement import formatting
from measurement import inputs
from measurement import runspec
from measurement import shapes
from measurement.figures import prose

if TYPE_CHECKING:
    from measurement.config import Config
    from measurement.timing import Session


FIGURE = "cache-written"

#: How many times each file's parse is traced. **More than once because a save
#: falls due by the clock** (`docs/design/decisions.md`, "D62"): so how many a
#: parse makes, and what they copy, can differ run to run.
TRACES = 3

#: The repeat query, over the zstd file, whose cache is the one nearly all
#: windows.
QUERY = runspec.RunSpec("pgdt", "split_zst", shapes.REPEAT_QUERY, "warm", "repeat query, zstd")

#: Where the traced parse writes its cache, and the directory its windows spill
#: in: the container's own layer, as the query's builder does
#: (`shapes.CACHE_PARSE`). Not tmpfs, whose pages are the container's memory.
CACHE = "/tmp/x.pgdt"

CACHE_DIR = "/tmp/"

#: The calls a file is written by, and what renames a save over the cache. The
#: last three name their destination second and no save makes one today, so
#: one that moved any byte is refused rather than misread.
WRITES = ("write", "writev", "pwrite64", "pwritev", "pwritev2")
RENAMES = ("rename", "renameat", "renameat2")
COPIES = ("copy_file_range", "sendfile", "splice")

#: The file the traced parse's container leaves the cache's size in, beside
#: each thread's trace.
SIZE_FILE = "cache-size"

#: One write under `strace -y`: its call, the path of the file written, a mark
#: where that file has no name left, and what it wrote. A failed call answers
#: `-1` and wrote nothing, so it matches none.
_WRITE = re.compile(rf"^({'|'.join(WRITES)})\(\d+<(.*?)>(\(deleted\))?, .*\) = (\d+)$")
_RENAME = re.compile(rf"^(?:{'|'.join(RENAMES)})\(.*?\"([^\"]+)\", .*?\"([^\"]+)\".*\) = 0$")
_COPY = re.compile(rf"^(?:{'|'.join(COPIES)})\(.*\) = [1-9]\d*$")


@dataclass(frozen=True)
class CacheWrites:
    """What one parse wrote to make its cache."""

    #: The finished cache's size.
    size: int
    #: Bytes written to the file with no name a first pass spills its windows
    #: to, so every window once.
    spilled: int
    #: Bytes written to every file a save renamed over the cache.
    saved: int
    #: How many such files there were.
    saves: int

    @property
    def written(self) -> int:
        return self.spilled + self.saved


def parse_trace(text: str, size: int) -> CacheWrites:
    """The writes of one traced parse that left a cache of `size` bytes, each
    thread's trace after another (`strace -ff`, so no call is split across two
    lines).

    **Refused where the trace does not account for the cache**: a byte written
    in its directory to a file that is neither a save nor the spill, a call
    this reads no destination of, or a last save that wrote another count than
    the cache holds. Each would publish a sum some write is missing from."""
    by_path: dict[str, int] = {}
    spilled, renamed = 0, set()
    for line in text.splitlines():
        if match := _WRITE.match(line):
            _, path, unnamed, count = match.groups()
            if not path.startswith(CACHE_DIR):
                continue
            if unnamed:
                spilled += int(count)
            else:
                by_path[path] = by_path.get(path, 0) + int(count)
        elif match := _RENAME.match(line):
            if match.group(2) == CACHE:
                renamed.add(match.group(1))
        elif _COPY.match(line):
            raise RuntimeError(f"the trace holds a copy whose bytes this does not count: {line}")
    if strays := sorted(set(by_path) - renamed):
        raise RuntimeError(f"the traced parse wrote files no save renamed: {', '.join(strays)}")
    if not renamed:
        raise RuntimeError("the traced parse saved no cache")
    # The finished cache is one of the saves, whichever thread's trace the
    # last of them is in.
    if size not in (by_path.get(path, 0) for path in renamed):
        raise RuntimeError(
            f"the cache holds {size} bytes and no save wrote that many: "
            f"{sorted(by_path.get(path, 0) for path in renamed)}"
        )
    return CacheWrites(size, spilled, sum(by_path.values()), len(renamed))


def trace_argv(cfg: Config, binary: Path, dump: Path, out: Path) -> list[str]:
    """The traced parse: the query's builder (`shapes.CACHE_PARSE`) over
    `dump` by `binary`, in a container of the register's, leaving in `out` one
    trace file a thread and the cache's size (`SIZE_FILE`). **Files and not
    the container's stdout**, which `nerdctl` cuts short where it is long.
    The stderr is the container's, so a failure says why."""
    parse = shapes.CACHE_PARSE.replace("/pgdt ", f"{shlex.quote(str(binary))} ", 1).replace(
        "--source /dump.sql", f"--source {shlex.quote(str(dump))}", 1
    )
    calls = ",".join((*WRITES, *RENAMES, *COPIES))
    script = (
        f"set -e; strace -ff -y -s 0 -e trace={calls} -o {shlex.quote(str(out))}/t {parse} >/dev/null; "
        f"stat -c %s {CACHE} >{shlex.quote(str(out))}/{SIZE_FILE}"
    )
    return contained.argv(["bash", "-c", script], cfg.memory, container=cfg.container_argv())


def trace_writes(cfg: Config, binary: Path, dump: Path, log: Callable[[str], None]) -> dict[str, str]:
    """One parse's writes, as `Session.recorded` keeps them. Traced, so never
    timed."""
    if cfg.dry_run:
        return {"size": "300000000", "spilled": "290000000", "saved": "1200000000", "saves": "6"}
    with tempfile.TemporaryDirectory(dir=cfg.warm_dir) as tmp:
        out = Path(tmp)
        proc = subprocess.run(
            trace_argv(cfg, binary, dump, out), text=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE
        )
        if proc.returncode != 0:
            raise RuntimeError(f"the traced parse of {dump} failed:\n{proc.stderr[-2000:]}")
        text = "".join(path.read_text() for path in sorted(out.glob("t.*")))
        got = parse_trace(text, int((out / SIZE_FILE).read_text()))
    log(f"  {dump.name}: a {got.size}-byte cache, {got.spilled} spilled, {got.saved} by {got.saves} saves")
    return {name: str(getattr(got, name)) for name in ("size", "spilled", "saved", "saves")}


def writes(session: Session, name: str) -> list[CacheWrites]:
    """Input `name`'s `TRACES` traces, taken once a sitting and served from it
    in a render."""

    def ask() -> dict[str, str]:
        return trace_writes(
            session.cfg, session.binary_path("pgdt"), session.input_path(name, "warm"), session.log
        )

    got = [
        session.recorded(f"{FIGURE}/writes/{name}/{n}", f"trace {n} of {name!r}'s parse", ask)
        for n in range(TRACES)
    ]
    return [CacheWrites(**{key: int(value) for key, value in one.items()}) for one in got]


def query_problems(report: dict[str, str]) -> list[str]:
    """Why the repeat query does not read what the figure says: rows asked for
    that it did not return, or no row group skipped."""
    bad = []
    if report.get("rows_returned") != str(len(shapes.REPEAT_IDS)):
        bad.append(f"it returned {report.get('rows_returned', 'no')} row(s) of {len(shapes.REPEAT_IDS)}")
    if int(report.get("skipped_groups", "0")) == 0:
        bad.append("its statistics skipped no row group")
    return bad


def _median_range(values: Sequence[int], fmt: Callable[[int], str]) -> str:
    """The middle of `TRACES` counts, and their range where it reads as one."""
    middle, *ends = (fmt(int(v)) for v in (formatting.median(values), *formatting.spread(values)))
    return middle if len(set(ends)) == 1 else f"{middle} ({'–'.join(ends)})"


def run_cache_written(session: Session) -> str:
    """Over a dump of several tables in each codec whose cache holds windows:
    the finished cache's size beside the dump's, and every byte one parse wrote
    to make it, the windows as a first pass spills them and each save's whole
    copy apart, read off a trace; and the wall clock of a repeat query over the
    zstd file's cache, whose rows lie units apart."""
    session.sweep(FIGURE, [QUERY], session.cfg.reps(6))
    report = session.reported.get(QUERY.key(FIGURE), {})
    if problems := query_problems(report):
        raise RuntimeError(f"{FIGURE}'s repeat query: " + "; ".join(problems))

    rows, traces = [], []
    for name, label in inputs.SPLIT_INPUTS:
        dump, got = session.input_size(name, "warm"), writes(session, name)
        size = int(formatting.median([one.size for one in got]))
        spilled = int(formatting.median([one.spilled for one in got]))
        total = formatting.median([one.written for one in got])
        rows.append(
            [
                label,
                formatting._fmt_bytes(dump),
                formatting._fmt_bytes(size),
                f"{size / dump:.1%}",
                formatting._fmt_bytes(spilled),
                _median_range([one.saves for one in got], str),
                _median_range([one.saved for one in got], formatting._fmt_bytes),
                _median_range([one.written for one in got], formatting._fmt_bytes),
                f"**{total / size:.1f}×**",
            ]
        )
        traces.append(
            f"- {label}: "
            + "; ".join(f"{one.size:,} / {one.spilled:,} / {one.saved:,} / {one.saves}" for one in got)
        )
    table = formatting.md_table(
        [
            "File",
            "Dump",
            "Finished cache",
            "Of the dump",
            "Windows spilled",
            "Saves",
            "Written by saves",
            "Written in all",
            "Over the cache",
        ],
        rows,
    )
    walls = session.get(FIGURE, QUERY)
    return (
        table
        + f"\n\nEach file is `control`'s rows dealt in order into {inputs.SPLIT_TABLES} tables, the first "
        "holding half of them, compressed as `pg_dump --compress` writes it: a parse saves as a block "
        f"closes, and `control` holds one. Every parse states `--jobs {shapes.SWEEP_JOBS}` and "
        f"`{shapes.GATHER_STATISTICS}`, in {prose.container(session)}. The bytes are its `write` calls' "
        f"by `strace`, untimed, the middle of {TRACES} parses, and their range where they differ: a save "
        "falls due by the clock, so what the saves copy moves.\n\n"
        f"A repeat query over the zstd file's cache: {formatting.fmt_median_spread(walls)}, "
        f"`pgdt query` asking for {len(shapes.REPEAT_IDS)} rows of the first table by `id`, 50,000 rows "
        f"apart, its statistics skipping {int(report['skipped_groups']):,} of "
        f"{int(report['groups']):,} row groups. One such parse wrote the cache in the same container, "
        "outside the timer.\n\n"
        "Per-trace readings (bytes: the cache / windows spilled / written by saves / saves):\n"
        + "\n".join(traces)
        + "\n\n"
        + prose._per_rep(FIGURE, session, [QUERY])
    )
