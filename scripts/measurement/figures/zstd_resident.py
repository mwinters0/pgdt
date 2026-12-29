"""`zstd-resident`: a zstd or lz4 parse's peak resident set, its first pass at one worker, that pass
gathering statistics and its parcel path by worker count, and a cold query reading behind a `long`
frame's first pass, each against the charge the budget rule billed it."""

from __future__ import annotations

from typing import Mapping
from typing import Sequence
from typing import TYPE_CHECKING


from measurement import formatting
from measurement import frame_charge
from measurement import gzip_charge
from measurement import gating
from measurement import inputs
from measurement import memory_model
from measurement import runspec
from measurement import shapes
from measurement.figures import cache_written
from measurement.figures import gate_table
from measurement.figures import prose

if TYPE_CHECKING:
    from measurement.timing import Session


FIGURE = "zstd-resident"

#: The regime every leg reads in: a resident reading is no device's.
REGIME = "warm-parallel"

#: The `long` frame's input, whose parcel cells run at their own counts and
#: whose first pass alone is also read resumed.
LONG_INPUT = "control_zst_long"

#: The input whose parcel path is read again over a cache placed within
#: `shapes.ZRSS_BINDING_SHARE`: the default-level zstd frame, whose windows
#: that share leaves out a part of (`binding_problem`).
SHARE_INPUT = "control_zst"

#: The cold query's input: `control` as a `long` frame with a table behind
#: it, so its first pass is still open when the replay reads the table behind
#: its frontier (`inputs.INPUTS`' entry says why it is not `LONG_INPUT`).
COLD_INPUT = "control_zst_long_tail"

#: What the table calls the cold query.
COLD_LABEL = "zstd, level 3 `long`, a table behind, cold query"

#: How many whole pallets the cold query's table holds at least: one, so its
#: replay crosses at least one closed pallet's end behind the frontier
#: (`cold_pallets_problem`), each crossing one `behind_problem` counts.
COLD_PALLETS = 1

#: How many pallet ends the resumed pass's scan crosses behind its frontier at
#: least: pallet 0's, where it restarts at the map's watermark, into pallet 1,
#: closed. **A read behind the frontier stops where the frontier stands**, at
#: the checkpoint the pass resumed from, so one resumed at checkpoint `k`
#: crosses `k` − 1 ends and one at checkpoint 1 none: what
#: `shapes.ZRSS_STOPPED` is two for (`runs/p54.4-resume-probe/`).
RESUMED_CROSSED = 1

#: The legs billed a first pass at one worker: a pass from the frame's start,
#: and one resumed inside it.
PASS_LEGS = (shapes.ZRSS_PASS, shapes.ZRSS_RESUMED)


def is_first_pass(spec: runspec.RunSpec) -> bool:
    """Whether a leg is a first pass, billed as one: one of `PASS_LEGS`, or
    the pass gathering statistics at one of its counts."""
    return spec.command in PASS_LEGS or gathers(spec)


def gathers(spec: runspec.RunSpec) -> bool:
    """Whether a leg is a first pass gathering statistics, whose pass decodes
    ahead of its readers."""
    return spec.command.startswith(shapes.ZRSS_DATA)


#: The counts `pgdt`'s introspection build reports of decodes a first pass
#: began behind its frontier, of those begun while still holding the one it
#: left, a third decode its charge leaves out, and of the pallet ends a read
#: behind its frontier crossed (`pgdt_core::internal::behind_begun`,
#: `behind_crossed`). **The floor is on the crossings**: the decodes begun
#: count whatever the scan's restart and a read landing elsewhere begin, so a
#: floor on them passes a run missing a crossing, and they are rendered
#: beside it.
BEGUN_KEY = "first_pass_behind_begun"
HOLDING_KEY = "first_pass_behind_begun_holding"
CROSSED_KEY = "first_pass_behind_crossed"

#: Reps a leg, as `gzip-resident` takes, there to catch an outlier. A peak
#: turning on which decoders meet is not steady across them: the `long`
#: frame's three-reader cell sat inside its bill in one sitting and past it in a
#: hand run (`runs/p55.6-readings/long.txt`), which three reps may not show.
REPS = 3


def frame_of(name: str) -> str:
    """The `generate_frame_input` frame input `name` is written as."""
    args = inputs.INPUTS[name].args
    return args[args.index("--codec") + 1]


def codec_of(name: str) -> str:
    """`zstd` or `lz4`, the codec input `name` is read through."""
    return "zstd" if frame_of(name).startswith("zstd") else "lz4"


#: The parcel-path families: the default share's, the binding share's, and
#: the `long` frame's at its own counts.
PARCEL_FAMILIES = (shapes.ZRSS_PARCEL, shapes.ZRSS_SHARE, shapes.ZRSS_LONG)


