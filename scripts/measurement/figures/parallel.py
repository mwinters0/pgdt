"""`parallel-scan-throughput` and `parallel-peak-rss`: a parallel scan's rate and resident set by
worker count."""

from __future__ import annotations

import math
from typing import Mapping
from typing import Sequence
from typing import TYPE_CHECKING

import generate_perf_data as perf

from measurement import formatting
from measurement import gating
from measurement import memory_model
from measurement import parsing
from measurement import runspec
from measurement import shapes
from measurement import staging
from measurement.figures import gate_table
from measurement.figures import prose

if TYPE_CHECKING:
    from measurement.timing import Session


#: The throughput figure's id, which its legs' readings are keyed under.
FIGURE = "parallel-scan-throughput"

#: The counts `parallel-scan-throughput`'s cold legs are taken at, on every
#: device, but for `PARALLEL_COLD_EVERY_COUNT`'s: the first three of
#: `PARALLEL_JOBS`. **The regime test admits no more on them**
#: (`measurements.md`, "Scan throughput by input shape"): the warm typed
#: scan's demand approaches the NVMe's floor at two partitions and passes it
#: at four, and an `INSERT` run's `parse` passes the SATA floor by four, so
#: every row above four would read the device a second time. The HDD is read
#: at the same counts, a split's seeks being what it asks about rather than a
#: demand near its floor.
PARALLEL_COLD_JOBS: tuple[int, ...] = (1, 2, 4)

#: The cold columns read at every `PARALLEL_JOBS` count, as an input, a
#: family and a regime: **the NVMe's `INSERT` run `parse`**, whose warm
#: column climbs past four and whose demand the regime test admits on the
#: NVMe past four (`measurements.md`, "Scan throughput by input shape"), so
#: the column's best stated row, which its unstated row is held to
#: (`held_to`), is a width the probe can reach rather than a cap the axis
#: set (`measurements.md`, "The apparatus"). *Rejected:* every cold
#: column at every count, which the regime test admits nowhere else.
PARALLEL_COLD_EVERY_COUNT: tuple[tuple[str, str, str], ...] = (
    ("insert_run", "parse", "cold-nvme-parallel"),
)


def cold_jobs(inp: str, family: str, regime: str) -> tuple[int, ...]:
    """The counts a cold column is read at: every `PARALLEL_JOBS` count for
    one in `PARALLEL_COLD_EVERY_COUNT`, `PARALLEL_COLD_JOBS` for the rest."""
    if (inp, family, regime) in PARALLEL_COLD_EVERY_COUNT:
        return shapes.PARALLEL_JOBS
    return PARALLEL_COLD_JOBS


#: The sub-stream count a provider leg of `parallel-scan-throughput` actually
#: gets from `PARALLEL_BUDGET`, keyed by input — `worker_count`'s
#: `WorkerMemory::affords`, reached through the scan budget's draw
#: (`crates/datafusion-pgdump/src/table.rs`, `scan`) — **for the legs
#: a budget clamp reaches at all**. A leg absent from this dict is one the
#: budget never clamps inside `PARALLEL_JOBS`, and it carries no per-cell
#: annotation, there being nothing to say.
#:
#: **The divisor is per source, not universal.** `plan_partitions` adds the
#: held batch's `max_source_span` only where the source retains by the read
#: chunk (`pgdt_io::RetainedUnit`); a parcel-decoding `CompressedFileSource` retains by the
#: partition, whose decoded parcels `partition_bytes` has already charged, so its
#: per-reader term is what one reader of it holds and nothing more.
#:
#: **A span is spent before a count is cut.** `plan_partitions` narrows the
#: held batch's span to what the budget leaves once the readers asked for are
#: paid for, stopping at one *announced* read chunk — `ReadOptions::chunk_size_bytes`
#: (`docs/design/decisions.md`, "D84"), which no leg here states, so the shipped
#: default — so a plain leg's count is solved against that narrowed span and
#: not against the shipped 64 MiB ceiling.
#:
#: **Hand-computed, not derived from a mirrored formula.** A Python
#: reimplementation of `worker_count`/`plan_partitions` would be a second
#: authority on the library's own arithmetic and go stale silently the moment
#: either constant moves; a hardcoded value, like `PARALLEL_JOBS`'s literal 4
#: for `POOL_DEPTH`, is checked by hand against the source once and is exactly
#: as good until the constants it was checked against move, at which point the
#: figure is stale on the paths already in its `depends`.
#:  `.xz`:   `24 MiB` parcel (`control_xz`'s block size, the one being decoded
#:           and then retained) + `1 MiB` chunk buffer + `9,471,776 B` of
#:           decoder (an 8 MiB dictionary, the 1 MiB input chunk and
#:           `liblzma`'s own 34,592 B of state) = `34.03 MiB` a reader, the
#:           span not charged, plus a `24 MiB` parcel of the shared retention
#:           list for every reader past the first. The count is solved
#:           against `margin_allowance` less what the allocator retains, which
#:           binds here — `1,369.6 MiB` against a `2,048 MiB` cap — so
#:           `floor((1369.6 + 24) / 58.03) = 24`, the top of `PARALLEL_JOBS`
#:           and no more, so no entry.
#:  plain:   a reader costs the `1 MiB` chunk it holds
#:           (`LocalFileSource::default_worker_memory`,
#:           `docs/design/decisions.md`, "D163"), solved against the stated
#:           `PARALLEL_BUDGET`'s cap and margin as the `.xz` count is, the
#:           span rising into what that leaves ("D84"): every worker asked for
#:           is seated, so no entry.
QUERY_SUBSTREAM_CAP: dict[str, int] = {}

# -- what a second scan worker buys -----------------------------------------

#: The four legs of `parallel-scan-throughput`, in the table's column order:
#: an input, the command family whose `-jobs-<n>` shapes it is run under, and
#: the caption the column carries.
#:
#: **Two axes crossed, both of which the phase argues about separately.**
#: Plain against `.xz` is whether there is a decoder in front of the scan;
#: `parse` against a typed scan is discovery against extraction. The rule
#: the design argues from is one line over those two — *parallelize what is CPU-bound*
#: (`docs/design/decisions.md`, "D25").
#: A table missing a column cannot check that rule; it would confirm whichever
#: half it kept.
#:
#: **The extraction legs run the provider, not `pgdt query`**
#: (`PARALLEL_SCAN`): `pgdt query`'s in-order merge reads one sub-stream at a
#: time past its first round (`KD57`), so a column of it times the merge
#: rather than the library's sub-streams, which DataFusion polls together.
PARALLEL_LEGS: tuple[tuple[str, str, str], ...] = (
    ("control", "parse", "Plain, `parse`"),
    ("control", shapes.PARALLEL_SCAN, "Plain, typed provider scan"),
    ("control_xz", "parse", "`.xz`, `parse`"),
    ("control_xz", shapes.PARALLEL_SCAN, "`.xz`, typed provider scan"),
)

#: The input whose byte count a leg's rate is per.
#:
#: **A compressed leg's rate is per *plaintext* byte, and the plaintext is a
#: registered input.** `control_xz` is a compression of `control`, so the
#: plaintext volume is `control`'s own size exactly — no instrument has to
#: report it and no seek table has to be read, which is the one thing
#: `xz-decode-scaling` could not do (its koji leg is a prefix of a file nothing
#: here generates). Dividing by the *compressed* size instead would state a rate
#: five times too low under a heading that reads like the plain one's.
PARALLEL_PLAINTEXT: dict[str, str] = {
    "control": "control",
    "control_xz": "control",
    "insert_run": "insert_run",
}

