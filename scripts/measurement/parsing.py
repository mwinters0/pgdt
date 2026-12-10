"""Reading what a timed run printed: bash's `time`, the resident-set wrapper, the instruction
counter, an instrument build's report, the probe's windows, the OOM killer's verdict, criterion's
estimates."""

from __future__ import annotations

import json
import re
from dataclasses import dataclass
from pathlib import Path


TIME_RE = re.compile(r"^real\s+(\d+)m([\d.]+)s\s*$", re.MULTILINE)

#: The CPU the timed command spent, beside its wall clock.
CPU_TIME_RE = re.compile(r"^(user|sys)\s+(\d+)m([\d.]+)s\s*$", re.MULTILINE)

#: What every in-container script is prefixed with, outside every command
#: shape as `OOM_ORACLE` is: bash's default report at six decimals rather than
#: three. **Bash 5.3 honours it and 5.2 clamps it to three**, so an image's
#: bash decides whether it reads to the microsecond or the millisecond; the
#: report's shape is the default's either way, which `TIME_RE` reads.
TIME_FORMAT = "TIMEFORMAT=$'\\nreal\\t%6lR\\nuser\\t%6lU\\nsys\\t%6lS'; "


def parse_bash_time(text: str) -> float:
    """Seconds off a `bash -c 'time ...'` report.

    bash writes `real\\t0m0.570s` to stderr. There is exactly one such line per
    timed command; more than one means two commands were timed and the caller
    built the wrong script."""
    matches = TIME_RE.findall(text)
    if not matches:
        raise ValueError(f"no `real` line in timed output:\n{text[-2000:]}")
    if len(matches) > 1:
        raise ValueError(f"{len(matches)} `real` lines in one timed run; the script times more than one command")
    minutes, seconds = matches[0]
    return int(minutes) * 60 + float(seconds)


def parse_bash_cpu(text: str) -> dict[str, float]:
    """The `user` and `sys` seconds beside a `real` line, keyed by name.

    Recorded per run rather than read: a CPU-bound reading's user time moves
    with the placement where its wall clock may not, which is what `M178`'s
    sittings want beside the drift."""
    return {name: int(m) * 60 + float(s) for name, m, s in CPU_TIME_RE.findall(text)}

#: What `peak-rss` prints, on stderr, beside bash's own `real` line.
MAXRSS_RE = re.compile(r"^maxrss_kib=(\d+)$", re.MULTILINE)


def parse_maxrss_kib(text: str) -> int:
    """The peak resident set of the timed process, in KiB.

    Exactly one line per wrapped command, for the same reason `parse_bash_time`
    insists on one `real` line: two would mean the script wrapped two."""
    matches = MAXRSS_RE.findall(text)
    if not matches:
        raise ValueError(f"no `maxrss_kib` line in wrapped output:\n{text[-2000:]}")
    if len(matches) > 1:
        raise ValueError(
            f"{len(matches)} `maxrss_kib` lines in one run; the script wraps more than one command"
        )
    return int(matches[0])

#: What the harness appends to every in-container script, after the timed
#: command and outside every timer, so a run can be asked whether the kernel
#: killed it.
#:
#: **The exit code cannot answer this.** `peak-rss` exits `128 + n` for a
#: death by signal `n` and names it, but a `SIGKILL` does not say who sent it,
#: so a leg the OOM reaper killed reads as one anything else killed; and
#: `nerdctl inspect` cannot answer it either, because `--rm` has destroyed the
#: container by the time there is anything to ask. The container's own
#: `memory.events` counter can, and it is read inside the container while it
#: still exists.
#:
#: **It is not part of any command shape.** `_script` builds what is measured;
#: this is the harness asking the container what happened afterwards, which is
#: why it is appended here rather than written into thirty branches — and why a
#: figure's recorded shape is unchanged by it. Nothing it does is timed: the
#: `time` builtin and `peak-rss` both closed before `$__st` is read.
OOM_ORACLE = "; __st=$?; cat /sys/fs/cgroup/memory.events >&2 || true; exit $__st"

#: The `oom_kill` line of a cgroup v2 `memory.events`.
OOM_KILL_RE = re.compile(r"^oom_kill (\d+)$", re.MULTILINE)


def parse_oom_kills(text: str) -> int | None:
    """How many processes the kernel OOM-killed in this run's cgroup, or `None`
    where the counter was not readable.

    `None` and `0` are different answers and the caller must keep them apart: a
    missing counter means the harness **cannot tell** what killed the run, which
    is the state the whole oracle exists to leave behind, so it can never be
    read as "not killed"."""
    matches = OOM_KILL_RE.findall(text)
    if not matches:
        return None
    return max(int(m) for m in matches)

