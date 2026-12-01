# P8.15.2 — The probe steering: notes

Slice 8.15.2 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 15,
after [`8.15.1`](roadmap-P8.15.1-probe-readings-notes.md), split: this slice
is the climb, reached through a ceiling an arrangement states; a plain source
recommending one, and a query's replay taking the floor, are `8.15.4`
([2026-11-30](../status/history/2026-11-30.md), "`8.15.2` split: the climb
before a source recommends a ceiling"). The decision is D201.

## What landed

- **`Jobs::Ceiling` and `Arrangement::probes`** (`pgdt-io`'s
  `arrangement.rs`): resolved, carved and lowered as `Jobs::Recommended`, and
  echoed by `recommended_jobs` as one; the arrangement alone says the count
  is a ceiling.
- **`Width`** (`interior/width.rs`, exported in `pgdt_mapping::internal`):
  one a pass, on `ReadContext`, made from the arrangement at every place a
  pass reads — `map_file`, a cold query's `settle`, `pgdt-fixtures`'
  `backfill_block` — fixed unless the arrangement probes. It carries the
  width kept from block to block, one for both shapes.
- **`Climb`**, pure, and **`Probe`** around it: each dispatch
  (`run_region`, `read_run`) takes its probe from `ctx.width`, at most the
  `workers` `arrange` answers, and reads each window at `probe.width()` as
  before. A fixed probe is the old one exactly. A probed one parks
  `workers − width` readers with `ParkedReader`, re-sized as the width moves.
- **`PROBE_SPAN` and `PROBE_MARGIN`**, set from `8.15.1`'s window table as
  its notes say ("The margin and the window").

## What `8.15.4` inherits

- **Nothing outside a test states a ceiling**: `ArrangementRequest::of`
  never answers `Jobs::Ceiling`, so every front end reads as before. Making
  a plain source answer one is the slice that changes a default.
- **A replay handed a probing arrangement reads at its count**: `Table::plan`
  and the provider read `parallelism()` and never `probes()`, so the floor a
  query's replay takes is the caller's to request, not the replay's to infer.
- **The climb starts at one on every pass**: the probe reads one reader's
  windows through the dispatch, a piece a window, not through the serial
  scanner, so a probed pass pays a window's fold at one where an unsplit one
  pays none. Priced by `8.20`'s sitting
  ([notes](roadmap-P8.20-unstated-jobs-notes.md)).
- **Parked readers give back their pool seats, not ledger room**: a width
  park is the source's (`hint_parked`), never the ledger's `Terms` credit, so
  a line held while the width is below the ceiling is admitted against the
  room the whole ceiling was carved from.
- **What a probed parse says**: each window's event carries the width it read
  at, so `PGDT_LOG=pgdt::probe=debug` shows the climb; no status line names
  the ceiling or the widths settled (`8.15.3`).

## Negative results

- **The narrower step is not held to the margin.** Held to it, a block
  entered at a width kept by passing through the step below walks back down
  a step a block: four kept over one, where two gained under the margin, is
  not past the margin over two (D201).
- **Narrowing is tried only where a block kept no wider step**: a climb that
  kept a step has just set it against the narrower.
- **A window cut short by the file's end is not steady**, as a closing one is
  not, its pieces fewer than the width.
- **No figure is re-taken and no `--count-pair` taken**: a fixed probe is the
  old one, and no front end reaches a probed one. `8.20` reads the default.
- **`tests/climb.rs` reads wall clock**: each width's rate is a read delay a
  function of the readers the source sees reading, which the parks make the
  width, and the delays dwarf a read's own work. It passed twelve concurrent
  runs; a host loaded enough to add a millisecond to each read would move the
  step to two toward the margin.