#: `parallel-scan-throughput`'s fifth column: `pgdt parse` over the `INSERT`
#: shape, whose run the leader reads in pieces at any `--jobs` above one
#: (`docs/design/decisions.md`, "D199"). **A third input, not a third axis**:
#: it crosses neither of `PARALLEL_LEGS`' two, being plain and a `parse`, and
#: is read against its own one-job row like every leg. It is
#: `scan-throughput-warm`'s `INSERT` row under a stated count, so that figure
#: and its siblings keep reading a run serially (`shapes.SWEEP_JOBS`).
PARALLEL_INSERT_LEG: tuple[str, str, str] = ("insert_run", "parse", "`INSERT` run, `parse`")

#: Every warm leg, in the table's column order.
PARALLEL_WARM_LEGS: tuple[tuple[str, str, str], ...] = (*PARALLEL_LEGS, PARALLEL_INSERT_LEG)

#: `parallel-scan-throughput`'s cold columns, every rep cold off a device at
#: `cold_jobs`'s counts, each with the regime naming its device: **the legs
#: the regime test admits on a real device** (`measurements.md`, "Scan
#: throughput by input shape"), and the HDD's. A compressed leg never reaches
#: either SSD's floor and a `COPY` block's `parse` is past both at one worker;
#: the plain typed provider scan approaches the NVMe's floor from below, and
#: an `INSERT` run's `parse` the NVMe's and the SATA SSD's. **On the HDD a
#: split's seeks between its pieces could lose to one reader**, which a
#: default splitting a run would reach (`decisions.md`, "D201"), and which the provider's default reaches over a plain file: it
#: asks for the session's `target_partitions` on any device (`KD112`), so
#: the HDD's provider column is read at its stated counts and at that
#: (`PROVIDER_UNSTATED`). The provider's cache is built ahead of the sweep
#: (`PARALLEL_SCAN_PREBUILT`); a `parse` reads the dump alone.
#:
#: **A `COPY` block's `parse` is read cold on every device for the probe's
#: laps, not for a gain**: it is past every device's floor at one worker,
#: so what its column reads is what a width's laps vary by on a
#: device-bound read, the noise the probe's margin must beat there
#: (`decisions.md`, "D202").
PARALLEL_COLD_LEGS: tuple[tuple[str, str, str, str], ...] = (
    (
        "control",
        shapes.PARALLEL_SCAN_PREBUILT,
        "Plain, typed provider scan, cold on the NVMe",
        "cold-nvme-parallel",
    ),
    ("control", "parse", "Plain, `parse`, cold on the NVMe", "cold-nvme-parallel"),
    ("insert_run", "parse", "`INSERT` run, `parse`, cold on the NVMe", "cold-nvme-parallel"),
    ("control", "parse", "Plain, `parse`, cold on the SATA SSD", "cold-parallel"),
    ("insert_run", "parse", "`INSERT` run, `parse`, cold on the SATA SSD", "cold-parallel"),
    (
        "control",
        shapes.PARALLEL_SCAN_PREBUILT,
        "Plain, typed provider scan, cold on the HDD",
        "cold-hdd-parallel",
    ),
    ("control", "parse", "Plain, `parse`, cold on the HDD", "cold-hdd-parallel"),
    ("insert_run", "parse", "`INSERT` run, `parse`, cold on the HDD", "cold-hdd-parallel"),
)

#: The provider columns, as an input and a regime, read at the session's own
#: `target_partitions` beside their stated rows (`shapes.PARALLEL_SCAN_UNSTATED`):
#: **the HDD's alone**, `KD112`'s reading — whether the split a provider
#: plans over a plain file by the session's count loses on a rotational
#: device to one sub-stream. *Rejected:* every
#: provider column, the warm and the NVMe's split reading a gain at their
#: stated counts and nothing deciding on their default.
PROVIDER_UNSTATED: tuple[tuple[str, str], ...] = (("control", "cold-hdd-parallel"),)

#: Each row stating no count, and the family of the stated rows its column
#: reads.
UNSTATED_FAMILIES: dict[str, str] = {
    shapes.PARALLEL_UNSTATED: "parse",
    shapes.PARALLEL_SCAN_UNSTATED: shapes.PARALLEL_SCAN_PREBUILT,
}

#: The inputs whose stated `parse` rows run under `parsing.PROBE_ENV`, every
#: rep's laps kept (`Session.windows`): **the plain ones, the probe
#: steering a plain source alone** (`decisions.md`, "D2"). A `.xz` leg's stated rows run without it, its laps being no
#: constant's evidence; every `parse` column's unstated row runs under it,
#: the provider's under none (`_unstated_specs`).
PROBED_INPUTS: tuple[str, ...] = ("control", "insert_run")

#: The shape each probed input's laps carry (`Probe`'s `Shape`): a
#: `COPY` block's rows, or an `INSERT` run's tuples.
PROBED_SHAPES: dict[str, str] = {"control": "rows", "insert_run": "run"}

#: How many consecutive laps the lap table reads a rate over, the
#: spans a step's mean could be taken across: each is set against the span
#: before it in its block at the same width, later over earlier, so what a
#: cell reads is how far a later span of one width reads from an earlier
#: one, the margin a wider span must clear and the drift along a pass. No
#: longer span: at the widest width a block holds too few laps to pair two
#: such spans more than once.
PROBE_SPANS: tuple[int, ...] = (1, 2, 4)

#: `pgdt_mapping`'s `interior::width::PROBE_SPAN`, mirrored: the laps the
#: probe reads a width's rate over, so the span of `PROBE_SPANS` its margin
#: is judged at (`margin_table`).
PROBE_SPAN: int = 4

#: `pgdt_mapping`'s `interior::width::PROBE_MARGIN`, mirrored: what a wider
#: width's rate must pass the kept one's by, read once off this figure's lap
#: table and judged by every sitting of it since (`margin_table`;
#: `docs/design/decisions.md`, "D202").
PROBE_MARGIN: float = 1.33

#: The regime every warm column is read in.
WARM = "warm-parallel"

#: Each device a cold column reads, as its floor's label names it.
DEVICES: dict[str, str] = {
    "cold-nvme-parallel": "the NVMe",
    "cold-parallel": "the SATA SSD",
    "cold-hdd-parallel": "the HDD",
}

#: What a cold column's input is called in its floor's label.
FLOOR_INPUTS: dict[str, str] = {"control": "`COPY` block", "insert_run": "`INSERT` run"}

#: The field of `scan complete` naming the width each probed shape settled at
#: (`parsing.parse_probe_status`).
SETTLED_FIELDS: dict[str, str] = {"rows": "copy_width", "run": "insert_width"}

def _parse_columns() -> list[tuple[str, str, str]]:
    """Every `parse` column, warm and cold, as its input, caption and regime:
    **the columns `shapes.PARALLEL_UNSTATED`'s row is read in**
    (`measurements.md`, "The apparatus"). The `.xz` column among
    them, its source recommending D2's count rather than a ceiling."""
    return [(inp, label, WARM) for inp, family, label in PARALLEL_WARM_LEGS if family == "parse"] + [
        (inp, label, regime) for inp, family, label, regime in PARALLEL_COLD_LEGS if family == "parse"
    ]


def _unstated_specs() -> list[runspec.RunSpec]:
    """Each `parse` column's row stating no `--jobs`, every one under
    `parsing.PROBE_ENV`: a plain input's to keep what its probe read, and a
    compressed one's so the session keeps what it said it chose, which is
    held to saying no ceiling (`unstated_problems`). The compressed one's env
    is no confound against its stated rows, nothing probing there to emit a
    line. *Rejected:* a status kept for every unstated row whatever its env,
    a second rule for which legs keep one; and the `.xz` row dropped, the one
    reading of D2's compressed count against its column.

    Then each `PROVIDER_UNSTATED` column's row stating no
    `target_partitions`, under no env, the provider saying nothing a probe
    would; it is held to having said the count it ran at
    (`provider_unstated_problems`)."""
    return [
        runspec.RunSpec(
            "pgdt", inp, shapes.PARALLEL_UNSTATED, regime, f"{label}, unstated", env=parsing.PROBE_ENV
        )
        for inp, label, regime in _parse_columns()
    ] + [
        runspec.RunSpec("dfcli", inp, shapes.PARALLEL_SCAN_UNSTATED, regime, f"{label}, unstated")
        for inp, family, label, regime in PARALLEL_COLD_LEGS
        if family == shapes.PARALLEL_SCAN_PREBUILT and (inp, regime) in PROVIDER_UNSTATED
    ]


