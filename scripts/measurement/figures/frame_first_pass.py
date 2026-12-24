"""`frame-first-pass`: what a zstd or lz4 frame's first pass costs, at four
devices, beside the plain floor it falls toward."""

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


FIGURE = "frame-first-pass"

#: Where each leg reads its file from, in the table's row order, with the
#: device each regime names: a read's wait being what the pass's thread holds
#: (`docs/design/decisions.md`, "D295").
DEVICES: tuple[tuple[str, str], ...] = (
    ("warm-parallel", "tmpfs"),
    ("cold-nvme-parallel", "the NVMe"),
    ("cold-parallel", "the SATA SSD"),
    ("cold-hdd-parallel", "the HDD"),
)

#: The floor the passes fall toward: the plain `parse` of `control`, read on
#: tmpfs. Its share of a pass bounds the scan's, which D295's `Reopens` watches,
#: from above: its wall clock holds its own read of the plaintext too.
FLOOR = runspec.RunSpec(
    "pgdt", "control", shapes.FRAME_PASS, "warm-parallel", "plain `parse`, the scan's floor",
)  # fmt: skip


#: Why the container departs from the register's (`shapes.FRAME_PASS`).
_DEPARTURE = "which the stated allowance alone outgrows, the `first-pass-thread` record's"


def _spec(name: str, regime: str) -> runspec.RunSpec:
    codec = dict(inputs.FRAME_INPUTS)[name]
    device = dict(DEVICES)[regime]
    return runspec.RunSpec("pgdt", name, shapes.FRAME_PASS, regime, f"{codec}, {device}")


def frame_pass_specs() -> list[runspec.RunSpec]:
    """Every leg, one sweep: the floor, then each file at each device."""
    return [FLOOR] + [
        _spec(name, regime) for name, _ in inputs.FRAME_INPUTS for regime, _ in DEVICES
    ]


def leg_problems(specs: Sequence[runspec.RunSpec], reported: Mapping[str, Mapping[str, str]]) -> list[str]:
    """Why the legs did not run what their rows name, one line each: a parse
    that resolved another count than its shape states, a frame's leg that
    opened no serial first pass, or a floor that opened one."""
    problems = []
    for spec in specs:
        report = reported.get(spec.key(FIGURE), {})
        if report.get("resolved_jobs") != str(shapes.SWEEP_JOBS):
            problems.append(
                f"{spec.label}: the run resolved {report.get('resolved_jobs', 'no')} worker(s) "
                f"where the shape states {shapes.SWEEP_JOBS}"
            )
        if spec.input == "control":
            if "first_pass_workers" in report:
                problems.append(f"{spec.label}: a plain dump opened a first pass")
        elif report.get("first_pass_workers") != "1":
            problems.append(f"{spec.label}: the frame opened no serial first pass")
    return problems


def run_frame_first_pass(session: Session) -> str:
    """Wall clock of `pgdt parse` over `control` written as one zstd frame
    and as one lz4 frame, `pg_dump --compress`'s shapes — the first pass,
    decoding on its reader's own thread inside its read
    (`docs/design/decisions.md`, "D295") — off tmpfs and cold off the NVMe,
    the SATA SSD and the HDD, at the one worker a frame recommends; beside
    them the plain `parse` of `control`, the scan's floor, and its share of
    each pass.

    **Every leg is checked against its own run**: each `scan started` line
    must resolve one worker, every frame's leg must open a serial first pass,
    and the floor none. That a stated count past one leaves the pass serial
    is the frame determinism tests' (`crates/pgdt/tests/determinism.rs`)."""
    specs = frame_pass_specs()
    to_sweep = [s for s in specs if not session.has(FIGURE, s)]
    session.build_before_sweep(to_sweep)

    def check(legs: Sequence[runspec.RunSpec]) -> None:
        if problems := leg_problems(legs, session.reported):
            raise RuntimeError(f"{FIGURE} cannot read its legs: " + "; ".join(problems))

    session.sweep(FIGURE, to_sweep, session.cfg.reps(gzip_first_pass.GZPASS_REPS), check)
    check(specs)

    plain = session.input_size("control", "warm-parallel")
    floor = session.get(FIGURE, FLOOR)

    def cell(values: Sequence[float]) -> str:
        return f"{formatting.fmt_median_spread(values)} · {formatting.fmt_rate(plain, formatting.median(values))}"

    def row(name: str, codec: str, regime: str, device: str) -> list[str]:
        values = session.get(FIGURE, _spec(name, regime))
        share = formatting.median(floor) / formatting.median(values)
        return [f"{codec}, {device}", cell(values), f"{share:.1%}"]

    rows = [
        row(name, codec, regime, device)
        for name, codec in inputs.FRAME_INPUTS
        for regime, device in DEVICES
    ]
    table = formatting.md_table(["File, device", "First pass", "The floor's share"], rows)
    files = "\n".join(
        f"- {codec}: `{name}`, {formatting._fmt_bytes(size)} compressed, {plain / size:.2f} : 1"
        for name, codec in inputs.FRAME_INPUTS
        for size in (session.input_size(name, "warm-parallel"),)
    )
    return (
        table
        + "\n\nEach entry is wall clock and the rate it implies per byte of `control`'s plaintext; "
        "the floor's share is the plain `parse`'s median over the pass's, the most of the pass "
        "a thread ahead could take off its reader: the floor's wall clock holds its own read of "
        "the plaintext beside the scan, and a frame's decode stands in for that read. "
        "Every leg is `pgdt parse` stating "
        f"`--jobs {shapes.SWEEP_JOBS}` and "
        f"`--memory {memory_model.stated_allowance(shapes.GZPASS_BUDGET)}`, its first pass, no "
        f"cache preceding it, in {prose.container(session, _DEPARTURE)}. "
        "The plain `parse` of `control` on tmpfs, the floor a pass falls toward, read in the "
        f"same sweep: {cell(floor)}.\n\n"
        + files
        + "\n\n"
        + prose._per_rep(FIGURE, session, specs)
    )