def parcel_cells(name: str) -> list[tuple[str, tuple[int, ...], str]]:
    """Input `name`'s parcel-path families, each with its counts and what its
    legs' labels call it: the default share's at each count, and for
    `SHARE_INPUT` the binding share's too."""
    if name == LONG_INPUT:
        return [(shapes.ZRSS_LONG, shapes.ZRSS_LONG_JOBS, "parcel path")]
    cells = [(shapes.ZRSS_PARCEL, shapes.ZRSS_PARCEL_JOBS, "parcel path")]
    if name == SHARE_INPUT:
        cells.append(
            (shapes.ZRSS_SHARE, shapes.ZRSS_PARCEL_JOBS, f"parcel path within {shapes.ZRSS_BINDING_SHARE}")
        )
    return cells


def family_of(spec: runspec.RunSpec) -> str | None:
    """The parcel-path family a leg is a cell of, or `None` for a first pass
    or the cold query."""
    return next((family for family in PARCEL_FAMILIES if spec.command.startswith(family)), None)


def cold_spec() -> runspec.RunSpec:
    """The cold query, timed."""
    return runspec.RunSpec("pgdt", COLD_INPUT, shapes.ZRSS_COLD, REGIME, COLD_LABEL)


def cold_instrument_spec() -> runspec.RunSpec:
    """The cold query on the introspection build, untimed: the same command
    and input on the instrument's binary, read for `CROSSED_KEY`, `BEGUN_KEY`
    and `HOLDING_KEY`."""
    return runspec.RunSpec(
        "introspect", COLD_INPUT, shapes.ZRSS_COLD, REGIME, f"{COLD_LABEL}, counted", instrument=True
    )


def resumed_spec() -> runspec.RunSpec:
    """The resumed pass, timed."""
    label = dict(shapes.ZRSS_FILES)[LONG_INPUT]
    return runspec.RunSpec("pgdt", LONG_INPUT, shapes.ZRSS_RESUMED, REGIME, f"{label}, resumed pass")


def resumed_instrument_spec() -> runspec.RunSpec:
    """The resumed pass on the introspection build, untimed: the same
    command and input, its stopped builders included, on the instrument's
    binary, read for `CROSSED_KEY`, `BEGUN_KEY` and `HOLDING_KEY`. The
    builders' reports are overwritten by the timed run's, the last writer's."""
    timed = resumed_spec()
    return runspec.RunSpec(
        "introspect", timed.input, timed.command, REGIME, f"{timed.label}, counted", instrument=True
    )


def zstd_rss_specs() -> list[runspec.RunSpec]:
    """Every timed leg, file by file: its first pass, that gathering
    statistics at each of its counts, the `long` frame's resumed, then its
    parcel path at each count; and the cold query."""
    specs = []
    for name, label in shapes.ZRSS_FILES:
        specs.append(runspec.RunSpec("pgdt", name, shapes.ZRSS_PASS, REGIME, f"{label}, first pass"))
        if name in shapes.ZRSS_DATA_FILES:
            specs.extend(
                runspec.RunSpec(
                    "pgdt", name, f"{shapes.ZRSS_DATA}{jobs}", REGIME, f"{label}, first pass gathering, {jobs}j"
                )
                for jobs in shapes.ZRSS_DATA_JOBS
            )
        if name == LONG_INPUT:
            specs.append(resumed_spec())
        for family, counts, path in parcel_cells(name):
            specs.extend(
                runspec.RunSpec("pgdt", name, f"{family}{jobs}", REGIME, f"{label}, {path}, {jobs}j")
                for jobs in counts
            )
    specs.append(cold_spec())
    return specs


def jobs_of(spec: runspec.RunSpec) -> int:
    """The count a leg states: one for a first pass gathering nothing, resumed
    or not, and for the cold query; its family's suffix for every other."""
    if spec.command in (*PASS_LEGS, shapes.ZRSS_COLD):
        return shapes.SWEEP_JOBS
    return int(spec.command.rpartition("-")[2])


def long_parcels_problem(plaintext: int) -> str | None:
    """Why the `long` input, of `plaintext` bytes, does not hold a whole parcel
    for every parcel its widest cell's pool is billed, or a whole pallet for
    every checkpoint the resumed pass's builders place, or `None`: its whole
    parcels must be at least `ZRSS_LONG_JOBS`' widest count plus `POOL_DEPTH`
    − 1, so no billed parcel goes unheld and reads as an over-bill, and its
    whole pallets past `shapes.ZRSS_STOPPED`, so the timed run resumes inside
    the frame."""
    terms = frame_charge.frame_terms(frame_of(LONG_INPUT))
    need = max(shapes.ZRSS_LONG_JOBS) + memory_model.LIBRARY_POOL_DEPTH - 1
    name = inputs.INPUTS[LONG_INPUT].derives_from
    if plaintext // terms.parcel < need:
        return (
            f"`{name}` holds {plaintext // terms.parcel} whole parcel(s) of {terms.parcel} bytes, where "
            f"`--jobs {max(shapes.ZRSS_LONG_JOBS)}`'s pool bills {need}: move `inputs.ZSTD_LONG_PALLETS`"
        )
    if plaintext // terms.pallet <= shapes.ZRSS_STOPPED:
        return (
            f"`{name}` holds {plaintext // terms.pallet} whole pallet(s) of {terms.pallet} bytes, where the "
            f"resumed pass's {shapes.ZRSS_STOPPED} builders place a checkpoint each: move "
            "`inputs.ZSTD_LONG_PALLETS`"
        )
    return None