def _floor_specs() -> list[runspec.RunSpec]:
    """**Each cold column's floor, read in its own sitting**: `dd` over the
    column's file on its device, once for each file and device the cold
    columns read. A floor from another sitting reads another copy of the file
    under another machine state, and on the HDD the file's layout on the
    platter is part of what the floor is; so a cold cell is set against the
    `dd` beside it, never against `scan-throughput-*`'s."""
    pairs = dict.fromkeys((inp, regime) for inp, _, _, regime in PARALLEL_COLD_LEGS)
    return [
        runspec.RunSpec(
            "none", inp, "dd", regime, f"`dd` → `/dev/null`, {FLOOR_INPUTS[inp]}, {DEVICES[regime]}"
        )
        for inp, regime in pairs
    ]


def _unit(family: str) -> str:
    """A row label's unit: partitions for a provider leg, jobs for `parse`."""
    return "p" if family.startswith(shapes.PARALLEL_SCAN) else "j"


def _parallel_specs() -> list[runspec.RunSpec]:
    def spec(inp: str, family: str, label: str, regime: str, jobs: int) -> runspec.RunSpec:
        binary = "dfcli" if family.startswith(shapes.PARALLEL_SCAN) else "pgdt"
        probed = family == "parse" and inp in PROBED_INPUTS
        return runspec.RunSpec(
            binary,
            inp,
            f"{family}-jobs-{jobs}",
            regime,
            f"{label}, {jobs}{_unit(family)}",
            env=parsing.PROBE_ENV if probed else None,
        )

    return [
        spec(inp, family, label, WARM, jobs)
        for inp, family, label in PARALLEL_WARM_LEGS
        for jobs in shapes.PARALLEL_JOBS
    ] + [
        spec(inp, family, label, regime, jobs)
        for inp, family, label, regime in PARALLEL_COLD_LEGS
        for jobs in cold_jobs(inp, family, regime)
    ] + _unstated_specs() + _floor_specs()


def parse_reader_problems(
    specs: Sequence[runspec.RunSpec], reported: Mapping[str, Mapping[str, str]]
) -> list[str]:
    """Why a `parse` leg of `parallel-scan-throughput` did not run the readers
    its cells state, keyed by each spec's `RunSpec.key`.

    **A row above its input's `shapes.PARSE_READER_CAP` must say `scan
    arrangement` at the cap**, asked its own count; **every other `parse` row must say
    nothing**, its leader having run every reader asked for. So the
    hand-computed cap is held to what each row's last rep said, the report
    kept once a row (`timing`'s `reported`), and a cell states no count that
    rep contradicted."""
    bad = []
    for spec in specs:
        if spec.binary != "pgdt" or spec.command == shapes.PARALLEL_UNSTATED:
            continue
        jobs = int(spec.command.rpartition("-jobs-")[2])
        want = min(jobs, shapes.PARSE_READER_CAP.get(spec.input, jobs))
        said = reported.get(spec.key(FIGURE), {})
        got = (said.get("arranged_jobs"), said.get("arranged_asked"))
        expected = (str(want), str(jobs)) if want < jobs else (None, None)
        if got != expected:
            ran = "every reader asked for" if got == (None, None) else f"{got[0]} of {got[1]}"
            bad.append(f"{spec.label}: the leader ran {ran}, where the cells state {want}")
    return bad


def probe_problems(
    specs: Sequence[runspec.RunSpec],
    windows: Mapping[str, Sequence[Sequence[Mapping]]],
    figure: str = FIGURE,
    probed: Mapping[str, str] = PROBED_SHAPES,
) -> list[str]:
    """Why a probed `parse` leg's laps are not the instrument its table
    reads, keyed by each spec's `RunSpec.key` under `figure`, each input's
    shape read off `probed`.

    **Every rep of a leg above one worker must say laps, each at the
    width its `--jobs` states and of its input's shape**, the probe measuring
    and never steering at a stated count; **a one-worker rep must say
    none**, a serial pass cutting no lap. A rep with none above one is the
    environment not reaching the run, or no block cut; a lap at another
    width is a probe steering, or a row labelled with a count it did not
    run."""
    bad = []
    for spec in specs:
        if spec.env != parsing.PROBE_ENV or spec.command == shapes.PARALLEL_UNSTATED:
            continue
        jobs = int(spec.command.rpartition("-jobs-")[2])
        reps = windows.get(spec.key(figure))
        if not reps:
            bad.append(f"{spec.label}: no rep's laps were kept")
            continue
        for i, rep in enumerate(reps, 1):
            if jobs == shapes.PARALLEL_BASELINE:
                if rep:
                    bad.append(f"{spec.label}, rep {i}: a serial pass said {len(rep)} laps")
                continue
            if not rep:
                bad.append(f"{spec.label}, rep {i}: said no lap")
            widths = {w["width"] for w in rep} - {jobs}
            if widths:
                bad.append(f"{spec.label}, rep {i}: laps at widths {sorted(widths)}")
            shapes_said = {w["shape"] for w in rep} - {probed[spec.input]}
            if shapes_said:
                bad.append(f"{spec.label}, rep {i}: laps of shape {sorted(shapes_said)}")
    return bad


def unstated_problems(
    specs: Sequence[runspec.RunSpec],
    statuses: Mapping[str, Sequence[Mapping[str, int]]],
    windows: Mapping[str, Sequence[Sequence[Mapping]]],
    figure: str = FIGURE,
    probed: Mapping[str, str] = PROBED_SHAPES,
) -> list[str]:
    """Why a `parse` column's unstated row did not read what the default
    reads, keyed by each spec's `RunSpec.key` under `figure`, an input
    `probed` gives a shape read as plain and any other as compressed.

    **Every rep over a plain input must say its ceiling and the width its
    input's shape settled at, no wider than the ceiling, and every lap it
    measured of that shape and no wider**: the pass probed, climbing from
    one (`docs/design/decisions.md`, "D201"). **Every rep over a compressed
    input must say neither**, its source recommending D2's count and nothing
    probing (`docs/design/decisions.md`, "D2"). A plain rep saying no ceiling
    read a fixed count under a row saying the default, and a cell is never
    read off it."""
    bad = []
    for spec in specs:
        if spec.command != shapes.PARALLEL_UNSTATED:
            continue
        key = spec.key(figure)
        reps = statuses.get(key)
        if not reps:
            bad.append(f"{spec.label}: no rep's status was kept")
            continue
        shape = probed.get(spec.input)
        for i, status in enumerate(reps, 1):
            if shape is None:
                if status:
                    bad.append(f"{spec.label}, rep {i}: a compressed source's pass said {dict(status)}")
                continue
            ceiling, settled = status.get("ceiling"), status.get(SETTLED_FIELDS[shape])
            if ceiling is None:
                bad.append(f"{spec.label}, rep {i}: said no ceiling, so it did not probe")
                continue
            if settled is None or not 1 <= settled <= ceiling:
                bad.append(f"{spec.label}, rep {i}: settled at {settled} under a ceiling of {ceiling}")
            rep_windows = windows.get(key, [])[i - 1 : i] or [[]]
            if {w["shape"] for w in rep_windows[0]} - {shape}:
                bad.append(f"{spec.label}, rep {i}: laps of another shape than {shape!r}")
            if any(w["width"] > ceiling for w in rep_windows[0]):
                bad.append(f"{spec.label}, rep {i}: a lap wider than its ceiling of {ceiling}")
    return bad


