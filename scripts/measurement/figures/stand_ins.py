"""What each figure family's legs report in a dry run (`Figure.stand_in`): a stand-in a renderer can
read, so a dry run reaches every division and refusal a table performs. Each is plausible and
never the library's arithmetic, so nothing here grows into a second authority on what a run
resolves; where a table holds a report to the harness's own mirror of it, the stand-in reports
the mirror's answer. A leg outside the family a function names reports nothing."""

from __future__ import annotations

import hashlib
from typing import TYPE_CHECKING

from measurement import config
from measurement import frame_charge
from measurement import gzip_charge
from measurement import inputs
from measurement import memory_model
from measurement import parsing
from measurement import shapes
from measurement.builds import image
from measurement.figures.declaration import StandIn

if TYPE_CHECKING:
    from measurement.runspec import RunSpec

NOTHING = StandIn({})


def decode(spec: RunSpec, digest: bytes) -> StandIn:
    """The `xz_decode` example's counts, which the decode table divides by."""
    if not spec.command.startswith("decode-"):
        return NOTHING
    return StandIn(
        {
            "plaintext": str(3 * config.GIB),
            "delivered": str(3 * config.GIB),
            "workers": spec.command.rpartition("-")[2],
            "blocks": str(shapes.DECODE_WORKERS[-1] * 8),
        }
    )


def dynamic_filter(spec: RunSpec, digest: bytes) -> StandIn:
    """One answer per query, alike in both legs, and the startup leg's,
    which the table refuses to render otherwise."""
    if spec.command == shapes.DYNFILTER_STARTUP:
        return StandIn({"startup_answer": "1"})
    if not spec.command.startswith(shapes.DYNFILTER_FAMILY):
        return NOTHING
    query = spec.command.rpartition("-")[0]
    return StandIn(
        {
            "result_rows": "1",
            "result_first": "100",
            "result_digest": hashlib.sha256(query.encode()).hexdigest(),
        }
    )


#: The plain inputs a probed leg reads as an `INSERT` run's tuples:
#: `parallel-scan-throughput`'s and `held-unit-join`'s.
_RUN_INPUTS: tuple[str, ...] = inputs.INSERT_RUN_INPUTS


def parallel_scan(spec: RunSpec, digest: bytes) -> StandIn:
    """One answer for every provider leg (`PARALLEL_SCAN`, whose prefix the
    prebuilt family's shares), which `parallel_answer_problems` refuses
    otherwise; and for a `parse` leg, the readers `PARSE_READER_CAP` says its
    leader ran short of the count, which `parse_reader_problems` holds it to,
    and a probed one's laps (`_windows`); and for an unstated row
    (`shapes.PARALLEL_UNSTATED`) what `unstated_problems` holds it to — a
    plain input's ceiling, settled width and laps at it, a compressed
    one's recommended count and nothing probed; and for a provider column's
    unstated row (`shapes.PARALLEL_SCAN_UNSTATED`) the answer and the
    `target_partitions` its session ran at, which `provider_unstated_problems`
    holds it to."""
    if spec.command == shapes.PARALLEL_UNSTATED:
        if spec.input not in ("control", *_RUN_INPUTS):
            return StandIn({"resolved_jobs": "12"})
        width = 4
        field = "insert_width" if spec.input in _RUN_INPUTS else "copy_width"
        return StandIn(
            {"resolved_jobs": str(shapes.PARALLEL_JOBS[-1])},
            windows=_windows(spec, width, digest),
            status={"ceiling": shapes.PARALLEL_JOBS[-1], field: width},
        )
    if spec.command.startswith("parse-jobs-"):
        jobs = int(spec.command.rpartition("-")[2])
        cap = shapes.PARSE_READER_CAP.get(spec.input, jobs)
        said = {} if cap >= jobs else {"arranged_jobs": str(cap), "arranged_asked": str(jobs)}
        return StandIn(said, windows=_windows(spec, jobs, digest))
    if not spec.command.startswith(shapes.PARALLEL_SCAN):
        return NOTHING
    session = (
        {"target_partitions": str(shapes.PARALLEL_JOBS[-1])}
        if spec.command == shapes.PARALLEL_SCAN_UNSTATED
        else {}
    )
    return StandIn(
        {
            "result_rows": "1",
            "result_first": "100",
            "result_digest": hashlib.sha256(shapes.PARALLEL_SCAN_SQL.encode()).hexdigest(),
            **session,
        }
    )