#: The line an untimed builder ahead of a timed run writes to stderr once it
#: has succeeded (`shapes.builder`), the boundary `timed_stderr` cuts at.
BUILDER_DONE = "pgdt-measure-builder-done"

#: The command writing it, which a script running a builder carries.
BUILDER_DONE_ECHO = f"echo {BUILDER_DONE} >&2"

_BUILDER_DONE_RE = re.compile(rf"^{re.escape(BUILDER_DONE)}\n", re.MULTILINE)


def timed_stderr(script: str, text: str) -> str:
    """What `script`'s timed run and the harness after it wrote to stderr: `text`
    after its last `BUILDER_DONE` line, whole where the script runs no builder,
    and nothing where it runs one that never finished.

    **Every reading off stderr but the OOM oracle's is taken from this**, since a builder prints the
    status lines a timed run does (`scan started`, a probe's windows), and a
    run printing none of its own would otherwise record the builder's. A
    builder that failed left no timed run, so nothing of the text is one's. A
    sitting taken before the marker recorded its builders' `resolved_jobs` and
    `resolved_budget` on every leg running one."""
    if BUILDER_DONE_ECHO not in script:
        return text
    marks = list(_BUILDER_DONE_RE.finditer(text))
    return text[marks[-1].end():] if marks else ""

#: A `key=value` line an instrument writes where the harness can read it: the
#: decode example, on stdout, which has no other output; a shell's read-back
#: after the timer (`shapes.DFCLI_ANSWER`, `shapes.TARGET_PARTITIONS_ANSWER`);
#: and `pgdt --features introspect`, into the
#: file `INSTRUMENT_OUT_VAR` names, a channel of its own.
REPORTED_RE = re.compile(r"^([a-z_]+)=(\S+)$")

#: The environment variable naming the file `crates/pgdt/src/introspect.rs` writes its
#: report to. **Unset means no report at all**, so a default build and an
#: unmeasured run of the instrument build behave identically.
#:
#: Shared in fact rather than in type: the two constants live in two languages
#: and `figures/test_reserve.py` holds them to each other. An environment variable
#: rather than a flag, so the instrumented leg's argv is the argv a figure
#: times — see `RunSpec.instrument`.
INSTRUMENT_OUT_VAR = "PGDT_INTROSPECT_OUT"

#: Where the report is mounted inside the container, and the directory under a
#: sitting's own output that is bind-mounted there. One report per rep lands
#: here and stays, beside `raw.json`: `live_peak_bytes`, the `mimalloc_*` and
#: the `mallinfo_*` fields are per-rep readings, and mimalloc's JSON and the
#: `malloc_info` XML under them are the detail no summary carries.
INSTRUMENT_MOUNT = "/introspect"

INSTRUMENT_DIR = "instrument"


def parse_reported(text: str) -> dict[str, str]:
    """The `key=value` lines a timed binary printed about its own run.

    A binary that reports what it did — how many bytes it decoded, how many
    workers its plan admitted, how many bytes it was holding — closes a gap a
    file size cannot: the harness would otherwise have to compute the plaintext
    volume behind a compressed input by a second mechanism, and the day the two
    disagreed the table would publish a rate over the wrong denominator.

    Lines that are not `key=value` are ignored rather than refused, so a binary
    is free to write whatever else it likes — which is what lets the
    introspection build carry mimalloc's JSON, `malloc_info`'s XML and its own
    scope note in the same file.

    The text is a stream's for the decode example and a **file's** for the
    introspection build (`INSTRUMENT_OUT_VAR`). The parse is the same either
    way; what the file buys is a channel with one writer, where stderr already
    carries `peak-rss`'s own per-rep `maxrss_kib=<n>` by this same grammar.
    """
    out: dict[str, str] = {}
    for line in text.splitlines():
        match = REPORTED_RE.match(line.strip())
        if match:
            out[match.group(1)] = match.group(2)
    return out


#: The lines `pgdt-xz-seek-harness`'s `bench` closes its stderr with, each
#: `<key>: <value>`, which a figure holds a leg to: what the build ran — its
#: backend, check implementation and decoder lifetime (D271) — and how much it
#: delivered of how much the file holds, and whether `perf`'s window scoped it.
BENCH_REPORT_RE = re.compile(
    r"^(shape|backend|checks|decoder|uncompressed|bytes|gated): (\S+)$", re.MULTILINE
)