def provider_unstated_problems(
    specs: Sequence[runspec.RunSpec], reported: Mapping[str, Mapping[str, str]]
) -> list[str]:
    """Why a provider column's unstated row did not say the count it ran at,
    keyed by each spec's `RunSpec.key`: **every such row must say a
    `target_partitions` of at least one**, a fresh session's `SHOW` in its
    container after the timer (`shapes.TARGET_PARTITIONS_ANSWER`), its last
    rep's standing for every rep's (`timing`'s `reported`), so its cell states the count
    the default asked for rather than the harness's guess at it."""
    bad = []
    for spec in specs:
        if spec.command != shapes.PARALLEL_SCAN_UNSTATED:
            continue
        said = reported.get(spec.key(FIGURE), {}).get("target_partitions", "")
        if not said.isdigit() or int(said) < 1:
            bad.append(f"{spec.label}: said no `target_partitions` it ran at ({said!r})")
    return bad


def held_to(stated: Mapping[int, Sequence[float]], got: Sequence[float], unit: str = "j") -> str:
    """An unstated cell held to its column's best stated row, the one of
    least median wall, every column's alike (`measurements.md`, "The
    apparatus"): **one way**. Its median within that row's range of
    reps, or faster than it — said, unbolded, no verdict against the default
    — or slower than it, the one verdict counting against the default, said
    with by how much. Never refusing: the reading is what `KD9`'s narrowing
    is read off. *Rejected:* two-sided, a default beating every stated row
    then read like a loss; a tolerance past the range, a picked constant as
    the probe's margin was refused one; a device's own reference row, the
    HDD's one-worker row, which keys the verdict on a device the default
    cannot tell (`docs/design/decisions.md`, "D10"). `unit` is the row
    label's, `j` or a provider column's `p`."""
    ref = min(stated, key=lambda jobs: (formatting.median(stated[jobs]), jobs))
    values, median = stated[ref], formatting.median(got)
    ratio = median / formatting.median(values)
    if median > max(values):
        return f"**slower than {ref}{unit}'s range**, {ratio:.2f}× its median"
    if median < min(values):
        return f"faster than {ref}{unit}'s range, {ratio:.2f}× its median"
    return f"within {ref}{unit}'s range"


def choice(
    inp: str,
    family: str,
    statuses: Sequence[Mapping[str, int]],
    said: Mapping[str, str],
    probed: Mapping[str, str] = PROBED_SHAPES,
) -> str:
    """What an unstated row's run said it chose: a provider column's
    session `target_partitions`, a plain input's ceiling and each rep's
    settled width, alike or in rep order, or a compressed input's
    recommended count off its `scan started` line; plain an input `probed`
    gives a shape."""
    if family != "parse":
        return f"{said.get('target_partitions', '?')}p, the session's"
    shape = probed.get(inp)
    if shape is None:
        return f"{said.get('resolved_jobs', '?')}j recommended"
    ceilings = sorted({s["ceiling"] for s in statuses})
    widths = [str(s[SETTLED_FIELDS[shape]]) for s in statuses]
    settled = widths[0] if len(set(widths)) == 1 else "/".join(widths)
    return f"ceiling {'/'.join(map(str, ceilings))}, settled at {settled}"


def _quantile(values: Sequence[float], p: float) -> float:
    """The nearest-rank `p` quantile: a value the readings hold, never an
    interpolation between two."""
    ordered = sorted(values)
    return ordered[max(0, math.ceil(p * len(ordered)) - 1)]


def _blocks(rep: Sequence[Mapping]) -> list[list[Mapping]]:
    """A rep's laps cut into its blocks', in order: a lap holding its
    block's end closes one, and the next lap opens the next. The event
    carries no other block boundary."""
    blocks: list[list[Mapping]] = [[]]
    for w in rep:
        blocks[-1].append(w)
        if w["closes"]:
            blocks.append([])
    return [b for b in blocks if b]


def _rate(windows: Sequence[Mapping]) -> float | None:
    """Laps' bytes over their time, as a probe reading them together
    would take it; `None` where they took none."""
    nanos = sum(w["nanos"] for w in windows)
    return sum(w["bytes"] for w in windows) / nanos if nanos > 0 else None


def _spread(values: Sequence[float], unit: str = "") -> str:
    """`p10–p90`, with how many values it is over, or `—` for none."""
    if not values:
        return "—"
    return f"{_quantile(values, 0.1):.2f}–{_quantile(values, 0.9):.2f}{unit} ({len(values)})"


def _steady_blocks(rep: Sequence[Mapping]) -> tuple[list[list[Mapping]], list[Mapping], int]:
    """A rep's blocks' steady laps, each block's in order, beside each
    block's opening lap and how many closing ones were set apart
    (`window_rows`)."""
    steady: list[list[Mapping]] = []
    openers: list[Mapping] = []
    closing = 0
    for block in _blocks(rep):
        if block[-1]["closes"]:
            closing += 1
            block = block[:-1]
        if block:
            openers.append(block[0])
            block = block[1:]
        steady.append(block)
    return steady, openers, closing


def span_steps(reps: Sequence[Sequence[Mapping]], k: int) -> list[float]:
    """Every rep's steady laps read `k` at a time, each span's rate set
    against the span before it in its block, later over earlier; no span
    pairs two blocks (`window_rows`)."""
    steps: list[float] = []
    for rep in reps:
        for block in _steady_blocks(rep)[0]:
            spans = [block[i : i + k] for i in range(0, len(block) - k + 1, k)]
            span_rates = [r for span in spans if (r := _rate(span)) is not None]
            steps += [b / a for a, b in zip(span_rates, span_rates[1:]) if a > 0]
    return steps


def window_rows(label: str, width: int, reps: Sequence[Sequence[Mapping]]) -> list[str]:
    """One row of the lap table: a probed leg's laps at one width,
    every rep's pooled.

    **A block's closing and opening laps are counted and set apart**: a
    closing one's last pieces read past the block's end and its bytes stop
    there, and an opening one reads the block's start, which may cost what no
    later lap does, a `COPY` block's from one piece wide ("D341"), so neither
    rate is the width's alone. The rest, a block's steady laps, are what
    the medians, the within-rep spread and the steps read. **Each rep's rates
    are read against that rep's own median** of its steady laps before
    they are pooled, so a level one rep holds throughout — a machine state, a
    page cache warming — is no dispersion between laps; an opening
    lap's rate is read against it too, in a column of its own. A span's
    rate is its bytes over its time, as a probe reading `k` laps would take
    it, and each span is set against the span before it in its block, **later
    over earlier**, at p10 and p90: a drift along a pass reads as their
    asymmetry rather than as noise. No span pairs two blocks."""
    steady: list[Mapping] = []
    opening = closing = 0
    within: list[float] = []
    openers: list[float] = []
    for rep in reps:
        rep_steady, rep_openers, rep_closing = _steady_blocks(rep)
        opening += len(rep_openers)
        closing += rep_closing
        steady += [w for b in rep_steady for w in b]
        rates = [r for w in (w for b in rep_steady for w in b) if (r := _rate([w])) is not None]
        if rates:
            mid = formatting.median(rates)
            within += [r / mid for r in rates]
            openers += [r / mid for w in rep_openers if (r := _rate([w])) is not None]
    steps = {k: span_steps(reps, k) for k in PROBE_SPANS}
    counted = f"{len(steady)} (+{opening} opening, +{closing} closing)"
    if not steady:
        return [label, str(width), counted, "—", "—", "—", "—", *("—" for _ in PROBE_SPANS)]
    nbytes = formatting.median([w["bytes"] for w in steady])
    nanos = formatting.median([w["nanos"] for w in steady])
    rate = formatting.median([w["bytes"] / w["nanos"] for w in steady if w["nanos"] > 0])
    return [
        label,
        str(width),
        counted,
        f"{formatting._fmt_bytes(int(nbytes))} in {nanos / 1e6:.2f} ms",
        f"~{rate * 1e3:.0f} MB/s",
        f"{_quantile(within, 0.1):.2f}–{_quantile(within, 0.9):.2f}",
        _spread(openers),
        *(_spread(steps[k], "×") for k in PROBE_SPANS),
    ]


