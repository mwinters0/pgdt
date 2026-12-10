"""`first-pass-thread`: a zstd and an lz4 frame's first pass, decoding on its
reader's own thread, at four devices."""

from __future__ import annotations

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


FIGURE = "first-pass-thread"

#: Where each leg reads its file from, in the table's column order, with the
#: device each regime names: a read's wait being what the pass's thread holds
#: (`docs/design/decisions.md`, "D295").
DEVICES: tuple[tuple[str, str], ...] = (
    ("warm-parallel", "tmpfs"),
    ("cold-nvme-parallel", "the NVMe"),
    ("cold-parallel", "the SATA SSD"),
    ("cold-hdd-parallel", "the HDD"),
)

#: The floor the passes fall toward: the plain `parse` of `control`, read on
#: tmpfs at one worker.
FLOOR = runspec.RunSpec(
    "pgdt", "control", f"{shapes.FIRST_PASS_FAMILY}1", "warm-parallel",
    "plain `parse`, the scan's floor",
)  # fmt: skip


def _spec(name: str, jobs: int, regime: str) -> runspec.RunSpec:
    codec = dict(inputs.FRAME_INPUTS)[name]
    device = dict(DEVICES)[regime]
    return runspec.RunSpec(
        "pgdt", name, f"{shapes.FIRST_PASS_FAMILY}{jobs}", regime, f"{codec}, {device}, {jobs}j",
    )  # fmt: skip


def first_pass_specs() -> list[runspec.RunSpec]:
    """Every leg, one sweep: the floor, then each file at each device and
    each count."""
    return [FLOOR] + [
        _spec(name, jobs, regime)
        for name, _ in inputs.FRAME_INPUTS
        for regime, _ in DEVICES
        for jobs in shapes.FIRST_PASS_JOBS
    ]


def run_first_pass_thread(session: Session) -> str:
    """Wall clock of `pgdt parse` over `control` written as one zstd frame
    and as one lz4 frame, `pg_dump --compress`'s shapes — the first pass,
    decoding on its reader's own thread inside its read
    (`docs/design/decisions.md`, "D295") — off tmpfs
    and cold off the NVMe, the SATA SSD and the HDD, each at
    `FIRST_PASS_JOBS`; beside them the plain `parse` of `control`, the
    scan's floor.

    **Every leg is checked against its own run**: the count each `scan
    started` line resolved must be the row's, every frame's leg must open a
    serial first pass, and the floor none."""
    specs = first_pass_specs()
    to_sweep = [s for s in specs if not session.has(FIGURE, s)]
    session.build_before_sweep(to_sweep)
    session.sweep(FIGURE, to_sweep, session.cfg.reps(gzip_first_pass.GZPASS_REPS))

    problems = []
    for spec in specs:
        report = session.reported.get(spec.key(FIGURE), {})
        jobs = spec.command.removeprefix(shapes.FIRST_PASS_FAMILY)
        if report.get("resolved_jobs") != jobs:
            problems.append(
                f"{spec.label}: the run resolved {report.get('resolved_jobs', 'no')} worker(s) "
                f"where the row states {jobs}"
            )
        if spec.input == "control":
            if "first_pass_workers" in report:
                problems.append(f"{spec.label}: a plain dump opened a first pass")
        elif report.get("first_pass_workers") != "1":
            problems.append(f"{spec.label}: the frame opened no serial first pass")
    if problems:
        raise RuntimeError(f"{FIGURE} cannot read its legs: " + "; ".join(problems))

    plain = session.input_size("control", "warm-parallel")

    def cell(values: Sequence[float]) -> str:
        return f"{formatting.fmt_median_spread(values)} · {formatting.fmt_rate(plain, formatting.median(values))}"

    def entry(name: str, jobs: int, regime: str) -> str:
        spec = _spec(name, jobs, regime)
        budget = int(session.reported[spec.key(FIGURE)]["resolved_budget"])
        return f"{cell(session.get(FIGURE, spec))} · {formatting._fmt_budget_bytes(budget)}"

    rows = [
        [f"{codec}, {device}"] + [entry(name, jobs, regime) for jobs in shapes.FIRST_PASS_JOBS]
        for name, codec in inputs.FRAME_INPUTS
        for regime, device in DEVICES
    ]
    table = formatting.md_table(
        ["File, device", *(f"`{jobs}`" for jobs in shapes.FIRST_PASS_JOBS)], rows
    )
    files = "\n".join(
        f"- {codec}: `{name}`, {formatting._fmt_bytes(size)} compressed, {plain / size:.2f} : 1"
        for name, codec in inputs.FRAME_INPUTS
        for size in (session.input_size(name, "warm-parallel"),)
    )
    return (
        table
        + "\n\nEach entry is wall clock, the rate it implies per byte of `control`'s plaintext, "
        "and the budget the run resolved. Every leg is `pgdt parse` stating `--jobs` and "
        f"`--memory {memory_model.stated_allowance(shapes.GZPASS_BUDGET)}`, its first pass, no "
        f"cache preceding it, in {prose.container(session, 'which the stated allowance alone outgrows')}. "
        "A frame's pass runs nothing ahead of its frontier, so a count past one re-carves memory "
        "alone. The plain `parse` of `control` on tmpfs at one worker, the floor a "
        f"pass falls toward, read in the same sweep: {cell(session.get(FIGURE, FLOOR))}.\n\n"
        + files
        + "\n\n"
        + prose._per_rep(FIGURE, session, specs)
    )
