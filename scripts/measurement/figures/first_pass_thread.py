"""`first-pass-thread`: a zstd and an lz4 frame's first pass decoding on its reader's thread
against a thread ahead of it, at four devices."""

from __future__ import annotations

from typing import Mapping, Sequence
from typing import TYPE_CHECKING

from measurement import formatting
from measurement import inputs
from measurement import memory_model
from measurement import runspec
from measurement import shapes
from measurement.builds import leg_binaries
from measurement.figures import gzip_first_pass
from measurement.figures import prose

if TYPE_CHECKING:
    from measurement.timing import Session


FIGURE = "first-pass-thread"

#: Where each leg reads its file from, in the table's column order, with the
#: device each regime names: what the spec's "at more than one device" reads
#: (`docs/design/roadmap-P18-zstd.md`, "Which thread a serial pass decodes
#: on"), a read's wait being what a thread ahead may hide.
DEVICES: tuple[tuple[str, str], ...] = (
    ("warm-parallel", "tmpfs"),
    ("cold-nvme-parallel", "the NVMe"),
    ("cold-parallel", "the SATA SSD"),
    ("cold-hdd-parallel", "the HDD"),
)

#: The two builds, each by the decode it ships: the shipped binary decoding on
#: its reader's thread inside the read (`docs/design/decisions.md`, "D280"),
#: and `first-pass-lead`'s decoding ahead on a thread of the pass's own.
LEGS: tuple[tuple[str, str], ...] = (
    ("pgdt", "the reader's thread"),
    (leg_binaries.LEAD_BINARY, "a thread ahead"),
)

#: The control's count, where neither build's pass leads. **It is not the
#: builds' layout alone**: the lead's build charges every worker its pass or
#: a unit, the larger, at one worker too, where the shipped build charges the
#: pass, so a difference reads layout and a charge nothing spends
#: (`docs/design/roadmap-P18-zstd.md`, "Which thread a serial pass decodes on").
CONTROL_JOBS = shapes.FIRST_PASS_JOBS[0]

#: The counts a cell is read at, the lead's leg leading at each: two, its own
#: default, and four, the baseline. No count gives the builds one arrangement,
#: so each leg's budget is shown beside its cell.
CELL_JOBS = shapes.FIRST_PASS_JOBS[1:]

#: The floor the passes fall toward: the plain `parse` of `control`, read on
#: tmpfs at one worker.
FLOOR = runspec.RunSpec(
    "pgdt", "control", f"{shapes.FIRST_PASS_FAMILY}1", "warm-parallel",
    "plain `parse`, the scan's floor",
)  # fmt: skip

#: What one cell, a file at a device and a count, says, read before any
#: sitting (`lead_outcome`): **paired by rep, by `gzpass_beats`**,
#: `gzip-first-pass`'s rule, so the bar a leg clears is one the register
#: already holds.
LEAD_OUTCOMES: dict[str, str] = {
    "layout": "the two builds are not level at one worker, where neither pass leads: what "
    "differs there is their layout and the lead's unspent charge, which the cell reads "
    "too, so it says nothing",
    "ahead": "the thread ahead beats the reader's thread",
    "reader": "the reader's thread beats the thread ahead",
    "level": "neither beats the other",
}


def _spec(binary: str, name: str, jobs: int, regime: str) -> runspec.RunSpec:
    codec = dict(inputs.FRAME_INPUTS)[name]
    device = dict(DEVICES)[regime]
    leg = dict(LEGS)[binary]
    return runspec.RunSpec(
        binary, name, f"{shapes.FIRST_PASS_FAMILY}{jobs}", regime,
        f"{codec}, {device}, {leg}, {jobs}j",
    )  # fmt: skip


def first_pass_specs() -> list[runspec.RunSpec]:
    """Every leg, one sweep: the floor, then each file at each device, each
    count and each build."""
    return [FLOOR] + [
        _spec(binary, name, jobs, regime)
        for name, _ in inputs.FRAME_INPUTS
        for regime, _ in DEVICES
        for jobs in shapes.FIRST_PASS_JOBS
        for binary, _ in LEGS
    ]


def lead_outcome(
    reader_one: Sequence[float],
    ahead_one: Sequence[float],
    reader: Sequence[float],
    ahead: Sequence[float],
) -> str:
    """Which of `LEAD_OUTCOMES` one cell falls in: `layout` where the builds
    are not level at one worker on its file and device, and otherwise its
    count, the thread ahead against the reader's."""
    if not gzip_first_pass.gzpass_level(ahead_one, reader_one):
        return "layout"
    if gzip_first_pass.gzpass_beats(ahead, reader):
        return "ahead"
    if gzip_first_pass.gzpass_beats(reader, ahead):
        return "reader"
    return "level"