def window_table(session: Session, specs: Sequence[runspec.RunSpec]) -> str:
    """**What each probed leg's laps read at a fixed width**, warm and cold
    on each device: the instrument the probe's margin and span are read off
    (`decisions.md`, "D202"), a row a column and width
    above one."""
    rows = [
        window_rows(label, jobs, session.windows.get(spec.key(FIGURE), []))
        for label, jobs, spec in _probed_widths(specs)
    ]
    return formatting.md_table(
        [
            "Probed column",
            "Width",
            "Laps",
            "Median lap",
            "Median rate",
            "Within a rep, p10–p90",
            "Opening, against its rep, p10–p90",
            *(f"Spans of {k}, later over earlier, p10–p90" for k in PROBE_SPANS),
        ],
        rows,
    )


def _probed_widths(specs: Sequence[runspec.RunSpec]) -> list[tuple[str, int, runspec.RunSpec]]:
    """Each probed column's stated rows above one worker, as the column's
    label, the width and the spec: the lap table's rows, in its order."""
    widths = []
    for spec in specs:
        if spec.env != parsing.PROBE_ENV or spec.command == shapes.PARALLEL_UNSTATED:
            continue
        jobs = int(spec.command.rpartition("-jobs-")[2])
        if jobs != shapes.PARALLEL_BASELINE:
            widths.append((spec.label.rpartition(", ")[0], jobs, spec))
    return widths


def _p90_as_read(steps: Sequence[float]) -> float:
    """A step's p90 at the two places the lap table states it, which the
    margin was read at."""
    return float(f"{_quantile(steps, 0.9):.2f}")


def margin_judgment(
    windows: Mapping[str, Sequence[Sequence[Mapping]]], specs: Sequence[runspec.RunSpec]
) -> tuple[list[list[str]], list[str], list[str]]:
    """**Each probed column's widest later-over-earlier p90 at spans of
    `PROBE_SPAN`, over its widths, against `PROBE_MARGIN`**: the table's rows,
    the columns reading over it and those reading no pair of such spans.

    `PROBE_MARGIN` stands while every column reads at or under it, and is
    owed its re-read off the first sitting reading one over
    (`docs/design/decisions.md`, "D202"). **A p90 is judged as the lap
    table states it**, at two places, the precision the margin was read off
    that table at, so a sitting reading the one that set it cannot read over
    it. *Rejected:* the unrounded quantile, which a margin read at two places
    has no third to be judged against."""
    by_column: dict[str, list[tuple[float, int]]] = {}
    unread: dict[str, None] = {}
    for label, jobs, spec in _probed_widths(specs):
        steps = span_steps(windows.get(spec.key(FIGURE), []), PROBE_SPAN)
        unread.setdefault(label)
        if steps:
            by_column.setdefault(label, []).append((_p90_as_read(steps), jobs))
    rows, over = [], []
    for label in unread:
        read = by_column.get(label)
        if not read:
            rows.append([label, "—", "—", "no pair of spans"])
            continue
        p90, width = max(read, key=lambda r: r[0])
        if p90 > PROBE_MARGIN:
            over.append(label)
        rows.append(
            [label, f"{p90:.2f}×", str(width), "**over**" if p90 > PROBE_MARGIN else "at or under"]
        )
    return rows, over, [label for label in unread if label not in by_column]


def _quoted(labels: Sequence[str]) -> str:
    """Columns named in prose by their captions, each quoted, a caption
    holding commas of its own."""
    return ", ".join(f'"{label}"' for label in labels)


def margin_table(session: Session, specs: Sequence[runspec.RunSpec]) -> str:
    """The probe's margin as this sitting judges it (`margin_judgment`),
    after the lap table it is read off, saying where a column reads over
    it and that the margin is then owed its re-read."""
    rows, over, unpaired = margin_judgment(session.windows, specs)
    lead = (
        f"\n\n**The probe's margin, judged by this sitting**: each probed column's widest "
        f"later-over-earlier p90 at spans of {PROBE_SPAN}, `PROBE_SPAN`, over its widths, as the "
        f"lap table states it, against `PROBE_MARGIN`, {PROBE_MARGIN:.2f}×, which stands while "
        "every column reads at or under it and is owed its re-read off the first sitting reading "
        'one over (`docs/design/decisions.md`, "D202").\n\n'
    )
    table = formatting.md_table(
        [
            "Probed column",
            f"Widest p90, spans of {PROBE_SPAN}",
            "At width",
            f"Against {PROBE_MARGIN:.2f}×",
        ],
        rows,
    )
    if over:
        verdict = (
            f"**Over the margin: {_quoted(over)}. `PROBE_MARGIN` is owed its re-read off "
            "this sitting's lap table.**"
        )
    else:
        verdict = "Every column judged reads at or under the margin, so `PROBE_MARGIN` stands."
    if unpaired:
        verdict += (
            f" {_quoted(unpaired)} read no pair of spans of {PROBE_SPAN}, "
            "so the margin is not judged there."
        )
    return lead + table + "\n\n" + verdict


def parallel_answer_problems(reported: Mapping[str, Mapping[str, str]]) -> list[str]:
    """Why `parallel-scan-throughput`'s provider legs, or `release-profile`'s
    `PARALLEL_SCAN` row across its builds, do not price one answer, keyed by
    each leg's `RunSpec.label`.

    **Every provider cell must return one answer**, byte for byte, at every
    partition count over both files, and under every profile: the two files
    are one plaintext, and neither the count nor the build changes a row, so a
    difference is a scan that lost or repeated rows under the timer. An answer
    of no row, or a first count of none, is a query that read nothing."""
    digests = {answer.get("result_digest") for answer in reported.values()}
    if not reported or None in digests or "" in digests or len(digests) != 1:
        return ["the provider legs answered differently, or not at all"]
    bad = []
    for label, answer in reported.items():
        if answer.get("result_rows") != "1" or answer.get("result_first", "0") == "0":
            bad.append(f"{label}: the query counted no row")
    return bad


