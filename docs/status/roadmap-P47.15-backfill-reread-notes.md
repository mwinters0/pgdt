# P47.15 — the `backfill-reread` figure: notes

What `47.16` and `47.3`'s gate inherit from the figure timing a back-fill's
re-read ([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The gate"). The figure is `scripts/measurement/figures/backfill.py`, its
shapes `measurement.shapes.BACKFILL_FAMILY`; its table is
[`../design/measurements.md`](../design/measurements.md), "What a strict
parse's check of an unchecked cache costs", taken at `d049b525` in a sitting of
its own (`runs/measure-20261206T045551/`, its log
`runs/p47.15-backfill-reread-20261206-0455/log`).

## What the figure is

- **Two legs over each of `control` and `insert_run`, warm**: a strict `parse`
  at `--jobs 1` and stating no count, five reps, each input its own sweep, in
  `parallel-scan-throughput`'s container under its allowance.
- **Its untimed builder runs ahead of every rep, in the leg's container**: a
  strict parse records each block it checked in the cache it read, so a
  second rep over that cache checks nothing. The builder states `--jobs 1`,
  as the harness's worker-count rule asks, where `47.13`'s placement run's
  stated none; the cache it writes is one at every count.
- **Each leg is held to its own run** (`backfill_problems`): its back-fill's
  closing line (`parsing.parse_backfill`) must count a block checked, the same
  count on both legs of an input, and no statistics re-gathered. The sitting
  passed it: one block on every leg, nothing re-gathered.
- **The unstated cell is held one way to `--jobs 1`'s range**
  (`parallel.held_to`), as an unstated `parallel-scan-throughput` row is to
  its column's best stated row: the apparatus's fourth exemption names both
  (`measurements.md`, "The apparatus"). Neither cell read slower.

## What the gate inherits

- **`READ` does not declare the kept thread or its ledger** (`pgdt-io`'s
  `kept.rs`, `kept/reader.rs`, `ledger.rs`, `ledger/park.rs`), which every
  reader now runs through. This figure declares them
  (`declaration.KEPT`); every other gate figure does not, so `builds.moved`
  lists no commit touching them alone for those figures. Every such commit to
  date is a P47 row.
- **A strict parse over a complete cache reads nothing else of the dump**:
  no preamble scan and no forward pass, so the wall is the check, the cache's
  load and its saves. The `COPY` leg stating no count is the interior split's
  check, `47.7`'s windowed pieces, not a back-fill's serial re-read; the
  `INSERT` run's is `reread_run` at both, and its two legs overlap rep for rep.
- **No leg runs under the probe's environment**, so the sitting keeps no
  windows or settled width for the unstated `COPY` cell; `47.3`'s attribution
  of the fix's build reads those through `--placement-recipe`.
- **`raw.json`'s `resolved_jobs` and `resolved_budget` on these legs are the
  builder's**, not the timed parse's: `parsing.parse_resolution` reads the
  first `scan started` line on the leg's stderr, which only the builder, a
  mapping pass at `--jobs 1`, prints. Every leg reads `1` there, the unstated
  `COPY` leg included. Nothing reads them for this figure; a reader of the
  sitting's `raw.json` must not take them for the check's count.

## Negative results

- **What the `INSERT` run's check spends beyond the `COPY` block's**, about
  ten times at one worker over inputs of one size, is unattributed; the
  section says so, and a profile of each `--jobs 1` leg would attribute it.