#: What each input's parse reports in `archive-entries`, its budgets left out:
#: **copied off runs, never invented**, so a check the program cannot meet
#: refuses the dry run. An archive's states no `resolved_jobs`, starting no scan.
_ARCHIVE_PARSES: dict[str, dict[str, str]] = {
    "control_fc_gz": {"cli_resolved_jobs": "4", "arranged_jobs": "1", "arranged_asked": "4"},
    "control_gz": {
        "resolved_jobs": "4",
        "cli_resolved_jobs": "4",
        "arranged_jobs": "1",
        "arranged_asked": "4",
        "first_pass_workers": "4",
    },
    "control_fc_zst": {"cli_resolved_jobs": "4", "arranged_jobs": "1", "arranged_asked": "4"},
    "control_zst": {
        "resolved_jobs": "4",
        "cli_resolved_jobs": "4",
        "arranged_jobs": "1",
        "arranged_asked": "4",
        "first_pass_workers": "1",
    },
}

#: The one row every query of `archive-entries` returns, under two headers.
ARCHIVE_ROW = (
    "814362,798206,798081,798176,798031,798230,798089,798128,"
    "798164,798195,798063,798242,798246,797970,798114,798173\n"
)


def archive_entries(spec: RunSpec, digest: bytes) -> StandIn:
    """What the figure's own runs reported: one answer for every query leg, the
    resident one's too, and each parse's lines by its input."""
    if spec.binary == "dfcli":
        return StandIn(
            {
                "result_rows": "1",
                "result_first": ARCHIVE_ROW.partition(",")[0],
                "result_digest": hashlib.sha256(ARCHIVE_ROW.encode()).hexdigest(),
            }
        )
    return StandIn(dict(_ARCHIVE_PARSES[spec.input]))


def _windows(spec: RunSpec, jobs: int, digest: bytes) -> list[dict]:
    """A probed leg's laps above one worker, at the width it states and
    its input's shape, the last holding its block's end, their times varied
    by the rep: what `probe_problems` holds a run to and the lap table
    reads. None for a serial rep or a leg not run under `PROBE_ENV`."""
    if spec.env != parsing.PROBE_ENV or jobs == shapes.PARALLEL_BASELINE:
        return []
    shape = "run" if spec.input in _RUN_INPUTS else "rows"
    piece = 8 * config.MIB
    return [
        {
            "shape": shape,
            "width": jobs,
            "pieces": jobs,
            "bytes": jobs * piece,
            "nanos": jobs * piece // 2 + digest[i % len(digest)] * 10_000,
            "closes": i == 11,
        }
        for i in range(12)
    ]


def pruning(spec: RunSpec, digest: bytes) -> StandIn:
    """What the query's own notes say: the pruning table divides by them and
    refuses a pruned leg that skipped nothing — or, for the filter its
    statistics cannot narrow, one that skipped anything, and a leg over a
    cache without statistics that consulted any."""
    if not spec.command.startswith(shapes.PRUNING_FAMILY):
        return NOTHING
    pruned = spec.command.endswith("-all")
    skipped = (
        0
        if spec.command.startswith(f"{shapes.PRUNING_FAMILY}{shapes.PRUNING_UNNARROWED}-")
        else 3060
    )
    return StandIn(
        {
            "rows_returned": "3000",
            **(
                {
                    "skipped_groups": str(skipped),
                    "groups": "3072",
                    "skipped_bytes": str(skipped * config.MIB),
                    "bytes": str(3072 * config.MIB),
                }
                if pruned
                else {}
            ),
        }
    )