def cold_crossings(plaintext: int) -> int:
    """The pallet ends the cold query's replay crosses behind the frontier,
    its table being `control`'s `plaintext` bytes: its whole pallets at its
    `long` frame's spacing, the table running from the first pallet's preamble
    to past the last whole pallet's end (`runs/p18.7.6-probe/`, two)."""
    return plaintext // frame_charge.frame_terms(frame_of(COLD_INPUT)).pallet


def cold_pallets_problem(plaintext: int) -> str | None:
    """Why the cold query's table, `control`'s `plaintext` bytes, does not
    hold `COLD_PALLETS` whole pallets at its `long` frame's spacing, or `None`:
    short of them, its replay crosses no closed pallet's end behind the
    frontier, and `behind_problem` has no crossing to hold it to."""
    spacing = frame_charge.frame_terms(frame_of(COLD_INPUT)).pallet
    whole = cold_crossings(plaintext)
    if whole < COLD_PALLETS:
        return (
            f"`{inputs.INPUTS[COLD_INPUT].derives_from}` holds {whole} whole pallet(s) of {spacing} "
            f"bytes, where the cold query's replay must cross {COLD_PALLETS}: state a larger "
            "register size"
        )
    return None


def cold_problems(spec: runspec.RunSpec, report: Mapping[str, str]) -> list[str]:
    """Why the cold query's run is not the one the figure names: its settle
    must open a serial first pass from the frame's start, billed the
    mirror's pass at one worker; its replay must resolve one reader billed
    the mirror's charge through that pass still open
    (`frame_charge.frame_cold_query_charge`). **A pass completing inside the
    settle is refused by the second**: its replay is the parcel path, billed a
    parcel, or refused below it, the trial's `control_zst_long` shape
    (`runs/p18.7.6-probe/trial-control_long3.txt`)."""
    terms = frame_charge.frame_terms(frame_of(spec.input))
    problems = []
    settle = gzip_charge.one_pass_charge(1, terms.pass_bytes)
    if report.get("resolved_budget") != str(settle) or report.get("resolved_jobs") != "1":
        problems.append(
            f"{spec.label}: the settle billed {report.get('resolved_budget', 'nothing')} byte(s) "
            f"at {report.get('resolved_jobs', 'no')} worker(s) where the mirror's pass is "
            f"{settle} at one"
        )
    if report.get("first_pass_workers") != "1" or "first_pass_checkpoint" in report:
        problems.append(f"{spec.label}: the settle opened no serial first pass from the frame's start")
    replay = frame_charge.frame_cold_query_charge(terms.pass_bytes)
    if report.get("cli_resolved_jobs") != "1" or report.get("cli_resolved_budget") != str(replay):
        problems.append(
            f"{spec.label}: the replay billed {report.get('cli_resolved_budget', 'nothing')} "
            f"byte(s) at {report.get('cli_resolved_jobs', 'no')} reader(s) where one reader "
            f"through the open pass is charged {replay}, so it read no table behind the "
            "frontier, or the mirror is not the library's charge"
        )
    return problems


def behind_problem(reports: list[Mapping[str, str]], leg: str, need: int, why: str) -> str | None:
    """Why `leg`'s introspection runs do not show it reading between pallets
    behind a first pass's frontier inside the pass's charge, or `None`:
    every report must count at least `need` pallet ends crossed there
    (`CROSSED_KEY`), `why` being what it crosses, **and no decode begun while
    the one it left was held** (`HOLDING_KEY`), a third decode beside the
    frontier's and the one behind it, which a pass drops first (`pgdt-io`'s
    `Sizing::pass_bytes`). The decodes begun (`BEGUN_KEY`) must be reported,
    and are no floor."""
    if not reports:
        return f"{leg}'s introspection build reported nothing"
    for key in (BEGUN_KEY, HOLDING_KEY, CROSSED_KEY):
        if any(not str(report.get(key, "")).isdigit() for report in reports):
            return f"{leg}'s introspection report names no `{key}`"
    held = [report[HOLDING_KEY] for report in reports]
    if any(int(count) for count in held):
        return (
            f"{leg}'s introspection build counted {', '.join(held)} decode(s) begun behind its "
            "frontier while the one it left was held, a third decode its pass is not charged"
        )
    crossed = [report[CROSSED_KEY] for report in reports]
    if any(int(count) < need for count in crossed):
        return (
            f"{leg}'s introspection build counted {', '.join(crossed)} pallet end(s) crossed behind "
            f"its frontier, where {why} {need}: it read between fewer pallets there than the leg "
            "names"
        )
    return None


def cold_count_problem(reports: list[Mapping[str, str]], crossings: int) -> str | None:
    """`behind_problem` for the cold query: the `crossings` pallet ends its
    table crosses (`cold_crossings`), the third decode's guard being the zero
    count beside them."""
    return behind_problem(reports, "the cold query", crossings, "its table's geometry crosses")