def lead_verdict(outcomes: Mapping[str, str]) -> str:
    """What the cells' outcomes, keyed by a cell's label, settle, by the
    spec's rule (`docs/design/roadmap-P18-zstd.md`, "Which thread a serial
    pass decodes on"): the thread ahead ships where it beats the reader's
    thread at a cell and is beaten at none, a level cell costing a core and a
    unit only where the allowance affords them; it is removed where it beats
    it at none; a cell each wins is the maintainer's. A cell the control
    confounds settles nothing, so neither does the figure: dropping it would
    weaken "is beaten at none" unannounced."""
    confounded = [cell for cell, o in outcomes.items() if o == "layout"]
    wins = [cell for cell, o in outcomes.items() if o == "ahead"]
    losses = [cell for cell, o in outcomes.items() if o == "reader"]
    if confounded:
        return (
            "**The figure settles nothing**: the two builds are not level at one worker for "
            f"{'; '.join(confounded)}, where neither pass leads, so each cell there reads their "
            "layout and the lead's unspent charge too."
        )
    if not wins:
        return (
            "**The reader's thread stands**: the thread ahead beats it nowhere, so it is "
            "removed and is the entry's `Rejected` line."
        )
    if not losses:
        return (
            f"**The thread ahead ships**: it beats the reader's thread at {'; '.join(wins)} and "
            "is beaten nowhere, and decoding on the reader's thread is the entry's `Rejected` "
            "line."
        )
    return (
        f"**The figure settles nothing**: the thread ahead beats the reader's thread at "
        f"{'; '.join(wins)} and is beaten at {'; '.join(losses)}, and nothing at run time "
        "tells the cells apart to choose the decode by; which ships is the maintainer's."
    )