def parse_bench_report(text: str) -> dict[str, str]:
    """The `bench` binary's report (`BENCH_REPORT_RE`), out of its stderr.

    Its own grammar rather than `parse_reported`'s, the binary being the
    general-purpose crate's and its report written for a reader. Only these
    keys are read, so nothing else a run writes there is mistaken for one, and
    the session reads it off an `xzseek:` leg's stderr alone."""
    return dict(BENCH_REPORT_RE.findall(text))

#: The worker count and byte budget a scan says it is running under, off its own
#: `scan started` line.
#:
#: **The library's line, not the CLI's provenance one.** Both carry the pair;
#: this one states it bare — `jobs=3 memory_bytes=204537856` — where the CLI's
#: wraps each number in the words that say where it came from, and what a
#: resident reading needs is the arrangement rather than its provenance. Both
#: `scan started` lines of a run print the same pair, so the first match stands.
SCAN_RESOLVED_RE = re.compile(r"\bscan started\b[^\n]*?\bjobs=(\d+) memory_bytes=(\d+)\b")


def parse_resolution(text: str) -> dict[str, str]:
    """What a run resolved for itself, read back off its own log.

    `{}` where the run printed no such line, which is every shape that is not a
    scan. **It is read for every shape rather than for the flagless family
    alone**: the pair is free to read, and a stated shape whose resolved pair is
    not the pair it stated is exactly the apparatus failure the worker-count
    reconciliation cannot see — `--jobs 24` inside a budget affording three
    readers is a row labelled 24 that ran three.

    It is the flagless legs that *need* it. Under discovery the count is
    `Discovered::resolve`'s answer to the allocation, so the reader count a
    resident set belongs to exists nowhere else — the harness cannot compute it
    without reimplementing the rule, which is the second authority
    `QUERY_SUBSTREAM_CAP` refuses by name.
    """
    match = SCAN_RESOLVED_RE.search(text)
    if not match:
        return {}
    return {"resolved_jobs": match.group(1), "resolved_budget": match.group(2)}

#: The worker count and byte budget the CLI says it resolved, off its own
#: `resolved the arrangement` line (`pgdt`'s `parallel.rs`, `announce`): each
#: number followed by the words naming where it came from. The one statement
#: of a run's arrangement a `parse` over a complete cache makes, its strict
#: check re-reading blocks with no `scan started` (`SCAN_RESOLVED_RE`).
CLI_RESOLVED_RE = re.compile(
    r"\bresolved the arrangement\b[^\n]*?\bjobs=(\d+)\b[^\n]*?\bmemory_bytes=(\d+)\b"
)


def parse_cli_resolution(text: str) -> dict[str, str]:
    """What the CLI resolved for a run, read back off its own log:
    `cli_resolved_jobs` and `cli_resolved_budget`, `{}` where it said no such
    line. Its own keys rather than `parse_resolution`'s, which a figure
    reading a scan holds to the library's line: a strict parse over a
    complete cache states its arrangement here alone, where `scan started`'s
    silence is what `parse_resolution` reports (`backfill-reread`)."""
    match = CLI_RESOLVED_RE.search(text)
    if not match:
        return {}
    return {"cli_resolved_jobs": match.group(1), "cli_resolved_budget": match.group(2)}

#: The interior split's shortfall, off its `scan arrangement` line
#: (`pgdt_mapping`'s `interior.rs`, `report_arrangement`): the readers the
#: leader runs and the count asked for, printed once a pass and only where
#: the two differ. A pass probing a ceiling says `ceiling=` in `jobs=`'s
#: place, short or not, which `parse_probe_status` reads instead.
SCAN_ARRANGEMENT_RE = re.compile(r"\bscan arrangement jobs=(\d+) asked=(\d+)\b")


def parse_arrangement(text: str) -> dict[str, str]:
    """The readers a pass's leader ran where it ran fewer than asked, read
    back off its own log.

    `{}` where the run printed no such line: **every reader asked for was
    dispatched, or no region was cut** — the line's silence is
    `Shortfall`'s. So a table reading it states a count it computed and holds
    the run to it, rather than reading a count off silence."""
    match = SCAN_ARRANGEMENT_RE.search(text)
    if not match:
        return {}
    return {"arranged_jobs": match.group(1), "arranged_asked": match.group(2)}