def run_parallel_scan_throughput(session: Session) -> str:
    """Wall clock against the worker count, over five warm legs of two 3.00 GiB
    plaintexts and eight cold ones, each cold one beside its device's `dd`
    floor: `pgdt parse` at each `--jobs`, and the provider's typed scan at each
    `target_partitions`; each `parse` column's row stating no `--jobs`, and the
    HDD provider column's stating no `target_partitions`, held to its column's
    best stated row (`held_to`); and each plain `parse` leg's
    laps, as its probe measured them at each fixed width (`window_table`).

    **Every cell is read against the one-job cell of its own leg**, which is
    both the figure's content — what the second worker through the twenty-fourth
    buy — and its witness: `warm-parallel` gates on almost nothing, a reading
    that occupies every hardware thread being busy by construction, so what
    stands in for the gate is that a machine busy with someone else's work moves
    a leg's whole column and leaves the ratio (`CONTENTION_LIMITS`). It is also
    why two programs, and the two inputs' two warm sweeps (`Figure.warm_groups`),
    may share a table: no cell is read against another leg's.

    **The baseline row is the serial path, not a pool of one.** `--jobs 1` is
    `Parallelism::Serial` carrying the same stated allowance as every other row,
    so a compressed leg's first row is one parcel-decoding reader rather than the
    streaming fallback, and an `INSERT` leg's reads its run whole. That serial
    path is the arrangement this project ships, which is what makes it the
    right denominator.

    **Five reps**, for `xz-decode-scaling`'s reason: the increments that matter
    are between adjacent counts near the top of the curve, where three reps
    leave the ordering ambiguous.
    """
    figure = FIGURE
    specs = _parallel_specs()
    session.prebuild(specs)

    def check(legs: Sequence[runspec.RunSpec]) -> None:
        problems = parallel_answer_problems(
            {
                spec.label: session.reported.get(spec.key(figure), {})
                for spec in legs
                if spec.binary == "dfcli"
            }
        )
        if problems:
            raise RuntimeError(f"{figure} does not price one answer: " + "; ".join(problems))
        problems = parse_reader_problems(legs, session.reported)
        if problems:
            raise RuntimeError(f"{figure} states readers its runs did not run: " + "; ".join(problems))
        problems = probe_problems(legs, session.windows)
        if problems:
            raise RuntimeError(f"{figure}'s laps are not its probe's: " + "; ".join(problems))
        problems = unstated_problems(legs, session.statuses, session.windows)
        problems += provider_unstated_problems(legs, session.reported)
        if problems:
            raise RuntimeError(f"{figure}'s unstated rows did not read the default: " + "; ".join(problems))

    session.sweep(figure, specs, session.cfg.reps(5), check)
    check(specs)

    by_leg: dict[tuple[str, str, str], dict[int, list[float]]] = {}
    unstated: dict[tuple[str, str, str], runspec.RunSpec] = {}
    for spec in specs:
        if spec.command == "dd":
            continue
        if spec.command in UNSTATED_FAMILIES:
            unstated[(spec.input, UNSTATED_FAMILIES[spec.command], spec.regime)] = spec
            continue
        family, _, jobs = spec.command.rpartition("-jobs-")
        by_leg.setdefault((spec.input, family, spec.regime), {})[int(jobs)] = session.get(figure, spec)

    columns = [(*leg, WARM) for leg in PARALLEL_WARM_LEGS] + list(PARALLEL_COLD_LEGS)
    rows = []
    for jobs in shapes.PARALLEL_JOBS:
        cells = [str(jobs) + (" *(serial)*" if jobs == shapes.PARALLEL_BASELINE else "")]
        for inp, family, _, regime in columns:
            leg = by_leg[(inp, family, regime)]
            values = leg.get(jobs)
            if values is None:
                # A cold leg's rows stop where the regime test does
                # (`cold_jobs`).
                cells.append("—")
                continue
            got, base = formatting.median(values), formatting.median(leg[shapes.PARALLEL_BASELINE])
            nbytes = session.input_size(PARALLEL_PLAINTEXT[inp], WARM)
            cell = f"{formatting.fmt_median_spread(values)} · {formatting.fmt_rate(nbytes, got)} · {base / got:.2f}×"
            # A budget clamp is not `POOL_DEPTH`'s to footnote once — see
            # `QUERY_SUBSTREAM_CAP` and `shapes.PARSE_READER_CAP`. A clamped
            # `parse` leg states, on every row above its cap, the count it
            # actually ran, and a clamped provider leg on every row past four;
            # a leg absent from those dicts carries nothing.
            if family == shapes.PARALLEL_SCAN and jobs > 4 and inp in QUERY_SUBSTREAM_CAP:
                achieved = min(jobs, QUERY_SUBSTREAM_CAP[inp])
                cell += f" · {achieved} sub-stream{'s' if achieved != 1 else ''}"
            if family == "parse" and jobs > shapes.PARSE_READER_CAP.get(inp, jobs):
                cell += f" · {shapes.PARSE_READER_CAP[inp]} readers"
            cells.append(cell)
        rows.append(cells)
    cells = ["unstated"]
    for inp, family, _, regime in columns:
        spec = unstated.get((inp, family, regime))
        if spec is None:
            cells.append("—")
            continue
        leg, values = by_leg[(inp, family, regime)], session.get(figure, spec)
        got, base = formatting.median(values), formatting.median(leg[shapes.PARALLEL_BASELINE])
        nbytes = session.input_size(PARALLEL_PLAINTEXT[inp], WARM)
        chose = choice(
            inp,
            family,
            session.statuses.get(spec.key(figure), []),
            session.reported.get(spec.key(figure), {}),
        )
        cells.append(
            f"{formatting.fmt_median_spread(values)} · {formatting.fmt_rate(nbytes, got)} · "
            f"{base / got:.2f}× · {chose} · {held_to(leg, values, _unit(family))}"
        )
    rows.append(cells)
    table = formatting.md_table(
        ["`--jobs` · `target_partitions`", *(label for _, _, label, _ in columns)],
        rows,
    )
    floors = formatting.md_table(
        ["Each cold column's device floor, this sitting", "Wall", "Rate"],
        [
            [
                spec.label,
                formatting.fmt_median_spread(session.get(figure, spec)),
                formatting.fmt_rate(
                    session.input_size(spec.input, WARM), formatting.median(session.get(figure, spec))
                ),
            ]
            for spec in specs
            if spec.command == "dd"
        ],
    )

    plain = session.input_size("control", WARM)
    compressed = session.input_size("control_xz", WARM)
    insert = session.input_size("insert_run", WARM)
    allowance = memory_model.stated_allowance(shapes.PARALLEL_BUDGET)
    notes = (
        "\n\nEach cell is wall clock, the plaintext rate it implies, and the speedup over that "
        "leg's own one-worker row. Both `.xz` legs decode the same "
        f"{formatting._fmt_bytes(plain)} of plaintext the plain legs read directly "
        f"({formatting._fmt_bytes(compressed)} on disk, {plain / compressed:.2f}×), so every rate is per "
        "the same bytes.\n\n"
        "**The `INSERT` legs are `pgdt parse` over another plaintext**, "
        f"{formatting._fmt_bytes(insert)} holding one table as a run of `INSERT` statements — "
        "`scan-throughput-warm`'s `INSERT` row at a stated count. Above one worker the leader "
        "reads the run in pieces, one entered where the last ended where none is out and any "
        "other guessed from the first line past its cut that opens a statement or a tuple, "
        "each settled as it is folded, a refuted one read again "
        '(`docs/design/decisions.md`, "D199"); at one it reads the run whole, and a parse '
        'stating no `--jobs` over a plain file probes its width (`docs/design/decisions.md`, '
        '"D201"). Its '
        "warm leg is swept on its own, the tmpfs budget not holding both plaintexts at once, "
        "and no cell is read across the two sweeps.\n\n"
        "**The `parse` legs run `pgdt parse` at `--jobs` N; the provider legs run "
        f"`pgdt sql -c` at `{shapes.DFCLI_PARTITIONS}=N`**, the session's "
        "`target_partitions`, which the provider plans a scan's sub-streams against and "
        "DataFusion polls together. `pgdt query` is not timed: its in-order merge reads one "
        "sub-stream at a time past its first round "
        "([`../status/deficiencies.md`](../status/deficiencies.md), `KD57`). The query is "
        f"`SELECT count({perf.COLUMNS[0][0]}), …, count({perf.COLUMNS[-1][0]}) FROM "
        f"{shapes.DFCLI_CATALOG}.{perf.TABLE} WHERE id IS NOT NULL`, a `count` of each of the table's "
        f"{len(perf.COLUMNS)} columns: every column decoded typed "
        "and one row out, the filter keeping every row and leaving the scan's exact NULL "
        'counts estimates, so no count is answered without the rows (`docs/design/decisions.md`, '
        '"D89"). Every provider cell answered alike, byte for byte, at every count over both '
        "files. A provider cell is read against its own leg and never against a `parse` "
        "cell: each carries the program's startup and the dump's registration, which "
        "`dynamic-filter-join`'s startup leg reads.\n\n"
        f"Every row states the allowance `{allowance}` — `--memory {allowance}` on a `parse` "
        f"leg, `SET pgdump.memory = {allowance}` run ahead of the query in the same process "
        f"on a provider leg — which leaves read buffers {formatting._fmt_bytes(shapes.PARALLEL_BUDGET)} under "
        "the reserve, and the margin's ceiling below that from two workers up, in "
        f"{prose.container(session, 'which the stated budget alone fills')}. The "
        "one-worker row states the same allowance: `--jobs 1` is `Parallelism::Serial` "
        "carrying it, as is a provider scan planned at one partition, so an `.xz` leg's "
        "one-worker row is one parcel-decoding reader rather than the streaming fallback, and "
        "that serial path is what a speedup is a speedup over.\n\n"
        + _reader_note()
        + _unstated_note()
        + _substream_note()
        + "Each provider leg, at every count, reads a cache one untimed `pgdt parse` stating "
        f"`{shapes.GATHER_STATISTICS}` wrote beside the dump in the same container, where `--source` "
        "looks for it — but the cold ones below, which read a cache prebuilt for them — so its reading carries decoding that cache "
        "whole, statistics included, and no mapping pass, and its filter rules out no row "
        "group.\n\n"
        f"**The last {len(PARALLEL_COLD_LEGS)} columns are read cold off a device**, at "
        f"{', '.join(map(str, PARALLEL_COLD_JOBS))} workers but for {_every_count_columns()}, "
        "read at every count: the plain typed provider scan "
        "and the `INSERT` `parse` off the NVMe (`cold-nvme-parallel`), the legs the regime "
        "test admits there (\"Scan throughput by input shape\"), and the `INSERT` `parse` "
        "past four, where its warm column climbs; the `INSERT` `parse` off "
        "the SATA SSD (`cold-parallel`), which the test admits too; and both off the HDD "
        "(`cold-hdd-parallel`), where a split's seeks could lose to one reader, with the "
        "plain typed provider scan, whose default asks for the session's `target_partitions` "
        "on any device ([`../status/deficiencies.md`](../status/deficiencies.md), `KD112`). A `COPY` "
        "block's `parse` is read off each device too, though past every floor at one "
        "worker, for its laps rather than a gain: on a device-bound read they are the "
        "noise the probe's margin must beat (below). Each row is "
        "read against its own column's one-worker row, and each column against its device's "
        "floor, the table below the first: `dd` over the same file on the same device in "
        "this sitting. The page cache is dropped before every rep, a floor's included. The "
        "provider's cache is written by the same untimed `parse` once a sitting, in a "
        "container of its own, and mounted read-only beside the dump, so the dump and the "
        "cache both come off the device inside the timer; a `parse` reads the dump alone. "
        "Every other column reads tmpfs.\n\n"
        f"**`PARALLEL_BUDGET` is {formatting._fmt_bytes(shapes.PARALLEL_BUDGET)} so that it clamps no "
        "cell but one that says so;** a plain reader is charged the chunk it holds "
        '(`docs/design/decisions.md`, "D163"), which seats every count the axis reads. '
        "A compressed reader is charged its parcel, the chunk buffer and the "
        "decoder's own retention, and the readers together the parcel pool's retention list "
        '(`docs/design/decisions.md`, "I/O, memory and parallelism"), so a smaller '
        "budget would hold more of the widest `.xz` rows below the count they are labelled.\n"
    )
    return (
        table
        + "\n\n"
        + floors
        + notes
        + _window_note()
        + window_table(session, specs)
        + margin_table(session, specs)
        + "\n\n"
        + prose._per_rep(figure, session, specs)
    )