def backfill(spec: RunSpec, digest: bytes) -> StandIn:
    """What a strict leg's check says it did: one block checked, the one the
    builder's default parse left unchecked in each input, and none
    re-gathered; the back-fill table refuses a leg that checked nothing."""
    if not spec.command.startswith(shapes.BACKFILL_FAMILY):
        return NOTHING
    return StandIn({"checked_blocks": "1"})


def first_parse_readers(spec: RunSpec, digest: bytes) -> StandIn:
    """What a trial of each file's parse reported (`runs/51.1-instrument/trial.log`),
    its budgets left out: the count on the CLI's line, on the scan's too for
    all but an archive, which starts none; and for a compressed file the first
    pass it opened, a gzip dump's alone inflating on its count, and the one
    reader its leader ran of those asked for."""
    if not spec.command.startswith(shapes.FIRST_PARSE_FAMILY):
        return NOTHING
    jobs = spec.command.removeprefix(shapes.FIRST_PARSE_FAMILY)
    archive = spec.input in {name for _, name, _ in inputs.ARCHIVE_TWINS}
    said = {"cli_resolved_jobs": jobs, **({} if archive else {"resolved_jobs": jobs})}
    if spec.input == "control":
        return StandIn(said)
    said["first_pass_workers"] = jobs if spec.input == "control_gz" else "1"
    return StandIn(said | ({} if jobs == "1" else {"arranged_jobs": "1", "arranged_asked": jobs}))


def gzip_first_pass(spec: RunSpec, digest: bytes) -> StandIn:
    """A resolution: the first-pass table refuses a leg whose run resolved
    another count, or a gzip leg that opened no first pass and a plain one
    that did."""
    if not spec.command.startswith(shapes.GZPASS_FAMILY):
        return NOTHING
    jobs = spec.command.removeprefix(shapes.GZPASS_FAMILY)
    return StandIn(
        {
            "resolved_jobs": jobs,
            **({} if spec.input == "control" else {"first_pass_workers": jobs}),
        }
    )


def cache_written(spec: RunSpec, digest: bytes) -> StandIn:
    """The repeat query's own count and notes: its table refuses a query that
    returned other than the rows asked for or pruned nothing."""
    if spec.command not in shapes.REPEAT_SHARES:
        return NOTHING
    asked = str(len(shapes.REPEAT_IDS))
    return StandIn({"rows_returned": asked, "groups": "1536", "skipped_groups": "1528"})


def frame_first_pass(spec: RunSpec, digest: bytes) -> StandIn:
    """A resolution and a started line: the frame table refuses a leg whose
    run resolved another count, a frame's leg that opened no serial first
    pass and the floor opening one."""
    if spec.command != shapes.FRAME_PASS:
        return NOTHING
    resolved = {"resolved_jobs": str(shapes.SWEEP_JOBS)}
    if spec.input == "control":
        return StandIn(resolved)
    return StandIn({**resolved, "first_pass_workers": "1"})


def strict_cell(jobs: str, billed: int) -> StandIn:
    """A parcel cell's strict parse as its figure must read it: its count, its
    bill, and a block checked (`figures.zstd_resident.strict_cell_problems`)."""
    return StandIn(
        {"cli_resolved_jobs": jobs, "cli_resolved_budget": str(billed), "checked_blocks": "1"}
    )


