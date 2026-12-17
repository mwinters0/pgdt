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
#: parse makes, and what they write, can differ run to run.
TRACES = 3

#: The repeat query, over the zstd file, whose cache is the one nearly all
#: windows.
QUERY = runspec.RunSpec("pgdt", "split_zst", shapes.REPEAT_QUERY, "warm", "repeat query, zstd")

#: Where the traced parse writes its cache, and its directory: the container's
#: own layer, as the query's builder does (`shapes.CACHE_PARSE`). Not tmpfs,
#: whose pages are the container's memory.
CACHE = "/tmp/x.pgdt"

CACHE_DIR = "/tmp/"

#: The journal, which each save appends to beside the cache until the parse
#: finishes.
HEAD = f"{CACHE}.head"

#: How long the cache's file's header is
#: (`crates/pgdt-dump/src/cache/file/layout.rs`, `HEADER_LEN`), where the
#: windows begin.
HEADER_LEN = 21

#: The calls a file is written by, what a save asks of the journal's path
#: before it appends, once each (`CacheStore::journal`), and what cuts the
#: cache's file at its windows' end before its map is written there. The last
#: three name their destination second and no save makes one today, so one that
#: moved any byte is refused rather than misread.
WRITES = ("write", "writev", "pwrite64", "pwritev", "pwritev2")
ASKS = ("statx",)
CUTS = ("ftruncate",)
COPIES = ("copy_file_range", "sendfile", "splice")

#: The file the traced parse's container leaves the cache's size in, beside
#: each thread's trace.
SIZE_FILE = "cache-size"

#: One write under `strace -y`: its call, the path of the file written, a mark
#: where that file has no name left, and what it wrote. A failed call answers
#: `-1` and wrote nothing, so it matches none. `strace` pads a short call to a
#: column before its answer.
_WRITE = re.compile(rf"^({'|'.join(WRITES)})\(\d+<(.*?)>(\(deleted\))?, .*\)\s+= (\d+)$")
_ASK = re.compile(rf"^(?:{'|'.join(ASKS)})\(AT_FDCWD(?:<[^>]*>)?, \"([^\"]+)\", .*\)\s+= 0$")
_CUT = re.compile(rf"^(?:{'|'.join(CUTS)})\(\d+<(.*?)>, (\d+)\)\s+= 0$")
_COPY = re.compile(rf"^(?:{'|'.join(COPIES)})\(.*\)\s+= [1-9]\d*$")


@dataclass(frozen=True)
class CacheWrites:
    """What one parse wrote to make its cache."""

    #: The finished cache's size.
    size: int
    #: The bytes of it that are windows.
    windows: int
    #: Bytes written to the cache's own file: each window as its first pass
    #: placed it, and the map once.
    kept: int
    #: Bytes written beside it, to the journal.
    beside: int
    #: How many saves wrote them, the last, inside the cache, not one.
    saves: int

    @property
    def written(self) -> int:
        return self.kept + self.beside


def parse_trace(text: str, size: int) -> CacheWrites:
    """The writes of one traced parse that left a cache of `size` bytes, each
    thread's trace after another (`strace -ff`, so no call is split across two
    lines).

    **Refused where the trace does not account for the cache**: a byte written
    in its directory to a file that is neither the cache nor its journal, a window
    kept in a file with no name, a call this reads no destination of, a journal
    written by no save this counts, or a cache
    whose file took another count than it holds and one byte, the mark in its
    header of where its map is. Each would publish a sum some write is
    missing from, or a cache some byte of which was written twice."""
    by_path: dict[str, int] = {}
    cuts, saves = [], 0
    for line in text.splitlines():
        if match := _WRITE.match(line):
            _, path, unnamed, count = match.groups()
            if not path.startswith(CACHE_DIR):
                continue
            if unnamed:
                raise RuntimeError(f"the traced parse kept a window outside its cache: {line}")
            by_path[path] = by_path.get(path, 0) + int(count)
        elif match := _ASK.match(line):
            saves += match.group(1) == HEAD
        elif match := _CUT.match(line):
            if match.group(1) == CACHE:
                cuts.append(int(match.group(2)))
        elif _COPY.match(line):
            raise RuntimeError(f"the trace holds a copy whose bytes this does not count: {line}")
    kept, beside = by_path.pop(CACHE, 0), by_path.pop(HEAD, 0)
    if by_path:
        raise RuntimeError(f"the traced parse wrote files that are no cache's: {', '.join(sorted(by_path))}")
    if not kept or not cuts:
        raise RuntimeError("the traced parse finished no cache")
    if not saves:
        raise RuntimeError("the traced parse's saves are asked for by no call this reads")
    if kept != size + 1:
        raise RuntimeError(
            f"the cache holds {size} bytes and its file took {kept}: some byte of it was written "
            "twice, or by no write this reads"
        )
    # Cut to nothing as it was begun, and at its windows' end for its map.
    return CacheWrites(size, max(cuts) - HEADER_LEN, kept, beside, saves)