def _window_note() -> str:
    """What the lap table reads, ahead of it."""
    spans = ", ".join(map(str, PROBE_SPANS))
    return (
        "\n**What the probe measured of each lap**, on every plain `parse` leg: each runs "
        f"under `{parsing.PROBE_ENV}`, so every lap its interior split read, as "
        "many pieces folded as its width, says one `scan lap` line — its width, its bytes "
        "and how long it took, of a `COPY` block from the lap before it and of an `INSERT` "
        'run from its cut (`docs/design/decisions.md`, "D200", "D201") — and the harness '
        "keeps every rep's. At a stated `--jobs` the probe measures and never steers, so "
        "every lap of a row is read at its count, and every run was held to that, a "
        "serial rep saying none. A lap holding its block's end reads past it, and one "
        "opening a `COPY` block holds the pieces it was entered by, one at first and one more "
        "at each folded (`docs/design/decisions.md`, \"D341\"), so each "
        "is counted and set apart; the "
        "rest are a block's steady laps, which the medians and spreads read. *Within a "
        "rep* is each steady lap's rate against its rep's own median, pooled over the "
        "reps: the dispersion between laps at one width, a level a whole rep holds "
        "excluded. *Opening* is each block's opening lap's rate against the same median. "
        f"*Spans of k* reads a block's steady laps k at a time, k one of {spans}, each "
        "span's rate its bytes over its time, and sets each span against the one before it "
        "in its block, later over earlier, no span pairing two blocks: p90 bounds what a "
        "later span of one width reads above an earlier one, which a wider span's rate must "
        "clear to be read as a width's gain, p10 what it reads below, and their asymmetry "
        "is a drift along the pass; each with how many pairs it is over.\n\n"
    )


def _every_count_columns() -> str:
    """The cold columns read at every count, by their captions, read off
    `PARALLEL_COLD_EVERY_COUNT` so the note cannot name a column the axis
    does not read."""
    return " and ".join(
        f'"{label}"'
        for inp, family, label, regime in PARALLEL_COLD_LEGS
        if (inp, family, regime) in PARALLEL_COLD_EVERY_COUNT
    )


def _unstated_note() -> str:
    """What the unstated row reads, and what each of its cells is held to."""
    return (
        "**The `unstated` row is each `parse` column's argv with `--jobs` left out**, "
        "the allowance kept, so its count is the source's recommendation "
        '(`docs/design/decisions.md`, "D2", "D201"): over a plain file a ceiling, the CPUs '
        "the container was given, which the mapping pass probes up to from one, keeping a "
        "wider width only where its rate rises past the probe's margin, a `COPY` "
        "block's width carried apart from a run's; over the `.xz` the count the source "
        "recommends, nothing probing. Each plain cell says the ceiling its run said on its "
        "`scan arrangement` line and the width its input's shape settled at on `scan "
        "complete`, every rep's in order where they differ, and every rep was held to "
        "having probed, its laps no wider than its ceiling; the `.xz` cell says the count "
        "its `scan started` line resolved, and every rep was held to saying no ceiling. "
        "Each unstated cell is then held to its column's best stated row, the one of least "
        "median wall, every column's alike, **one way**: its median within that row's range "
        "of reps, or faster than it, said and no verdict against the default, or **slower** "
        "than it, the one verdict that counts against the default, said in bold with by how "
        "much; never refusing the figure, being the reading the default is judged by. "
        "**The HDD's provider column has an `unstated` row too**: its argv with "
        f"`{shapes.DFCLI_PARTITIONS}` left out, the allowance kept, so its count is the "
        "session's own, the CPUs the container was given, which the provider asks for "
        "over a plain file on any device "
        "([`../status/deficiencies.md`](../status/deficiencies.md), `KD112`); its cell "
        "says the count a fresh session's `SHOW` answered in its container after the timer, "
        "its last rep held to having said one, and is held to its column's best stated row as a `parse` cell is.\n\n"
    )


def _reader_note() -> str:
    """What the `parse` columns say about the readers their leader ran.

    Read off `shapes.PARSE_READER_CAP`, as `_substream_note` is off its
    dict, so the paragraph cannot assert a clamp the renderer did not print."""
    plain = (
        "**A plain leg's count is what is asked for, not what is delivered.** "
        "A plain source's chunk pool seats every reader announced, `POOL_DEPTH` its "
        "floor, and the interior split lets a reader wait for a slot, so a reader waits "
        "only for one the budget does not afford "
        '(`docs/design/decisions.md`, "D4", "D5").\n\n'
    )
    if not shapes.PARSE_READER_CAP:
        return plain
    clamped = ", ".join(
        f"`{count}` over `{inp}`" for inp, count in sorted(shapes.PARSE_READER_CAP.items())
    )
    return plain + (
        "**A `parse` row asking for more readers than the stated allowance seats says in its "
        f"cell the readers its leader ran**: {clamped}. The allowance is the *harness's*, not a "
        "ceiling the library ships, and a parse of two readers or more is billed a read chunk a "
        "provider's scan is not, for the last line of a piece out past its width "
        '(`docs/design/decisions.md`, "D340"), so the two can be seated differently at one '
        "count. Each such row's last rep was held to having said so on its `scan arrangement` "
        "line, and every other stated `parse` row's to having said nothing, its leader having "
        "run every reader asked for.\n\n"
    )