def gzip_resident(spec: RunSpec, digest: bytes) -> StandIn:
    """A resolution and its bill: the resident table refuses a leg whose run
    resolved another count or billed other than the mirror charges
    (`gzip_charge.gzip_leg_charge`), a first-pass leg that opened no first
    pass, and a parcel-path leg that did. Billed over the leg's nominal size,
    which a first pass's charge reads only for whether it is past one chunk;
    an indexed leg's strict parse over a parcel at the spacing."""
    if spec.command.startswith(shapes.GZRSS_PARCEL):
        jobs = spec.command.removeprefix(shapes.GZRSS_PARCEL)
        return strict_cell(jobs, gzip_charge.gzip_parcel_charge(gzip_charge.LIBRARY_GZIP_SPACING, int(jobs)))
    if not spec.command.startswith((shapes.GZRSS_FAMILY, shapes.GZRSS_DATA)):
        return NOTHING
    family = next(family for family in (shapes.GZRSS_FAMILY, shapes.GZRSS_DATA) if spec.command.startswith(family))
    kind = next(
        kind
        for leg, _, kind in shapes.GZIP_RSS_LEGS
        if leg == spec.input and shapes.GZIP_RSS_FAMILIES[kind] == family
    )
    jobs = spec.command.removeprefix(family)
    nominal = inputs.INPUTS[spec.input].nominal_bytes
    if nominal is None:
        raise ValueError(f"{spec.input} declares no nominal size to bill a dry run over")
    billed, _ = gzip_charge.gzip_leg_charge(kind, int(jobs), nominal)
    return StandIn(
        {
            "resolved_jobs": jobs,
            "resolved_budget": str(billed),
            **({"first_pass_workers": jobs} if kind in shapes.GZIP_PASS_KINDS else {}),
        }
    )


def zstd_resident(spec: RunSpec, digest: bytes) -> StandIn:
    """A resolution and its bill: the resident table refuses a first pass
    whose run resolved another count, billed other than the mirror's pass or
    opened no serial pass, a resumed pass resuming at no checkpoint or the
    frame's start, and a parcel cell whose run resolved another count,
    opened a pass, checked no block or billed a charge its file's counts
    solve to different parcels for, or at a binding share other than the
    default's at its count; and a cold query whose settle or replay
    billed other than the mirror's; and a cold query or resumed pass whose
    introspection run began a decode behind its frontier holding the one it
    left, or crossed fewer pallet ends than its leg names. A resumed pass
    resumes at the first checkpoint past the start and crosses its one of two
    decodes begun; a parcel cell, at either share, bills the mirror's charge
    over a parcel at its file's parcel spacing, one block checked; the cold query crosses the two pallet
    ends of `control` at the register's default size of the four decodes it
    begins (`runs/p18.12-probe/`), none holding another."""
    if not spec.command.startswith(
        (
            shapes.ZRSS_PASS,
            shapes.ZRSS_DATA,
            shapes.ZRSS_RESUMED,
            shapes.ZRSS_COLD,
            shapes.ZRSS_PARCEL,
            shapes.ZRSS_SHARE,
            shapes.ZRSS_LONG,
        )
    ):
        return NOTHING
    args = inputs.INPUTS[spec.input].args
    terms = frame_charge.frame_terms(args[args.index("--codec") + 1])
    if spec.command == shapes.ZRSS_COLD:
        return StandIn(
            {
                "resolved_jobs": "1",
                "resolved_budget": str(frame_charge.frame_first_pass_charge(1, terms.pass_bytes)),
                "first_pass_workers": "1",
                "cli_resolved_jobs": "1",
                "cli_resolved_budget": str(frame_charge.frame_cold_query_charge(terms.pass_bytes)),
            },
            instrument={
                "first_pass_behind_begun": "4",
                "first_pass_behind_begun_holding": "0",
                "first_pass_behind_crossed": "2",
            },
        )
    if spec.command in (shapes.ZRSS_PASS, shapes.ZRSS_RESUMED) or spec.command.startswith(shapes.ZRSS_DATA):
        jobs = (
            int(spec.command.removeprefix(shapes.ZRSS_DATA))
            if spec.command.startswith(shapes.ZRSS_DATA)
            else shapes.SWEEP_JOBS
        )
        return StandIn(
            {
                "resolved_jobs": str(jobs),
                "resolved_budget": str(
                    frame_charge.frame_first_pass_charge(
                        jobs, terms.pass_bytes, spec.command.startswith(shapes.ZRSS_DATA)
                    )
                ),
                "first_pass_workers": "1",
                **({"first_pass_checkpoint": str(shapes.ZRSS_STOPPED)} if spec.command == shapes.ZRSS_RESUMED else {}),
            },
            instrument=(
                {
                    "first_pass_behind_begun": "2",
                    "first_pass_behind_begun_holding": "0",
                    "first_pass_behind_crossed": "1",
                }
                if spec.command == shapes.ZRSS_RESUMED
                else {}
            ),
        )
    jobs = int(spec.command.rpartition("-")[2])
    return strict_cell(str(jobs), frame_charge.frame_parcel_charge(terms.parcel, terms.pallet_decode, jobs))


