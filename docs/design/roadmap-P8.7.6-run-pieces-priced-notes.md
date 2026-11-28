# P8.7.6 — The `INSERT` shape read in pieces, priced: notes

Slice 8.7.6 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 7's
instrument and readings. The instrument landed at `fb49e29e`; the readings
are `parallel-scan-throughput`'s sitting at that commit, folded into
`measurements.md`, "What a second scan worker buys, and where the plain path
stops", which holds every number and what each is not attributed to.

## What `8.15` inherits

- **A run's pieces gain to four workers warm and stop there**; cold on the
  NVMe, read at one, two and four, every cell reads well under the device's
  floor rate, so the device's rate bounds none of them. What stops the warm
  column past four is unattributed between two candidates the code names: the
  plain source's four chunk slots, each held while its chunk is scanned,
  which predict a flat ceiling at four (`KD202`), and a window's every piece
  read before any settles. `8.16` counts the waits for a slot. No count above
  four bought anything in this sitting.
- **The regime test's `INSERT` arithmetic rested on a red figure**:
  `scan-throughput-warm`'s serial `INSERT` row was taken before the scanner
  read a run as a block, and at this figure's own one-worker row a run's
  serial read is under the SATA floor, not past it, so the test admits a cold
  SATA leg; `8.17` reads the pieces cold on the SATA SSD and the HDD.
- **The sitting**: `runs/parallel-scan-throughput-p8.7.6-20261128-1615/`
  (its log and `HANDOFF.md`), its tables and `raw.json` in
  `runs/measure-20261128T161253/`. Every row passed the contention gate on
  its first take, no rep was discarded or censored, and every `parse` row
  above eight reported eight readers.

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