def resumed_count_problem(reports: list[Mapping[str, str]]) -> str | None:
    """`behind_problem` for the resumed pass: pallet 0's end, into pallet 1
    (`RESUMED_CROSSED`), so the leg reads a decode begun inside the frame
    behind a resumed frontier, the reading `decoder_bytes`' property rests on
    (`pgdt_zstd_seek`'s `frame.rs`)."""
    return behind_problem(
        reports,
        "the resumed pass",
        RESUMED_CROSSED,
        "its scan from pallet 0 into pallet 1 crosses",
    )


def counts_text(reports: list[Mapping[str, str]]) -> str:
    """What `reports` counted behind the frontier, run by run: the pallet ends
    crossed, with the decodes begun beside them."""
    return ", ".join(f"{report[CROSSED_KEY]} (of {report[BEGUN_KEY]} begun)" for report in reports)


def long_allowance_problem() -> str | None:
    """Why the `long` cells' allowance cannot hold their widest count, or
    `None`: the mirror's charge at `ZRSS_LONG_JOBS`' widest count over a
    parcel at its most must fit the margin's ceiling (`margin_allowance`) and
    the cap route, under the figure's `GZPASS_BUDGET`.

    **A necessary condition, not the resolution**: `pgdt`'s retained bound
    and a reader's line term come off the margin's ceiling besides, so the
    sitting's own bill and `scan arrangement` line are what refuse a count
    that resolved lower (`cell_problems`)."""
    terms = frame_charge.frame_terms(frame_of(LONG_INPUT))
    parcel = terms.parcel + frame_charge.PARCEL_PAST_SPACING["zstd"]
    jobs = max(shapes.ZRSS_LONG_JOBS)
    charge = frame_charge.frame_parcel_charge(parcel, terms.pallet_decode, jobs)
    allowance = memory_model.stated_allowance(shapes.GZPASS_BUDGET)
    margin = (
        allowance // 100 * (100 - memory_model.LIBRARY_MEMORY_MARGIN_PERCENT)
        - memory_model.LIBRARY_MEMORY_UNPOOLED_BOUND
    )
    if charge > min(margin, shapes.GZPASS_BUDGET):
        return (
            f"`--jobs {jobs}` over a `long` frame's parcels is charged {charge} bytes, past the "
            f"{min(margin, shapes.GZPASS_BUDGET)} its allowance of {allowance} leaves: move "
            "`shapes.ZRSS_LONG_JOBS`"
        )
    return None


def binding_placement(session: Session) -> dict[str, str]:
    """The places one untimed parse of `SHARE_INPUT` within
    `shapes.ZRSS_BINDING_SHARE` made (`cache_written.placement`), asked once a
    sitting and served from it in a render. A file and a share have one index
    (`docs/design/decisions.md`, "D319"), so it is the one the cells' builder
    writes. Read off the generated copy, its group's staging being the sweep's."""
    share = shapes.ZRSS_BINDING_SHARE

    def ask() -> dict[str, str]:
        got = cache_written.placement(
            session.cfg, session.binary_path("pgdt"), session.stager.ensure_generated(SHARE_INPUT), share
        )
        session.log(
            f"  {SHARE_INPUT} within {share}: {got['pallets']} pallets of {got['parcels']} parcels, "
            f"{got['passed_over']} places left out"
        )
        return got

    return session.recorded(f"{FIGURE}/placed/{SHARE_INPUT}@{share}", f"{SHARE_INPUT!r}'s places within {share}", ask)


def binding_problem(placed: Mapping[str, str]) -> str | None:
    """Why the cache `ZRSS_SHARE`'s cells read is not one the share binds, or
    `None`: a parse of `SHARE_INPUT` within `shapes.ZRSS_BINDING_SHARE` must
    have left out a place the spacing owed, so a pallet runs several parcels
    (`cache_written.placement`). Short of it, the cells read the default
    share's cache again, and say nothing of a pallet read a parcel at a time."""
    passed, pallets, parcels = (int(placed[key]) for key in ("passed_over", "pallets", "parcels"))
    if passed == 0 or pallets >= parcels:
        return (
            f"`{SHARE_INPUT}` within {shapes.ZRSS_BINDING_SHARE} left out {passed} place(s), its "
            f"{pallets} pallet(s) holding {parcels} parcel(s): move `shapes.ZRSS_BINDING_SHARE`"
        )
    return None


def share_problems(
    specs: list[runspec.RunSpec], reported: Mapping[runspec.RunSpec, Mapping[str, str]]
) -> list[str]:
    """Why a `ZRSS_SHARE` cell was not billed what its count is billed at the
    default share, or `[]`: **a file's charge is the same at any share**, a
    slot being its largest parcel and a parcel ending at every spacing
    (`docs/design/decisions.md`, "D322"), so each binding cell's bill is the
    default cell's at its count, byte for byte."""
    by_count = {
        jobs_of(spec): reported.get(spec, {}).get("cli_resolved_budget")
        for spec in specs
        if spec.input == SHARE_INPUT and family_of(spec) == shapes.ZRSS_PARCEL
    }
    problems = []
    for spec in specs:
        if family_of(spec) != shapes.ZRSS_SHARE:
            continue
        billed, default = reported.get(spec, {}).get("cli_resolved_budget"), by_count.get(jobs_of(spec))
        if billed != default:
            problems.append(
                f"{spec.label}: the run billed {billed or 'nothing'} byte(s) where the default share's "
                f"`--jobs {jobs_of(spec)}` billed {default or 'nothing'}, so what a reader holds moved "
                "with the share"
            )
    return problems


