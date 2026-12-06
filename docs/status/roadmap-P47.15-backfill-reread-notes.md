# P47.15 — the `backfill-reread` figure: notes

What `47.16` and `47.3`'s gate inherit from the figure timing a back-fill's
re-read ([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The gate"). The figure is `scripts/measurement/figures/backfill.py`, its
shapes `measurement.shapes.BACKFILL_FAMILY`.

## What landed, and what remains

**The instrument, registered untaken** (`register.UNTAKEN`): a figure is taken
from a commit, never from a tree carrying its own uncommitted apparatus
([`../design/measurements.md`](../design/measurements.md), "A figure may be
published outside the sweep"). **The readings remain**, from the commit landing
this:

```sh
cd scripts && uv run measure.py --figure backfill-reread
```

then the figure moved from `UNTAKEN` to `FIGURES` and its section, with its
marker, published in `measurements.md`. `47.16`'s A/A is the same figure under
`--alone --baseline HEAD`.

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
  count on both legs of an input, and no statistics re-gathered. One block on
  each input, by `47.13`'s logs.
- **The unstated cell is held one way to `--jobs 1`'s range**
  (`parallel.held_to`), as an unstated `parallel-scan-throughput` row is to
  its column's best stated row: the apparatus's fourth exemption now names
  both (`measurements.md`, "The apparatus"), and `unstated_jobs_problems`
  reads a shape from its timer on, holding a builder ahead of it to
  `--jobs 1`.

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
  `INSERT` run's is `reread_run` at both.
- **No leg runs under the probe's environment**, so the sitting keeps no
  windows or settled width for the unstated `COPY` cell; `47.3`'s attribution
  of the fix's build reads those through `--placement-recipe`.

## Negative results

- **Nothing was timed.** A dry run of the figure renders its table
  (`test_stand_ins.EveryFigureDryRuns`); no reading exists.