#: A probed pass's ceiling, off its `scan arrangement` line, said at the first
#: region it arranges, short or not (`pgdt_mapping`'s `interior.rs`,
#: `report_arrangement`).
SCAN_CEILING_RE = re.compile(r"\bscan arrangement ceiling=(\d+)\b")

#: A pass's closing status (`pgdt_mapping`'s `forward.rs`, `scan_complete`),
#: whose fields name the width each probed shape settled at.
SCAN_COMPLETE_RE = re.compile(r"\bscan complete\b([^\n]*)")

#: Each width `scan complete` may say, and the shape it is a `COPY` block's
#: or an `INSERT` run's (`Width::settled`).
SETTLED_WIDTH_RE = re.compile(r"\b(copy_width|insert_width)=(\d+)\b")


def parse_probe_status(text: str) -> dict[str, int]:
    """What a probed pass said it chose: its `ceiling`, and the width each
    shape it probed a window of settled at, `copy_width` and `insert_width`,
    off the last `scan complete` line.

    `{}` where the run said none of them — a pass at a stated count, or one
    whose source recommends a count rather than a ceiling (a compressed
    one's). **A rep's widths are readings, not a fact alike across reps**,
    the climb steering on what it measures, so the session keeps this per rep
    (`Session.statuses`)."""
    out: dict[str, int] = {}
    if match := SCAN_CEILING_RE.search(text):
        out["ceiling"] = int(match.group(1))
    complete = SCAN_COMPLETE_RE.findall(text)
    if complete:
        out.update((name, int(width)) for name, width in SETTLED_WIDTH_RE.findall(complete[-1]))
    return out

#: A gzip first pass's started line (`first_pass.rs`, `announce`), and the
#: worker count it names where its inflate runs ahead. A serial pass names
#: none, saying `reading serially` instead.
FIRST_PASS_STARTED_RE = re.compile(r"\bfirst pass started\b([^\n]*)")

FIRST_PASS_WORKERS_RE = re.compile(r"\bworkers=(\d+)\b")

#: The checkpoint a resumed first pass's started line names, which a fresh
#: pass's does not.
FIRST_PASS_CHECKPOINT_RE = re.compile(r"\bresuming from a saved checkpoint\b.*?\bcheckpoint=(\d+)\b")


def parse_first_pass(text: str) -> dict[str, str]:
    """How many workers a gzip first pass inflated on — the frontier and the
    tasks run ahead of it — read off its own started line: `workers=` where it
    names one, one where it reads serially; and, where the pass resumed, the
    checkpoint it resumed from, `first_pass_checkpoint`.

    `{}` where the run opened no first pass, which is every source but a gzip
    file no complete index covers. **The resolved count is not this number**:
    `scan started` states what the arrangement afforded, and a pass runs no
    more tasks ahead than its file has chunks past the first, so a leg whose
    two disagree held fewer workers than it was billed for, and its table says
    so rather than reading the bill as what ran."""
    match = FIRST_PASS_STARTED_RE.search(text)
    if not match:
        return {}
    workers = FIRST_PASS_WORKERS_RE.search(match.group(1))
    resumed = FIRST_PASS_CHECKPOINT_RE.search(match.group(1))
    return {
        "first_pass_workers": workers.group(1) if workers else "1",
        **({"first_pass_checkpoint": resumed.group(1)} if resumed else {}),
    }

#: A back-fill's closing lines (`pgdt_mapping`'s `backfill.rs`,
#: `backfill_statistics`): the blocks a strict parse checked that no strict
#: parse had, and the blocks it re-read for statistics they lacked.
CHECKED_BLOCKS_RE = re.compile(r"\bcheck of blocks no strict parse checked complete blocks=(\d+)\b")

REGATHERED_BLOCKS_RE = re.compile(r"\bstatistics back-fill complete blocks=(\d+)\b")


def parse_backfill(text: str) -> dict[str, str]:
    """How many blocks a parse's back-fill checked and re-gathered, off its
    own closing lines: `checked_blocks` and `regathered_blocks`, each absent
    where the run said no such line, having found no block to check or none
    lacking statistics. **The process's own count**, so a leg timed as a check
    that checked nothing, or that gathered as well, is refused rather than
    tabled (`backfill_problems`)."""
    out: dict[str, str] = {}
    if match := CHECKED_BLOCKS_RE.search(text):
        out["checked_blocks"] = match.group(1)
    if match := REGATHERED_BLOCKS_RE.search(text):
        out["regathered_blocks"] = match.group(1)
    return out