def strict_cell_problems(spec: runspec.RunSpec, jobs: int, report: Mapping[str, str]) -> list[str]:
    """Why a parcel cell's run, a strict parse over its builder's cache, is not
    the read at `jobs` readers its row names: it must resolve that count, open
    no first pass, check at least one block, run every reader it was billed
    (`scan arrangement`'s silence) and state its bill."""
    problems = []
    if report.get("cli_resolved_jobs") != str(jobs):
        problems.append(
            f"{spec.label}: the run resolved {report.get('cli_resolved_jobs', 'no')} "
            f"reader(s) where the row states {jobs}"
        )
    if "first_pass_workers" in report:
        problems.append(f"{spec.label}: the strict parse opened a first pass, not the indexed file")
    if int(report.get("checked_blocks", "0")) < 1:
        problems.append(f"{spec.label}: the strict parse checked no block, so it read nothing")
    if "arranged_jobs" in report:
        problems.append(
            f"{spec.label}: the leader ran {report['arranged_jobs']} reader(s) of the "
            f"{report.get('arranged_asked', jobs)} billed, so the pool it was billed went unheld"
        )
    if "cli_resolved_budget" not in report:
        problems.append(f"{spec.label}: the run stated no budget")
    return problems


def cell_problems(
    specs: list[runspec.RunSpec], reported: Mapping[runspec.RunSpec, Mapping[str, str]]
) -> list[str]:
    """Why a sitting's legs are not the arrangements the figure names, keyed
    by spec (each leg's `Session.reported`).

    A first pass must resolve its count, one but for the one gathering
    statistics, bill the mirror's pass and those beside it, and say it opened a serial
    pass from the frame's start; a resumed one must also say it resumed, and
    at checkpoint `shapes.ZRSS_STOPPED` or later, short of which its scan
    crosses no pallet end behind the frontier (`RESUMED_CROSSED`). A parcel cell must be the read its
    row names (`strict_cell_problems`), and bill a charge whose parcel each count
    of its file solves to alike (`frame_charge.parcel_problem`); a binding
    share's cell the default's bill at its count besides (`share_problems`).

    **A count the allowance lowers is refused by the last two, not the
    first**: the CLI's line names the stated count beside the lowered count's
    bill, and the leader says how many it ran
    (`runs/p18.7.4-probe/trial-long.txt`, `--jobs 4` over a `long` frame)."""
    problems = []
    solved: dict[tuple[str, str | None], dict[int, float]] = {}
    for spec in specs:
        report = reported.get(spec, {})
        if spec.command == shapes.ZRSS_COLD:
            problems.extend(cold_problems(spec, report))
            continue
        jobs = jobs_of(spec)
        terms = frame_charge.frame_terms(frame_of(spec.input))
        if is_first_pass(spec):
            billed = gzip_charge.one_pass_charge(jobs, terms.pass_bytes, gathers(spec))
            if report.get("resolved_jobs") != str(jobs):
                problems.append(
                    f"{spec.label}: the run resolved {report.get('resolved_jobs', 'no')} worker(s) "
                    f"where the row states {jobs}"
                )
            if report.get("resolved_budget") != str(billed):
                problems.append(
                    f"{spec.label}: the run billed {report.get('resolved_budget', 'nothing')} "
                    f"byte(s) where the mirror charges {billed}, so the mirror is not the "
                    "library's charge"
                )
            if report.get("first_pass_workers") != "1":
                problems.append(f"{spec.label}: the run opened no serial first pass")
            resumed_at = report.get("first_pass_checkpoint")
            if spec.command != shapes.ZRSS_RESUMED and resumed_at is not None:
                problems.append(f"{spec.label}: the run resumed a pass at checkpoint {resumed_at}")
            if spec.command == shapes.ZRSS_RESUMED and resumed_at is None:
                problems.append(f"{spec.label}: the run resumed no first pass")
            if (
                spec.command == shapes.ZRSS_RESUMED
                and resumed_at is not None
                and int(resumed_at) < shapes.ZRSS_STOPPED
            ):
                problems.append(
                    f"{spec.label}: the run resumed at checkpoint {resumed_at}, where its "
                    f"{shapes.ZRSS_STOPPED} builders place a window each, so one was stopped before "
                    "it did"
                )
            continue
        problems.extend(strict_cell_problems(spec, jobs, report))
        if "cli_resolved_budget" in report:
            budget = int(report["cli_resolved_budget"])
            solved.setdefault((spec.input, family_of(spec)), {})[jobs] = frame_charge.solved_parcel(
                budget, jobs, terms.pallet_decode
            )
    for (name, _), by_jobs in solved.items():
        problem = frame_charge.parcel_problem(
            by_jobs, frame_charge.frame_terms(frame_of(name)).parcel, codec_of(name)
        )
        if problem:
            problems.append(f"`{name}`'s parcel path: {problem}")
    return problems + share_problems(specs, reported)