def long_line(spec: RunSpec, digest: bytes) -> StandIn:
    """An answer or a resolution: the figure refuses a query or filter leg
    answering other than its input's rows, and a parse leg resolving another
    count. A factor leg's report names a plan's factor, varied by the rep's
    bytes so the figure's largest is one kind's."""
    if not spec.command.startswith((shapes.LONG_RSS_FAMILY, shapes.LONG_FACTOR_FAMILY)):
        return NOTHING
    rest = spec.command.removeprefix(shapes.LONG_RSS_FAMILY).removeprefix(shapes.LONG_FACTOR_FAMILY)
    name, _, jobs = rest.rpartition("-") if "-" in rest else (rest, "", "")
    answer = str(inputs.long_line_answer(spec.input))
    reported = (
        {"result_rows": "1", "result_first": answer}
        if name == "query"
        else {"rows_returned": answer}
        if name == "filter"
        else {"resolved_jobs": jobs}
    )
    planned = (
        {"planned_factor": f"{1 + digest[4] % 9}/{2}"}
        if spec.command.startswith(shapes.LONG_FACTOR_FAMILY)
        else {}
    )
    return StandIn(reported, planned)


def gzip_spacing(spec: RunSpec, digest: bytes) -> StandIn:
    """An index: the spacing table divides by the pallet count, and refuses
    stages that disagree on it or a `starts` leg that began fewer pallets than
    it holds."""
    if not spec.command.startswith(shapes.GZSPACING_FAMILY):
        return NOTHING
    stage, _, mib = spec.command.removeprefix(shapes.GZSPACING_FAMILY).partition("-")
    pallets = -(-3 * config.GIB // (int(mib) * config.MIB))
    # M404: `gz_read`'s printed key "units" is its pallet count, kept until `gzseek-spacing`'s
    # next sitting renames it.
    return StandIn(
        {
            "units": str(pallets),
            "windows": str((pallets - 1) * 32 * 1024),
            **({"started": str(pallets)} if stage == "starts" else {}),
        }
    )


def xzseek(spec: RunSpec, digest: bytes) -> StandIn:
    """`bench`'s report: the build the leg names, saying what
    `image.XZSEEK_BUILDS` holds it to, and a whole read of a bench fixture,
    which every `xzseek-*` table holds a leg to."""
    if not spec.command.startswith(shapes.XZSEEK_FAMILY):
        return NOTHING
    build = image.XZSEEK_BUILDS[spec.binary.removeprefix("xzseek:")]
    plaintext = str(256 * config.MIB)
    return StandIn(
        {
            "shape": "read-all",
            "backend": spec.command.removeprefix(shapes.XZSEEK_FAMILY),
            "checks": build.checks,
            "decoder": build.decoder,
            "uncompressed": plaintext,
            "bytes": plaintext,
            "gated": "no",
        }
    )


def reserve(spec: RunSpec, digest: bytes) -> StandIn:
    """The flagless legs' resolution, whose limit is their axis: the count
    the flagless table fits over exists only in what a real run reports.
    Monotone in the limit, so the fit is well conditioned. The serial
    baseline reports the library's default budget, the mirror the table holds
    it to."""
    if spec.command == "parse-rss" and spec.memory is None:
        return StandIn(
            {"resolved_jobs": "1", "resolved_budget": str(memory_model.LIBRARY_DEFAULT_BUDGET)}
        )
    tokens = [token for token, _ in shapes.RESERVE_LIMITS]
    if spec.memory not in tokens:
        return NOTHING
    rank = 1 + tokens.index(spec.memory)
    return StandIn({"resolved_jobs": str(3 * rank), "resolved_budget": str(3 * rank * (65 << 20))})
