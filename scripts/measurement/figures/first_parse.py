"""`first-parse-readers`: a default first parse's wall clock by worker count, over each compressed
stream of one table's rows, each custom archive beside its plain twin and the plain dump beside
them all."""

from __future__ import annotations

from typing import Mapping
from typing import Sequence
from typing import TYPE_CHECKING

from measurement import formatting
from measurement import inputs
from measurement import memory_model
from measurement import runspec
from measurement import shapes
from measurement.figures import gzip_first_pass
from measurement.figures import prose

if TYPE_CHECKING:
    from measurement.timing import Session


FIGURE = "first-parse-readers"

#: The regime every leg is read in: warm, its workers the axis.
REGIME = "warm-parallel"

#: The plain dump, whose blocks are read with nothing to decode ahead of them.
PLAIN = "control"

#: Each file read and what the tables call it, in their row order. Every one
#: holds `control`'s rows, and every one but the plain dump holds them in one
#: compressed stream, an archive's being its one table's entry.
FILES: tuple[tuple[str, str], ...] = (
    ("control_gz", "gzip dump"),
    ("control_fc_gz", "gzip archive"),
    ("control_zst", "zstd dump"),
    ("control_fc_zst", "zstd archive"),
    ("control_lz4", "lz4 dump"),
    (PLAIN, "plain dump"),
)

#: Which counts each file's are read against, as `(count, against)`: what more
#: readers buy over one, at the baseline and past it, and what the guard loses
#: to the baseline.
COUNT_PAIRS: tuple[tuple[int, int], ...] = (
    *((jobs, shapes.FIRST_PARSE_JOBS[0]) for jobs in shapes.FIRST_PARSE_JOBS[1:]),
    (shapes.FIRST_PARSE_JOBS[-1], shapes.FIRST_PARSE_JOBS[1]),
)

#: Reps a leg, every leg of a sweep run in each and paired by rep:
#: `archive-entries`' count, since at three `gzpass_beats` lets one pair at most be
#: lost.
REPS = 5


def leg(name: str, jobs: int) -> runspec.RunSpec:
    """The first parse of `name` at `jobs` workers."""
    return runspec.RunSpec("pgdt", name, f"{shapes.FIRST_PARSE_FAMILY}{jobs}", REGIME, f"{dict(FILES)[name]}, {jobs}j")


def first_parse_specs() -> list[runspec.RunSpec]:
    """Every leg, file by file, each at every count."""
    return [leg(name, jobs) for name, _ in FILES for jobs in shapes.FIRST_PARSE_JOBS]


def leg_problems(specs: Sequence[runspec.RunSpec], reported: Mapping[str, Mapping[str, str]]) -> list[str]:
    """Why the legs did not run what their rows name, one line each: a parse
    that resolved another count than its row's, a compressed file's that
    opened no first pass, or the plain dump's that opened one.

    **The count is read off the CLI's line** (`parsing.parse_cli_resolution`),
    an archive's first parse starting no scan. How many of those workers read
    the block is what the figure's wall clock says, so a leader that ran fewer
    is no fault here."""
    problems = []
    for spec in specs:
        report = reported.get(spec.key(FIGURE), {})
        jobs = spec.command.removeprefix(shapes.FIRST_PARSE_FAMILY)
        if report.get("cli_resolved_jobs") != jobs:
            problems.append(
                f"{spec.label}: the run resolved {report.get('cli_resolved_jobs', 'no')} worker(s) "
                f"where the row states {jobs}"
            )
        opened = "first_pass_workers" in report
        if spec.input != PLAIN and not opened:
            problems.append(f"{spec.label}: the run opened no first pass")
        if spec.input == PLAIN and opened:
            problems.append(f"{spec.label}: a plain dump opened a first pass")
    return problems


def against(a: Sequence[float], b: Sequence[float]) -> str:
    """What a cell says of `a` read against `b`: `slower` or `faster` where one
    beats the other in all its pairs but one and by the margin
    (`gzip_first_pass.gzpass_beats`), else `level`, and `a`'s median over
    `b`'s."""
    ratio = f"{formatting.median(a) / formatting.median(b):.2f}×"
    if gzip_first_pass.gzpass_beats(b, a):
        return f"**slower**, {ratio}"
    return f"{'faster' if gzip_first_pass.gzpass_beats(a, b) else 'level'}, {ratio}"