def _substream_note() -> str:
    """What the provider columns say about the count they actually planned.

    Read off `QUERY_SUBSTREAM_CAP` rather than stated, because the dict is what
    decides whether a cell carries the annotation: a paragraph asserting a
    clamp the renderer did not print, or silence over one it did, is the
    divergence the harness owns its own prose to avoid.
    """
    head = (
        "**A provider leg's count can be clamped a second way, and that one the "
        "table states per cell rather than footnotes once.** `plan_partitions` solves a "
        "scan's sub-stream count against the read-buffer budget, each sub-stream costing "
        "its read plus a batch span narrowed toward the chunk size before the count is cut "
        '(`docs/design/decisions.md`, "D4", "D84") — a budget '
        "the *harness* chose, not a ceiling the library ships. "
    )
    if not QUERY_SUBSTREAM_CAP:
        return (
            head + "**At this budget neither provider leg reaches it**, so no cell "
            "carries the annotation: what each leg is charged and what it affords is "
            "`QUERY_SUBSTREAM_CAP`'s own argument, computed once there.\n\n"
        )
    clamped = ", ".join(
        f"`{count}` on {'`.xz`' if inp.endswith('_xz') else 'plain'}"
        for inp, count in sorted(QUERY_SUBSTREAM_CAP.items())
    )
    return (
        head + f"Each row past four workers on such a leg states the count it actually "
        f"planned: {clamped}. At or above that count, every further worker asked for "
        "buys nothing more to plan.\n\n"
    )

# -- what a parallel scan holds resident ------------------------------------

#: The two legs of `parallel-peak-rss`: the same plaintext at two block sizes.
#: See `INPUTS["control_xz128"]` for why one of them would be a figure about the
#: file rather than about the library.
PARALLEL_RSS_LEGS: tuple[tuple[str, str], ...] = (
    ("control_xz", "24 MiB blocks"),
    ("control_xz128", "128 MiB blocks"),
)


def _parallel_rss_specs() -> list[runspec.RunSpec]:
    return [
        runspec.RunSpec("pgdt", leg, f"parse-rss-jobs-{jobs}", "warm-parallel", f"{label}, {jobs}j")
        for leg, label in PARALLEL_RSS_LEGS
        for jobs in shapes.PARALLEL_JOBS
    ]


def run_parallel_peak_rss(session: Session) -> str:
    """Peak resident set against `--jobs`, at two `.xz` block sizes.

    **The claim under test is that one stated number bounds the read path**, so
    the table's own witness is the column that stops rising: a leg whose peak
    keeps climbing with `--jobs` is a budget that is not a bound, and a leg that
    stops *above* the read-buffer budget its allowance leaves is the parcel
    pool's slot ceiling following the announced count rather than the delivered
    one (`KD21`). Two block
    sizes because a compressed reader's per-worker footprint is one decoded
    parcel, an `.xz` block, so the count the budget admits is a property of the
    *file* — at one size the table would publish that file's shape as the library's ceiling.

    **Every row decodes by parcel, the one-job row included**: `--jobs 1` is
    `Parallelism::Serial` carrying the stated budget, which affords one reader
    of either block size (`StreamCharge::affordable`). So the baseline each row is
    read against is a one-reader parcel path, and on the 128 MiB leg it already
    holds the pool's four slots.

    **Three reps**, as `peak-rss` takes: a peak is a maximum rather than a mean,
    so it is far steadier across reps than a wall clock, and the reps are here
    to catch an outlier rather than to resolve a small difference.
    """
    figure = "parallel-peak-rss"
    specs = _parallel_rss_specs()
    # Every leg's gate twin in the same interleave, beside its leg so the pair
    # is read under one machine state: this figure's resident against
    # `PARALLEL_MEMORY` is a gate reading (`GATE_LEG`).
    gate = [gating.gate_twin(spec) for spec in specs]
    paired = [leg for pair in zip(specs, gate) for leg in pair]
    to_sweep = [s for s in paired if not session.has(figure, s)]
    session.build_before_sweep(to_sweep)
    session.sweep(figure, to_sweep, session.cfg.reps(3))

    by_leg: dict[str, dict[int, list[float]]] = {}
    for spec in specs:
        jobs = int(spec.command.rpartition("-jobs-")[2])
        by_leg.setdefault(spec.input, {})[jobs] = session.get_rss(figure, spec)

    rows = []
    for jobs in shapes.PARALLEL_JOBS:
        cells = [str(jobs) + (" *(serial)*" if jobs == shapes.PARALLEL_BASELINE else "")]
        for leg, _ in PARALLEL_RSS_LEGS:
            values = by_leg[leg][jobs]
            delta = formatting.median(values) - formatting.median(by_leg[leg][shapes.PARALLEL_BASELINE])
            cells.append(
                formatting.fmt_mib_median_spread(values)
                + ("" if jobs == shapes.PARALLEL_BASELINE else f" · {formatting.fmt_rss_delta(delta)}")
            )
        rows.append(cells)
    table = formatting.md_table(["`--jobs`", *(label for _, label in PARALLEL_RSS_LEGS)], rows)

    sizes = []
    for leg, label in PARALLEL_RSS_LEGS:
        sizes.append(
            f"- {label}: `{leg}`, "
            f"{formatting._fmt_bytes(staging.file_size(session.cfg, session.input_path(leg, 'warm-parallel'), leg))}"
            " compressed"
        )
    notes = (
        "\n\nEach cell is peak resident set, and the change from that leg's own one-job row. "
        f"Every row states `--memory {memory_model.stated_allowance(shapes.PARALLEL_BUDGET)}`, the allowance "
        f"that leaves read buffers {formatting._fmt_bytes(shapes.PARALLEL_BUDGET)} under the reserve, and the "
        "margin's ceiling below that from two workers up, in "
        f"{prose.container(session, 'which the budget under test alone fills')}. "
        "The one-job row states the same allowance — `--jobs 1` is "
        "`Parallelism::Serial` carrying it — so every row on both legs takes the parcel path, "
        "the one-job row with one reader.\n\n"
        + "\n".join(sizes)
        + "\n\nPer-rep readings (peak RSS):\n"
        + "\n".join(
            f"- {spec.label}: "
            + ", ".join(formatting.fmt_mib(v) for v in session.get_rss(figure, spec))
            for spec in (*specs, *(g for g in gate if session.has(figure, g)))
        )
        + "\n\n"
        + gate_table.gate_section(
            session,
            figure,
            [(spec.label, spec, shapes.PARALLEL_BUDGET + shapes.PARALLEL_HEADROOM) for spec in specs],
        )
        + "\n**Where a leg goes flat, it is the parcel pool's slot ceiling that stopped "
        "growing.** The parcel pool's slots are `clamp((budget - held) / parcel, 1, "
        "max(POOL_DEPTH, jobs))`, where `held` is the chunk pool's own retention — "
        "`clamp(budget / chunk, 1, POOL_DEPTH) * chunk`, which is `POOL_DEPTH * chunk` "
        "only once the budget affords four chunk slots. It holds one parcel below that beside the parcel "
        "each reader has in flight. Above four workers the depth term is the stated "
        "`--jobs`, so which term binds is set by the *file's* block size: on the fine "
        "leg the budget term is far above the axis, the depth term binds, and the curve "
        "is still climbing at the right-hand end; on the coarse leg the budget term "
        "binds and the leg levels off. That ceiling follows the `--jobs` announced "
        "rather than the readers the budget affords, so the coarse leg's flat value "
        "sits above the read-buffer budget the allowance leaves, though within the stated "
        "`--memory` — `KD21`, not a bound the library keeps.\n"
    )
    return table + notes