def trace_argv(cfg: Config, binary: Path, dump: Path, out: Path) -> list[str]:
    """The traced parse: the query's builder (`shapes.CACHE_PARSE`) over
    `dump` by `binary`, in a container of the register's, leaving in `out` one
    trace file a thread and the cache's size (`SIZE_FILE`). **Files and not
    the container's stdout**, which `nerdctl` cuts short where it is long.
    The stderr is the container's, so a failure says why."""
    parse = shapes.CACHE_PARSE.replace("/pgdt ", f"{shlex.quote(str(binary))} ", 1).replace(
        "--source /dump.sql", f"--source {shlex.quote(str(dump))}", 1
    )
    calls = ",".join((*WRITES, *ASKS, *CUTS, *COPIES))
    script = (
        f"set -e; strace -ff -y -s 0 -e trace={calls} -o {shlex.quote(str(out))}/t {parse} >/dev/null; "
        f"stat -c %s {CACHE} >{shlex.quote(str(out))}/{SIZE_FILE}"
    )
    return contained.argv(["bash", "-c", script], cfg.memory, container=cfg.container_argv())


def trace_writes(cfg: Config, binary: Path, dump: Path, log: Callable[[str], None]) -> dict[str, str]:
    """One parse's writes, as `Session.recorded` keeps them. Traced, so never
    timed."""
    if cfg.dry_run:
        return {
            "size": "300000000",
            "windows": "290000000",
            "kept": "300000001",
            "beside": "50000000",
            "saves": "6",
        }
    with tempfile.TemporaryDirectory(dir=cfg.warm_dir) as tmp:
        out = Path(tmp)
        proc = subprocess.run(
            trace_argv(cfg, binary, dump, out), text=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE
        )
        if proc.returncode != 0:
            raise RuntimeError(f"the traced parse of {dump} failed:\n{proc.stderr[-2000:]}")
        text = "".join(path.read_text() for path in sorted(out.glob("t.*")))
        got = parse_trace(text, int((out / SIZE_FILE).read_text()))
    log(
        f"  {dump.name}: a {got.size}-byte cache, {got.windows} of it windows, "
        f"{got.beside} beside it by {got.saves} saves"
    )
    return {name: str(getattr(got, name)) for name in ("size", "windows", "kept", "beside", "saves")}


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
    to make it, the cache's own file and the journal its saves append to beside
    it apart, read off a trace; and the wall clock of a repeat query over the
    zstd file's cache, whose rows lie units apart."""
    session.sweep(FIGURE, [QUERY], session.cfg.reps(6))
    report = session.reported.get(QUERY.key(FIGURE), {})
    if problems := query_problems(report):
        raise RuntimeError(f"{FIGURE}'s repeat query: " + "; ".join(problems))

    rows, traces = [], []
    for name, label in inputs.SPLIT_INPUTS:
        dump, got = session.input_size(name, "warm"), writes(session, name)
        size = int(formatting.median([one.size for one in got]))
        windows = int(formatting.median([one.windows for one in got]))
        total = formatting.median([one.written for one in got])
        rows.append(
            [
                label,
                formatting._fmt_bytes(dump),
                formatting._fmt_bytes(size),
                f"{size / dump:.1%}",
                formatting._fmt_bytes(windows),
                _median_range([one.saves for one in got], str),
                _median_range([one.beside for one in got], formatting._fmt_bytes),
                _median_range([one.written for one in got], formatting._fmt_bytes),
                f"**{total / size:.1f}×**",
            ]
        )
        traces.append(
            f"- {label}: "
            + "; ".join(f"{one.size:,} / {one.windows:,} / {one.beside:,} / {one.saves}" for one in got)
        )
    table = formatting.md_table(
        [
            "File",
            "Dump",
            "Finished cache",
            "Of the dump",
            "Its windows",
            "Saves beside it",
            "Written by them",
            "Written in all",
            "Over the cache",
        ],
        rows,
    )
    walls = session.get(FIGURE, QUERY)
    return (
        table
        + f"\n\nEach file is `control`'s rows dealt in order into {inputs.SPLIT_TABLES} tables, the first "
        "holding half of them, compressed as `pg_dump --compress` writes it: a parse saves what it learned beside "
        f"the cache as a block closes, and its map inside it once finished, and `control` holds one block. Every parse states `--jobs {shapes.SWEEP_JOBS}` and "
        f"`{shapes.GATHER_STATISTICS}`, in {prose.container(session)}. The bytes are its `write` calls' "
        f"by `strace`, untimed, the middle of {TRACES} parses, and their range where they differ: a save "
        "falls due by the clock, so how many there are moves.\n\n"
        f"A repeat query over the zstd file's cache: {formatting.fmt_median_spread(walls)}, "
        f"`pgdt query` asking for {len(shapes.REPEAT_IDS)} rows of the first table by `id`, 50,000 rows "
        f"apart, its statistics skipping {int(report['skipped_groups']):,} of "
        f"{int(report['groups']):,} row groups. One such parse wrote the cache in the same container, "
        "outside the timer.\n\n"
        "Per-trace readings (bytes: the cache / its windows / written by saves beside it / those saves):\n"
        + "\n".join(traces)
        + "\n\n"
        + prose._per_rep(FIGURE, session, [QUERY])
    )