def run_first_parse(session: Session) -> str:
    """Wall clock of `pgdt parse` over a dump no cache precedes, gathering
    statistics as a default parse does, at one worker, four, the physical
    count and every hardware thread: `control`'s gzip, zstd and lz4 dumps, its
    gzip and zstd custom archives, and the plain dump.

    **What it reads is what a first parse's added workers buy where one
    decode feeds them**, by paired reps. What would falsify each claim it is
    read for, written before any reading:

    - *more workers never cost a first parse*: a file `slower` at any count
      than at one, or at the widest than at four;
    - *an archive's table costs no more to parse than its plain dump's*: an
      archive `slower` than its twin at four workers. The wider cells are read
      and settle nothing, an entry's inflate being one thread's;
    - *a stream whose decode is no floor is shared*: a gzip or an lz4 dump
      not `faster` at four workers than at one.

    A claim the tree does not meet is a finding, printed and never a refusal.

    **What it does not read**: the plain dump beside a compressed file by
    paired reps, the two being staged apart; a run stating no `--jobs`; what
    any cell holds resident, which `gzip-resident` and `zstd-resident` read
    over the same parse; and an `--inserts` dump.

    **Every leg must resolve the count it states** and open a first pass where
    its file is compressed (`leg_problems`)."""
    specs = first_parse_specs()
    to_sweep = [s for s in specs if not session.has(FIGURE, s)]
    session.build_before_sweep(to_sweep)

    def check(legs: Sequence[runspec.RunSpec]) -> None:
        if problems := leg_problems(legs, session.reported):
            raise RuntimeError(f"{FIGURE} cannot read its legs: " + "; ".join(problems))

    session.sweep(FIGURE, to_sweep, session.cfg.reps(REPS), check)
    check(specs)

    plaintext = session.input_size(PLAIN, REGIME)

    def at(name: str, jobs: int) -> list[float]:
        return session.get(FIGURE, leg(name, jobs))

    def cell(values: Sequence[float]) -> str:
        return f"{formatting.fmt_median_spread(values)} · {formatting.fmt_rate(plaintext, formatting.median(values))}"

    counts = shapes.FIRST_PARSE_JOBS
    table = formatting.md_table(
        ["First parse", *(f"`--jobs {jobs}`" for jobs in counts)],
        [[label, *(cell(at(name, jobs)) for jobs in counts)] for name, label in FILES],
    )
    count_table = formatting.md_table(
        ["First parse", *(f"`{jobs}` against `{base}`" for jobs, base in COUNT_PAIRS)],
        [
            [label, *(against(at(name, jobs), at(name, base)) for jobs, base in COUNT_PAIRS)]
            for name, label in FILES
        ],
    )
    twin_table = formatting.md_table(
        ["Archive against its plain twin", *(f"`--jobs {jobs}`" for jobs in counts)],
        [
            [method, *(against(at(archive, jobs), at(twin, jobs)) for jobs in counts)]
            for method, archive, twin in inputs.ARCHIVE_TWINS
        ],
    )
    files = "\n".join(
        f"- {label}: `{name}`, {formatting._fmt_bytes(session.input_size(name, REGIME))}"
        for name, label in FILES
    )
    return (
        table
        + "\n\nEach cell is wall clock and the rate it implies per byte of `control`'s plaintext, "
        f"whose rows every file holds. Every leg is `pgdt parse {shapes.GATHER_STATISTICS}`, no cache "
        "preceding it, stating its `--jobs` and "
        f"`--memory {memory_model.stated_allowance(shapes.GZPASS_BUDGET)}`, which affords every row its "
        f"count, in {prose.container(session, 'which the stated allowance alone outgrows')}.\n\n"
        + files
        + "\n\n**Each count against another, paired by rep**: faster or **slower** where one leg beats "
        f"the other in all its pairs but {gzip_first_pass.GZPASS_SPARED} and by over "
        f"{gzip_first_pass.GZPASS_MARGIN:.0%}, else level, and the first's median over the second's:\n\n"
        + count_table
        + "\n\n**Each archive against the plain compressed dump of its rows**, by the same rule. The "
        "compressed files are staged together and read in one sweep; the plain dump is staged alone, "
        "so its rate stands beside theirs and is paired with none:\n\n"
        + twin_table
        + "\n\n"
        + prose._per_rep(FIGURE, session, specs)
    )
