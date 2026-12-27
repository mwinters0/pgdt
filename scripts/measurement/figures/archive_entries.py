"""`archive-entries`: a custom archive's first parse and repeat typed query, each beside the plain
compressed dump of the same rows, and what a query of many entries holds resident."""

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
from measurement.figures import parallel
from measurement.figures import prose

if TYPE_CHECKING:
    from measurement.timing import Session


FIGURE = "archive-entries"

#: The regime every leg is read in: each states four workers.
REGIME = "warm-parallel"

#: What each file is read by, in the table's row order, as `(binary, shape,
#: label)`: a parse of a dump no cache precedes, and a typed query over a
#: finished one.
READS: tuple[tuple[str, str, str], ...] = (
    ("pgdt", shapes.ARCHIVE_PARSE, "first parse"),
    ("dfcli", shapes.ARCHIVE_QUERY, "repeat typed query"),
)

#: The resident leg: `split`'s tables, an entry each, read by one query.
RESIDENT = runspec.RunSpec(
    "dfcli",
    inputs.ARCHIVE_SPLIT,
    shapes.ENTRIES_RSS,
    REGIME,
    f"{inputs.SPLIT_TABLES} entries, one query",
)

#: Reps a leg, archive and twin alternated within each and paired by rep. **Not
#: `gzip-first-pass`'s seven**: every phase of the archive arc takes this figure
#: on two builds within its sitting's cut (`docs/design/roadmap.md`, "The archive
#: arc").
REPS = 5


def _cell(name: str, read: tuple[str, str, str], what: str) -> runspec.RunSpec:
    binary, shape, label = read
    return runspec.RunSpec(binary, name, shape, REGIME, f"{what}, {label}")


def pairs() -> list[tuple[str, str, runspec.RunSpec, runspec.RunSpec]]:
    """Each row as `(method, what reads it, the archive's leg, its twin's)`."""
    return [
        (
            method,
            read[2],
            _cell(archive, read, f"{method} archive"),
            _cell(twin, read, f"{method} plain dump"),
        )
        for read in READS
        for method, archive, twin in inputs.ARCHIVE_TWINS
    ]


def archive_specs() -> list[runspec.RunSpec]:
    """Every leg, one sweep: each archive's beside its twin's, then the
    resident leg."""
    return [leg for _, _, archive, twin in pairs() for leg in (archive, twin)] + [RESIDENT]


def leg_problems(specs: Sequence[runspec.RunSpec], reported: Mapping[str, Mapping[str, str]]) -> list[str]:
    """Why the legs did not run what their rows name, one line each: queries
    that did not all return one answer, the resident leg's included, since
    every input holds `control`'s rows; or a parse that resolved another count
    than its shape states.

    **A parse's count is read off the CLI's line** (`parsing.parse_cli_resolution`):
    an archive's map is whole once its contents are read, so its parse starts
    no scan and prints no `scan started`."""
    reports = {spec: reported.get(spec.key(FIGURE), {}) for spec in specs}
    problems = parallel.parallel_answer_problems(
        {spec.label: report for spec, report in reports.items() if spec.binary == "dfcli"}
    )
    for spec, report in reports.items():
        if spec.binary == "pgdt" and report.get("cli_resolved_jobs") != str(shapes.ARCHIVE_JOBS):
            problems.append(
                f"{spec.label}: the run resolved {report.get('cli_resolved_jobs', 'no')} worker(s) "
                f"where the shape states {shapes.ARCHIVE_JOBS}"
            )
    return problems


def beside_twin(archive: Sequence[float], twin: Sequence[float]) -> str:
    """What a row says of an archive beside its twin: `slower` or `faster`
    where one beats the other in all its pairs but one and by the margin
    (`gzip_first_pass.gzpass_beats`), else `level`."""
    if gzip_first_pass.gzpass_beats(twin, archive):
        return "**slower**"
    return "faster" if gzip_first_pass.gzpass_beats(archive, twin) else "level"


def resident_verdict(held_kib: Sequence[float], allowance: int) -> str:
    """Whether the resident leg's worst rep stayed inside the allowance the
    query stated, in a sentence, and by how much."""
    held = max(held_kib) * 1024
    room = formatting._fmt_budget_bytes(abs(allowance - held))
    if held > allowance:
        return f"**It held {room} past the allowance it stated.**"
    return f"It stayed inside the allowance it stated, by {room}."