#: What `pgdt query` says on stderr about the rows it did not read, and how many
#: it returned: the pruning note (`PlanNoteKind::StatisticsPruned`), the early
#: stop's note, and the closing count.
PRUNING_NOTE_RE = re.compile(
    r"^note: row-group statistics rule out (\d+) of (\d+) group\(s\), so (\d+) of the "
    r"(\d+) byte\(s\) of rows",
    re.MULTILINE,
)

STOP_NOTE_RE = re.compile(
    r"^note: reading stopped early in (\d+) block\(s\) .*? a further (\d+) byte\(s\)",
    re.MULTILINE,
)

ROWS_RETURNED_RE = re.compile(r"^(\d+) row\(s\)$", re.MULTILINE)

#: What the CLI says in place of a count when no row passed.
NO_ROWS_RE = re.compile(r"^no rows found for ", re.MULTILINE)


def parse_query_notes(text: str) -> dict[str, str]:
    """What a `pgdt query` reported of its own reading: the groups and bytes
    its statistics skipped, the bytes an early stop left unread, and the rows
    it returned. `{}` for a run that printed none of them.

    **The process's own count, read beside the timing** — which is what makes
    a pruned leg that silently skipped nothing a refusal rather than a table
    saying pruning buys nothing (`run_statistics_pruning`)."""
    out: dict[str, str] = {}
    if match := PRUNING_NOTE_RE.search(text):
        keys = ("skipped_groups", "groups", "skipped_bytes", "bytes")
        out.update(zip(keys, match.groups()))
    if match := STOP_NOTE_RE.search(text):
        out["stopped_blocks"], out["unread_bytes"] = match.groups()
    if match := ROWS_RETURNED_RE.search(text):
        out["rows_returned"] = match.group(1)
    elif NO_ROWS_RE.search(text):
        out["rows_returned"] = "0"
    return out

#: The environment a probed leg runs under (`RunSpec.env`): `PGDT_LOG` raising
#: the probe's target to `debug` and nothing else, so the run says one `scan
#: window` line a window its interior split dispatched
#: (`docs/design/decisions.md`, "D200").
PROBE_ENV = "PGDT_LOG=pgdt::probe=debug"

#: One window's event (`pgdt_mapping`'s `interior/width.rs`, `Probe::window`),
#: its fields read off what follows the message, past any span prefix.
PROBE_WINDOW_RE = re.compile(r"^.*\bDEBUG\b.*?\bscan window\b(.*)$", re.MULTILINE)

PROBE_FIELD_RE = re.compile(r'\b([a-z]+)=("[^"]*"|\S+)')

#: Each field a window's event carries, and how its value reads.
PROBE_FIELDS = {
    "shape": str,
    "width": int,
    "pieces": int,
    "bytes": int,
    "nanos": int,
    "closes": lambda v: {"true": True, "false": False}[v],
}


def parse_windows(text: str) -> list[dict]:
    """Every window the probe measured, in the order the run said them: its
    `shape`, `width`, `pieces`, `bytes`, `nanos` and `closes`.

    `[]` where the run said none — a serial pass, or a leg not run under
    `PROBE_ENV`. **A line missing a field is refused**, not skipped: the event
    changed shape, and a table reading the rest would describe fewer windows
    than the run measured."""
    windows = []
    for match in PROBE_WINDOW_RE.finditer(text):
        fields = {k: v.strip('"') for k, v in PROBE_FIELD_RE.findall(match.group(1))}
        missing = [name for name in PROBE_FIELDS if name not in fields]
        if missing:
            raise ValueError(f"a `scan window` line lacks {missing}: {match.group(0)!r}")
        windows.append({name: read(fields[name]) for name, read in PROBE_FIELDS.items()})
    return windows

#: Where `peak-rss` is mounted in every container: the resident-set
#: instrument, a workspace crate (`crates/peak-rss/src/main.rs` says what it reads and
#: why), built static by `ensure_peak_rss_binary` so it needs nothing of the
#: image. A shape that reads a resident set runs its command under it, with
#: anything the command's environment needs assigned in front of it.
PEAK_RSS = "/peak-rss"

#: Where `count-instructions` is mounted in a counted figure's container: the
#: instruction counter (`crates/count-instructions/src/main.rs`), built static
#: as `peak-rss` is, by `ensure_count_instructions_binary`. A figure declaring
#: `Figure.counts_instructions` runs every `pgdt` leg's timed command under it
#: (`counted_script`), so its count and its wall clock are one run's.
COUNT_INSTRUCTIONS = "/count-instructions"