def run_first_pass_thread(session: Session) -> str:
    """Wall clock of `pgdt parse` over `control` written as one zstd frame
    and as one lz4 frame, `pg_dump --compress`'s shapes — the first pass —
    off tmpfs and cold off the NVMe, the SATA SSD and the HDD, on the shipped
    build, whose pass decodes on its reader's thread inside its read, and on
    `first-pass-lead`'s, whose pass decodes ahead on a thread of its own;
    each at `FIRST_PASS_JOBS`; beside them the plain `parse` of `control`,
    the scan's floor.

    **What it reads is which thread ships** (`lead_verdict`), by a rule
    written before any reading: each file at each device at each of
    `CELL_JOBS` a cell, paired by rep. **The one-worker rows are the
    control**: neither build's pass leads there, so a difference is the two
    builds' layout (`measurements.md`, "Two builds of one source can differ
    by layout") and the lead's unspent charge, and a cell whose file and
    device are not level there settles nothing. Each leg's resolved budget
    is shown beside its cell, no count giving the builds one arrangement.

    **Every leg is checked against its own run**: the count each `scan
    started` line resolved must be the row's, every frame's leg must open a
    first pass, the floor none, and only the lead's legs at `CELL_JOBS` may
    say their pass decodes ahead; the shipped binary must not lead and the
    leg must (`ensure_lead_binary`)."""
    specs = first_pass_specs()
    to_sweep = [s for s in specs if not session.has(FIGURE, s)]
    if to_sweep and not session.cfg.dry_run and leg_binaries.binary_leads(session.cfg.bin_pgdt):
        raise RuntimeError(
            f"{FIGURE}: the shipped binary's first pass leads: it is the lead's build, and "
            "every reader's-thread row would read it"
        )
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
            continue
        if report.get("first_pass_workers") != "1":
            problems.append(f"{spec.label}: the frame opened no serial first pass")
        should_lead = spec.binary == leg_binaries.LEAD_BINARY and int(jobs) in CELL_JOBS
        if (report.get("first_pass_leads") == "1") != should_lead:
            problems.append(
                f"{spec.label}: its pass {'did not lead' if should_lead else 'led'} its reader"
            )
    if len({len(session.get(FIGURE, s)) for s in specs}) != 1:
        problems.append("the legs hold different numbers of reps, so they do not pair")
    if problems:
        raise RuntimeError(f"{FIGURE} cannot read its legs: " + "; ".join(problems))

    def at(binary: str, name: str, jobs: int, regime: str) -> list[float]:
        return session.get(FIGURE, _spec(binary, name, jobs, regime))

    plain = session.input_size("control", "warm-parallel")

    def cell(values: Sequence[float]) -> str:
        return f"{formatting.fmt_median_spread(values)} · {formatting.fmt_rate(plain, formatting.median(values))}"

    def budget(binary: str, name: str, jobs: int, regime: str) -> str:
        report = session.reported[_spec(binary, name, jobs, regime).key(FIGURE)]
        return formatting._fmt_budget_bytes(int(report["resolved_budget"]))

    columns = [(jobs, binary) for jobs in shapes.FIRST_PASS_JOBS for binary, _ in LEGS]
    rows = [
        [f"{codec}, {device}"]
        + [
            f"{cell(at(binary, name, jobs, regime))} · {budget(binary, name, jobs, regime)}"
            for jobs, binary in columns
        ]
        for name, codec in inputs.FRAME_INPUTS
        for regime, device in DEVICES
    ]
    table = formatting.md_table(
        ["File, device", *(f"{dict(LEGS)[binary]}, `{jobs}`" for jobs, binary in columns)], rows
    )

    def mark(a: Sequence[float], b: Sequence[float]) -> str:
        if gzip_first_pass.gzpass_beats(a, b):
            shown = "**beats**"
        else:
            shown = "beaten" if gzip_first_pass.gzpass_beats(b, a) else "level"
        diff = formatting.median([x - y for x, y in zip(a, b)])
        share = diff / min(formatting.median(a), formatting.median(b))
        return f"{shown} · faster in {gzip_first_pass.gzpass_wins(a, b)}/{len(a)} · {diff:+.3f} s, {share:+.1%}"

    reader, ahead = (binary for binary, _ in LEGS)
    outcomes: dict[str, str] = {}
    pair_rows = []
    for name, codec in inputs.FRAME_INPUTS:
        for regime, device in DEVICES:
            one = (at(reader, name, CONTROL_JOBS, regime), at(ahead, name, CONTROL_JOBS, regime))
            marks, said = [], []
            for jobs in CELL_JOBS:
                led = (at(reader, name, jobs, regime), at(ahead, name, jobs, regime))
                label = f"{codec}, {device}, `{jobs}`"
                outcomes[label] = lead_outcome(*one, *led)
                marks.append(mark(led[1], led[0]))
                said.append(f"**{outcomes[label]}**")
            pair_rows.append([f"{codec}, {device}", mark(one[1], one[0]), *marks, *said])
    pair_table = formatting.md_table(
        [
            "File, device",
            *(f"ahead against reader's, `{jobs}`" for jobs in shapes.FIRST_PASS_JOBS),
            *(f"Outcome, `{jobs}`" for jobs in CELL_JOBS),
        ],
        pair_rows,
    )

    files = "\n".join(
        f"- {codec}: `{name}`, {formatting._fmt_bytes(size)} compressed, {plain / size:.2f} : 1"
        for name, codec in inputs.FRAME_INPUTS
        for size in (session.input_size(name, "warm-parallel"),)
    )
    floor = session.get(FIGURE, FLOOR)
    n = len(floor)
    spared = max(n - gzip_first_pass.GZPASS_SPARED, n // 2 + 1)
    return (
        table
        + "\n\nEach entry is wall clock, the rate it implies per byte of `control`'s plaintext, "
        "and the budget the run resolved, the lead's build charging each worker a unit at "
        "every count, one included, where the shipped build charges a pass. "
        "Every leg is `pgdt parse` stating `--jobs` and "
        f"`--memory {memory_model.stated_allowance(shapes.GZPASS_BUDGET)}`, which affords the "
        "lead its unit, its first pass, no cache preceding it, in "
        f"{prose.container(session, 'which the stated allowance alone outgrows')}. The "
        "thread-ahead columns are a build of their own, the shipped build but for the lead "
        "(`pgdt --version` names it), so its layout differs too; at one worker neither pass "
        "leads, the control. The plain `parse` of `control` on tmpfs at one worker, the floor a pass falls "
        f"toward, read in the same sweep: {cell(floor)}.\n\n"
        + files
        + "\n\n**Paired by rep.** Every leg runs in each rep, the order reversed in the second "
        "half. A cell is a file at a device at a count past one. Each pair says whether the "
        "thread ahead beats the reader's thread — faster in at "
        f"least {spared} of {n} pairs, by a median paired difference over "
        f"{gzip_first_pass.GZPASS_MARGIN:.0%} of its own median, `gzip-first-pass`'s rule — is "
        "beaten, or is level, in how many pairs it was faster, and the median paired difference "
        "in seconds and as a share of the faster leg's median, negative where the thread ahead "
        "is faster (`lead_outcome`):\n\n"
        + pair_table
        + "\n\n"
        + lead_verdict(outcomes)
        + "\n\n"
        + prose._per_rep(FIGURE, session, specs)
    )
