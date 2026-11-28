# P8.7.6 — The `INSERT` shape read in pieces, priced: notes

Slice 8.7.6 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 7's
instrument and readings. **The instrument has landed; the readings have not**:
a figure is taken from a commit, never from a tree carrying its own apparatus
(`measurements.md`, "A figure may be published outside the sweep"), so the
box stays empty until the round after this commit takes them.

## The readings the next round takes

- **The command**: `cd scripts && uv run measure.py --figure
  parallel-scan-throughput`, the whole figure, its `COPY` and `.xz` columns
  re-taken with the `INSERT` ones. Its last sitting without the `INSERT`
  legs and without the cold column took 27 minutes
  (`runs/parallel-scan-throughput-20261001-1318/log`), so this one passes 30:
  it launches detached per `.claude/skills/gosub/handoff.md`, watched to its
  first timed reading.
- **It waits for the maintainer** (STATUS's `8.7.6` row): the round stops
  before the first timed reading and reports it needs a quiet machine
  confirmed. This round took no reading.
- **What it decides is `8.15`'s**, grilled with the table in hand: the
  `INSERT` columns' speedups against their one-job rows, warm and cold, and
  whether the cold rows sit under the NVMe's floor. The serial row is the
  arrangement a parse stating no `--jobs` reads a run at (D2).

## What the instrument is

- **Two `INSERT` columns of `pgdt parse` over `insert_run`**: warm at
  `PARALLEL_JOBS`, and cold on the NVMe at `PARALLEL_NVME_JOBS` beside the
  provider's cold column, both under `PARALLEL_BUDGET`'s allowance, each read
  against its own one-job row (`scripts/measurement/figures/parallel.py`,
  `PARALLEL_INSERT_LEG`, `PARALLEL_NVME_LEGS`). The regime test's arithmetic
  is `measurements.md`, "Scan throughput by input shape".
- **Two warm sweeps** (`Figure.warm_groups`): `control` with `control_xz`,
  then `insert_run`, two plaintexts beside the `.xz` passing `warm_bound`.
  A cold leg is swept beside the group staging its input warm, as the
  unsplit figure swept them together; `staging.split_specs` now places a
  spec off tmpfs beside the group naming its input, and still refuses one no
  group names.
- **A plain `parse` leg runs eight readers above eight**, whatever `--jobs`
  says: the source recommends no cost, so its readers are solved against
  `DEFAULT_MEMORY_BUDGET` rather than the stated budget, eight 8 MiB bills
  (`scripts/measurement/shapes.py`, `PARSE_READER_CAP`). That binds the
  `COPY` `parse` column as much as the `INSERT` one, so both carry `· 8
  readers` on the rows above eight; the published table's `COPY` column ran
  eight there unsaid.
- **Every `parse` run is held to what it said**: `parsing.parse_arrangement`
  reads the interior split's `scan arrangement` line, and the renderer
  refuses a row above the cap that did not report the cap, and any other
  `parse` row, `.xz`'s included, that reported a shortfall
  (`parse_reader_problems`). A dry run's stand-in reports the cap.

## The hand probe

`PARSE_READER_CAP`'s arithmetic was checked against the tree's build in the
release image, untimed and contained, at the figure's flags
(`runs/p8.7.6-instrument/probe-*.log`, the build `build.log` beside them):
`insert_run` and `control` at `--jobs 12` each said `scan arrangement jobs=8
asked=12 bound_by="budget"`, `insert_run` at 8 and 2 and `control_xz` at 24
said nothing, and every `scan started` named the budget the derivation
does, 64 MiB on plain. `parsing.parse_arrangement` reads each log as the
renderer will. No time was read off them.

## Negative results

- **`open.rs`, where a piece's recorder is absorbed, is in no figure's
  declared paths**, `parallel-scan-throughput`'s included, as it was in none
  before: an edit there stales nothing.