def run_archive_entries(session: Session) -> str:
    """Wall clock of a custom archive's first parse and of a repeat typed
    query over it, by gzip and by zstd, each beside the plain compressed dump
    of the same rows, at four workers on tmpfs; and the peak resident set of
    one query reading every entry of an archive of many.

    **What would falsify each claim it is read for**, written before any reading:

    - a repeat query row reading `slower`: an indexed entry costs more than the
      plain dump of its rows;
    - a first parse whose archive is slower than the sitting's baseline build's
      reads it: the entry's index costs the parse that writes it. **Read
      across builds, not across the row**, whose twin is another file;
    - the resident leg past its stated allowance: what an entry's reader holds
      outlives its read, or is drawn for on no scan's bill. **Not the
      archive's until `split` plain and gzipped are read beside it**: a scan
      planned once the others drew the allowance holds its batch unbilled
      (`KD38`, `KD220`), any but a plain dump's, so a smaller allowance is
      passed by the plain compressed file alone (`runs/p50.1-allowance/`). *Rejected:*
      smaller allowances held to, for that reason; a second leg over the
      gzipped dump, whose reps range too widely to show a small excess.

    **What it does not read**: a directory archive, whose compressed files are
    read by what a `.gz` file's figures time; an uncompressed archive read
    again; and a run stating no `--jobs`.

    **Every query leg must return one answer** and every parse resolve the
    count it states (`leg_problems`)."""
    specs = archive_specs()
    session.prebuild(specs)
    to_sweep = [s for s in specs if not session.has(FIGURE, s)]
    session.build_before_sweep(to_sweep)

    def check(legs: Sequence[runspec.RunSpec]) -> None:
        if problems := leg_problems(legs, session.reported):
            raise RuntimeError(f"{FIGURE} cannot read its legs: " + "; ".join(problems))

    session.sweep(FIGURE, to_sweep, session.cfg.reps(REPS), check)
    check(specs)

    plain = session.input_size("control", REGIME)

    def cell(values: Sequence[float]) -> str:
        return f"{formatting.fmt_median_spread(values)} · {formatting.fmt_rate(plain, formatting.median(values))}"

    rows = []
    for method, label, archive_leg, twin_leg in pairs():
        archive, twin = (session.get(FIGURE, leg) for leg in (archive_leg, twin_leg))
        rows.append(
            [
                f"{label}, {method}",
                cell(archive),
                cell(twin),
                f"{formatting.median(archive) / formatting.median(twin):.2f}×",
                beside_twin(archive, twin),
            ]
        )
    table = formatting.md_table(
        ["Read, method", "Archive", "Plain dump", "Archive over plain", "Beside it"], rows
    )

    allowance = memory_model.stated_allowance(shapes.PARALLEL_BUDGET)
    held = session.get_rss(FIGURE, RESIDENT)
    files = "\n".join(
        f"- `{name}`, {what}: {formatting._fmt_bytes(session.input_size(name, REGIME))}"
        for name, what in (
            *(
                file
                for method, archive, twin in inputs.ARCHIVE_TWINS
                for file in ((archive, f"`pg_dump -Fc --compress={method}`"), (twin, f"the plain dump, {method}"))
            ),
            (inputs.ARCHIVE_SPLIT, f"`pg_dump -Fc --compress=gzip` of {inputs.SPLIT_TABLES} tables"),
        )
    )
    return (
        table
        + "\n\nEach cell is wall clock and the rate it implies per byte of `control`'s plaintext, "
        "whose rows every file holds; a row is **slower** or faster where one file's leg beats "
        f"the other's in all its pairs but {gzip_first_pass.GZPASS_SPARED} and by over "
        f"{gzip_first_pass.GZPASS_MARGIN:.0%}, else level. The first parse is `pgdt parse --jobs "
        f"{shapes.ARCHIVE_JOBS} {shapes.NO_STATISTICS}`, no cache preceding it; the repeat query is "
        f"`pgdt sql`'s count of every column, every one decoded typed, at `target_partitions` "
        f"{shapes.ARCHIVE_JOBS}, over a cache an untimed `parse {shapes.GATHER_STATISTICS}` wrote. "
        f"Each states a {allowance} byte allowance, in "
        f"{prose.container(session, 'which the stated allowance alone outgrows')}.\n\n"
        f"**A query of many entries**: the same count over {inputs.SPLIT_TABLES} tables at once, each "
        f"an entry of `{inputs.ARCHIVE_SPLIT}`, held {formatting.fmt_mib_median_spread(held)} at its "
        f"peak. {resident_verdict(held, allowance)}\n\n"
        + files
        + "\n\n"
        + prose._per_rep(FIGURE, session, specs)
    )