def leg_bill(spec: runspec.RunSpec, report: Mapping[str, str]) -> tuple[int, int]:
    """`(billed, pool)` for one checked leg: a first pass's mirrored bill and
    no pool, the cold query's replay's, the larger of its two, and no pool,
    or a parcel cell's stated bill and the pool over the parcel it solves to."""
    jobs = jobs_of(spec)
    terms = frame_charge.frame_terms(frame_of(spec.input))
    if spec.command == shapes.ZRSS_COLD:
        return frame_charge.frame_cold_query_charge(terms.pass_bytes), 0
    if is_first_pass(spec):
        return gzip_charge.one_pass_charge(jobs, terms.pass_bytes, gathers(spec)), 0
    billed = int(report["cli_resolved_budget"])
    parcel = int(frame_charge.solved_parcel(billed, jobs, terms.pallet_decode))
    return billed, memory_model.pool_bytes(parcel, jobs)


def gate_limit() -> int:
    """The container every leg's gate reading is read against, the figure's:
    `GZPASS_BUDGET` and `PARALLEL_HEADROOM`."""
    return shapes.GZPASS_BUDGET + shapes.PARALLEL_HEADROOM


def run_zstd_resident(session: Session) -> str:
    """Peak resident set of `pgdt parse` over a zstd or lz4 file, each cell's
    worst rep read against the charge the budget rule billed it: each file's
    first pass at one worker, the `long` frame's resumed inside it besides,
    the others' gathering statistics at `shapes.ZRSS_DATA_JOBS`,
    and its parcel path, a strict parse over the cache an untimed
    metadata-level parse wrote, at each count its file is read at; the
    default-level zstd frame's again over a cache placed within a share that
    leaves out places, so a pallet runs several parcels.

    **What is under test is `MEMORY_UNPOOLED_BOUND`, read off `.xz` alone**
    (`docs/design/decisions.md`, "D3"), and each decoder's charge: libzstd's
    and `lz4_flex`'s, and this side's blocks and windows, retain past their
    charge with a correct-looking bill and an optimistic prediction, a kill at
    a large limit rather than an error. Each cell is asked `charge_fault`'s
    three lines with its own bill, `reserve`'s verdict band for band.

    **What would falsify it**, written before any reading: a cell whose
    unnamed remainder exceeds `MEMORY_UNPOOLED_BOUND` (the bound is wrong for
    these decoders, and the sitting re-derives it) or `MEMORY_RESERVE` (the
    rule does not hold for them); or an over-bill, a cell holding less than
    it was charged. The secant between a file's two upper counts states what
    each added reader held against its charge: on the lz4 CLI's 4 MiB blocks
    what `lz4_flex` and this side's buffers retain past a block's stored
    bytes and plaintext; on the `long` frame the widest charge's. **A share
    that binds** holds a reader to the parcel the default share's does: its
    cells billed a byte apart from the default's at any count, or holding past
    the bounds, refute D322's claim that what a reader holds stays put.

    **The bill is held to the run's own.** A first pass's `scan started`
    states the budget its count spends, the mirror's pass and those beside it, and a
    parcel cell's `resolved the arrangement` its charge, whose one unstated
    term, the largest parcel, every count of one file must solve to alike
    (`frame_charge.parcel_problem`), so a drifted mirror refuses the figure
    rather than reading a remainder off a stale bill, and a binding share's
    cell billed other than the default's at its count refuses it
    (`share_problems`). The `long` input is refused before any leg is read
    unless it holds a whole parcel for every parcel its widest pool is billed
    and a pallet past each stopped builder's (`long_parcels_problem`), and the
    binding share's cache unless a parse placing it left out a place
    (`binding_problem`), the sitting's own parse, recorded; a `--jobs 3` that
    resolves lower refuses it at the sitting (`cell_problems`), as does a
    resumed pass whose started line names a checkpoint before
    `shapes.ZRSS_STOPPED`, a builder stopped before it placed a window. A `--dry-run` writes no such
    line, so its stand-in reports the mirror's bill over a parcel at the
    parcel spacing (`stand_ins.zstd_resident`).

    **The first pass gathering statistics** is a default parse's, the level
    at which the pass decodes ahead of its readers, billed the pass, the
    parcels it keeps ahead and one for each reader beside it. The `long` frame
    has no such cell: its pass's decodes are its first pass's cell's to hold,
    and the parcels beside them the default level's. What
    the statistics hold is in no worker's bill, as in `gzip-resident`'s
    gathering legs, so they stand in its remainder.

    **The cold query** is the one leg whose read moves between pallets behind
    a fresh first pass's frontier, and **the resumed pass** one whose scan
    crosses from pallet 0 into pallet 1 there, that pallet's decode begun inside
    the frame: an untimed run of each on the introspection build, one rep
    unless the sitting overrides its reps,
    counts the decodes begun behind the frontier and the pallet ends crossed
    there, and the figure refuses where either begins one while holding the
    one it left, a third decode its pass is not charged, or crosses fewer
    ends than its leg names (`behind_problem`): the cold query's table's
    (`cold_crossings`), and `RESUMED_CROSSED`. The cold query's table
    must hold `COLD_PALLETS` whole pallets (`cold_pallets_problem`), and its
    replay's bill is held to one reader through the open pass, so a pass
    completing inside the settle refuses it (`cold_problems`).

    **Every timed leg is read on the gate's build too** (`gating.gate_twin`), as
    `gzip-resident`'s are, its container the contract under test."""
    # Generated here rather than by its group's staging, so a short file is
    # refused before the first leg rather than after the first group's.
    plaintext = session.generated_size(inputs.INPUTS[LONG_INPUT].derives_from)
    cold_plaintext = session.generated_size(inputs.INPUTS[COLD_INPUT].derives_from)
    for problem in (
        long_parcels_problem(plaintext),
        long_allowance_problem(),
        cold_pallets_problem(cold_plaintext),
    ):
        if problem:
            raise RuntimeError(f"{FIGURE} cannot read its `long` cells: {problem}")
    placed = binding_placement(session)
    if problem := binding_problem(placed):
        raise RuntimeError(f"{FIGURE} cannot read its binding share's cells: {problem}")
    # The counts first, one rep each but under an override: a leg reading nothing behind its
    # frontier, or a third decode there, refuses the figure before any timed
    # leg is swept.
    counted = [cold_instrument_spec(), resumed_instrument_spec()]
    to_count = [spec for spec in counted if not session.has(FIGURE, spec)]
    crossings = cold_crossings(cold_plaintext)

    def check_counts(legs: Sequence[runspec.RunSpec]) -> None:
        for spec in legs:
            counts = session.instrument_reports(FIGURE, spec)
            cold = spec.command == shapes.ZRSS_COLD
            if problem := cold_count_problem(counts, crossings) if cold else resumed_count_problem(counts):
                raise RuntimeError(f"{FIGURE} cannot read its counts: {problem}")

    if to_count:
        session.build_before_sweep(to_count)
        session.sweep(FIGURE, to_count, session.cfg.reps(1), check_counts)
    check_counts(counted)
    cold_counts, resumed_counts = (session.instrument_reports(FIGURE, spec) for spec in counted)
    specs = zstd_rss_specs()
    gate = [gating.gate_twin(spec) for spec in specs]
    paired = [leg for pair in zip(specs, gate) for leg in pair]
    to_sweep = [s for s in paired if not session.has(FIGURE, s)]
    session.build_before_sweep(to_sweep)
    reported = {}

    def check(legs: Sequence[runspec.RunSpec]) -> None:
        # The gate twins are swept beside these and are no row of the table.
        read = [spec for spec in specs if spec in legs]
        reported.update({spec: session.reported.get(spec.key(FIGURE), {}) for spec in read})
        if problems := cell_problems(read, reported):
            raise RuntimeError(f"{FIGURE} cannot read its legs: " + "; ".join(problems))

    session.sweep(FIGURE, to_sweep, session.cfg.reps(REPS), check)
    check(specs)

    held = {spec: max(session.get_rss(FIGURE, spec)) * 1024 for spec in specs}
    bills = {spec: leg_bill(spec, reported[spec]) for spec in specs}
    rows, faults, unnamed = [], [], []
    for spec in specs:
        (billed, pool), jobs = bills[spec], jobs_of(spec)
        fault = memory_model.charge_fault(billed, pool, jobs, held[spec])
        unnamed.append(held[spec] - billed)
        if fault:
            faults.append((fault, f"- **{spec.label}**: {fault.text}"))
        rows.append(
            [
                spec.label,
                formatting.fmt_mib_median_spread(session.get_rss(FIGURE, spec)),
                formatting._fmt_budget_bytes(billed),
                formatting._fmt_budget_bytes(pool) if pool else "—",
                formatting.fmt_mib(held[spec] / 1024),
                formatting._fmt_budget_bytes(held[spec] - billed),
                "met" if fault is None else f"**{fault.band}**",
            ]
        )
    table = formatting.md_table(
        ["Leg", "Peak resident", "Billed", "of which pool list", "Worst rep held", "Unnamed", "Criterion"],
        rows,
    )
    verdict = memory_model.charge_verdict(
        faults, unnamed, len(rows), nowhere="**The model was evaluated at no cell.**"
    )

    secants = []
    for name, label in shapes.ZRSS_FILES:
        for family, _, path in parcel_cells(name):
            cells = [s for s in specs if s.input == name and family_of(s) == family]
            low, high = cells[-2], cells[-1]
            added = jobs_of(high) - jobs_of(low)
            held_each = (held[high] - held[low]) / added
            billed_each = (bills[high][0] - bills[low][0]) / added
            past = held_each - billed_each
            secants.append(
                [
                    f"{label}, {path}, `--jobs {jobs_of(low)}` → `{jobs_of(high)}`",
                    formatting._fmt_budget_bytes(held_each),
                    formatting._fmt_budget_bytes(billed_each),
                    f"**past it by {formatting._fmt_budget_bytes(past)}**" if past > 0 else "within it",
                ]
            )
    secant_table = formatting.md_table(
        ["File", "Held a reader", "Charged a reader", "Against the charge"], secants
    )

    files = "\n".join(
        f"- {label}: `{name}`, {formatting._fmt_bytes(session.input_size(name, REGIME))} compressed"
        for name, label in shapes.ZRSS_FILES
    )
    long_name = inputs.INPUTS[LONG_INPUT].derives_from
    resumed_at = next(
        reported[spec]["first_pass_checkpoint"] for spec in specs if spec.command == shapes.ZRSS_RESUMED
    )
    return (
        table
        + "\n\nEach cell is the leg's peak resident set and its worst rep against the charge "
        "its run billed, read against `reserve`'s three lines: the unnamed remainder must be "
        "**non-negative** — a negative one is an over-bill — and is read against "
        f"**`MEMORY_UNPOOLED_BOUND`** ({formatting._fmt_budget_bytes(memory_model.LIBRARY_MEMORY_UNPOOLED_BOUND)}), "
        "above which the **bound** is wrong for these decoders, and "
        f"**`MEMORY_RESERVE`** ({formatting._fmt_budget_bytes(memory_model.LIBRARY_MEMORY_RESERVE)}), above which "
        "the **rule** is. **A first pass** is a `parse` with no cache before it, at one worker, "
        "billed the pass with no pool, and **gathering** is that pass at the count its row names "
        f"stating `{shapes.GATHER_STATISTICS}`, as a default `parse` gathers, billed the pass once, "
        "the parcels it keeps ahead and a parcel for each reader beside it, its statistics charged to their own account and so in its `Unnamed`; "
        "**a parcel cell** is a strict `parse` over the complete "
        "cache an untimed metadata-level `parse` wrote in the same container, every parcel re-read "
        "through the parcel cache, billed a reader its largest parcel, the scan's chunk and its "
        "decode, and the readers together the pool's retention list. **Within "
        f"{shapes.ZRSS_BINDING_SHARE}** the builder placed its cache within that share of the dump "
        f"(`--checkpoint-budget`), which left out {placed['passed_over']} place(s) of "
        f"`{SHARE_INPUT}`'s, its {placed['pallets']} pallets holding {placed['parcels']} parcels, a "
        "reader decoding a pallet a parcel at a time; each of its cells was billed what the default "
        "share's cell at its count was, byte for byte. **The resumed pass** is the `long` frame's "
        f"first pass again, over the cache {shapes.ZRSS_STOPPED} untimed builders of it left, each "
        "resuming the one before and sent `SIGTERM` once it had placed a window of its own, "
        f"resuming at checkpoint {resumed_at}, billed as a first pass is. An untimed run of it on the introspection build counted "
        + counts_text(resumed_counts)
        + " pallet end(s) crossed behind its frontier, no decode begun while the one it left was "
        f"held, of at least the {RESUMED_CROSSED} its scan crosses from the map's watermark in "
        "pallet 0 into pallet 1, a read behind the frontier stopping where the frontier stands. "
        "**The cold query** is a `query` of the first table of a `long` frame "
        "with a table behind it, with no cache before it and its plan reading one narrow field, "
        "`v_smallint`, so its reader holds a batch's lines: its "
        "settle is the frame's first pass, stopping at the table's end with the pass still "
        "open, and its replay reads the table again behind the pass's frontier, crossing "
        f"{crossings} pallet end(s) there, billed one reader through the pass and the span its "
        "batch pins. An untimed run of it on the introspection build counted "
        + counts_text(cold_counts)
        + " pallet end(s) crossed behind the frontier, no decode begun while the one it left was "
        f"held, of at least the {crossings} its table's geometry crosses. "
        "Every leg states "
        f"`--memory {memory_model.stated_allowance(shapes.GZPASS_BUDGET)}` in "
        f"{prose.container(session, 'which the stated allowance alone outgrows')}. Each bill is "
        "the one its run states, and every count is one the allowance affords.\n\n"
        + files
        + f"\n- {COLD_LABEL}: `{COLD_INPUT}`, "
        f"{formatting._fmt_bytes(session.input_size(COLD_INPUT, REGIME))} compressed"
        + f"\n\nThe `long` frame's plaintext is `{long_name}`, "
        f"{formatting._fmt_bytes(plaintext)}, at least {inputs.ZSTD_LONG_PALLETS} whole pallets, so "
        "every parcel its widest cell's pool is billed is held, and the resumed pass's builders "
        "stop inside the frame.\n\n"
        + verdict
        + "\n\n**What each added reader held, against what it was charged**, the secant between "
        "each file's two upper counts at each share over the worst reps: two counts, so a difference the axis "
        "measured and not a fit.\n\n"
        + secant_table
        + "\n\nPer-rep readings (peak RSS):\n"
        + "\n".join(
            f"- {spec.label}: "
            + ", ".join(formatting.fmt_mib(v) for v in session.get_rss(FIGURE, spec))
            for spec in (*specs, *(g for g in gate if session.has(FIGURE, g)))
        )
        + "\n\n"
        + gate_table.gate_section(
            session, FIGURE, [(spec.label, spec, gate_limit()) for spec in specs]
        )
    )