#: The capabilities a counted leg's container is given: the runtime's default
#: seccomp profile refuses `perf_event_open` without `CAP_PERFMON`, and nothing
#: else. Only a counted figure's containers carry it, and it moves nothing a
#: `pgdt` run does.
COUNT_INSTRUCTIONS_CAPS: tuple[str, ...] = ("PERFMON",)

#: What `count-instructions` prints on stderr: the count, or in its place the
#: times of a count the kernel multiplexed, which is refused rather than scaled.
INSTRUCTIONS_RE = re.compile(r"^instructions_u=(\d+)$", re.MULTILINE)

MULTIPLEXED_RE = re.compile(r"^instructions_multiplexed=(\d+)/(\d+)$", re.MULTILINE)


def parse_instructions(text: str) -> int:
    """The user-space instructions the counted command retired.

    Exactly one count, for `parse_maxrss_kib`'s reason. A multiplexed count
    is refused: scaling it by the time it ran would publish an estimate under
    the name of a count, and the attribution it is read for compares counts
    within their own spread."""
    if multiplexed := MULTIPLEXED_RE.findall(text):
        running, enabled = multiplexed[0]
        raise ValueError(
            f"the instruction counter was multiplexed, running {running} ns of {enabled} ns: "
            "another user of the machine's counters shares them, and a scaled count is no count"
        )
    matches = INSTRUCTIONS_RE.findall(text)
    if not matches:
        raise ValueError(f"no `instructions_u` line in counted output:\n{text[-2000:]}")
    if len(matches) > 1:
        raise ValueError(
            f"{len(matches)} `instructions_u` lines in one run; the script counts more than one command"
        )
    return int(matches[0])

#: The timed `/pgdt` of a shape, behind the `time` builtin and any environment
#: assigned in front of it, which is where `counted_script` puts the counter.
_TIMED_PGDT_RE = re.compile(r"(?:^|(?<= ))time ((?:[A-Z_]+=\S+ )*)/pgdt ")


def counted_script(script: str) -> str:
    """A shape's script with its timed `/pgdt` run under `COUNT_INSTRUCTIONS`.

    Inside the timer and after any environment assigned in front of the
    program, which the counter's child inherits; an untimed builder ahead of
    it is not counted. A shape whose timed command is not one `/pgdt` is
    refused rather than counted around something else."""
    counted, n = _TIMED_PGDT_RE.subn(rf"time \1{COUNT_INSTRUCTIONS} /pgdt ", script)
    if n != 1:
        raise ValueError(f"{n} timed `/pgdt` commands in a counted shape:\n{script}")
    return counted


def criterion_median_ns(criterion_root: Path, full_id: str) -> float:
    """The median point estimate, in nanoseconds, out of criterion's own JSON.

    Read from estimates.json rather than scraped off the console: the console
    rounds, and a rounded ratio is how a table acquires a number nobody can
    reproduce. `benchmark.json` carries the `full_id`, so the mangled directory
    name (criterion replaces `/` with `_`) never has to be guessed."""
    for bench in sorted(criterion_root.glob("*/new/benchmark.json")):
        meta = json.loads(bench.read_text())
        if meta.get("full_id") == full_id:
            est = json.loads((bench.parent / "estimates.json").read_text())
            return float(est["median"]["point_estimate"])
    raise FileNotFoundError(f"no criterion benchmark {full_id!r} under {criterion_root}")


@dataclass(frozen=True)
class Estimate:
    """A criterion median and its bootstrapped 95% confidence interval, in
    nanoseconds."""

    median: float
    lower: float
    upper: float

    @property
    def half_width(self) -> float:
        return (self.upper - self.lower) / 2


def criterion_estimate(criterion_root: Path, full_id: str) -> Estimate:
    """`criterion_median_ns`'s median with the interval criterion states
    beside it, out of the same `estimates.json`."""
    for bench in sorted(criterion_root.glob("*/new/benchmark.json")):
        meta = json.loads(bench.read_text())
        if meta.get("full_id") == full_id:
            median = json.loads((bench.parent / "estimates.json").read_text())["median"]
            interval = median["confidence_interval"]
            return Estimate(
                float(median["point_estimate"]),
                float(interval["lower_bound"]),
                float(interval["upper_bound"]),
            )
    raise FileNotFoundError(f"no criterion benchmark {full_id!r} under {criterion_root}")
