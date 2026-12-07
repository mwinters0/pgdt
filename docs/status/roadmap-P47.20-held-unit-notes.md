# P47.20 — the held-unit figure: notes

What `47.21`, `47.22` and `47.3` sat again inherit from the figure timing a
held unit's join ([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The gate"). The figure is `scripts/measurement/figures/held.py`; its table is
[`../design/measurements.md`](../design/measurements.md), "What a held unit's
join costs a mapping pass", taken at `e42761c3` in a sitting of its own
(`runs/measure-20261206T231258/`, its launch and log
`runs/p47.20-held-unit-join-20261206-2302/`), exit 0, nothing refused.

## What the figure is

- **Two legs over `insert_held`, warm, five reps**: a metadata-level `parse`
  at `--jobs 1` and stating no count, `parallel-scan-throughput`'s own
  `parse-jobs-1` and `parse-unstated-jobs` shapes, in that figure's container
  under its allowance and its `insert_run` rows' `parsing.PROBE_ENV`. No
  family of its own: the two differ by `--jobs 1` alone, and from that
  figure's rows by the input alone.
- **The unstated leg is the run read in pieces** (D199), the one other reader
  a held unit's per-line round reaches in a mapping pass, and the case D173's
  "Reopens" names, a parallel pass waiting on a held unit's serial join. It is
  held one way to `--jobs 1`'s range (`parallel.held_to`), as
  `backfill-reread`'s is; the apparatus's fourth exemption names it.
- **It declares the kept thread and its ledger** (`declaration.KEPT`), the
  thread each held line's read and the runtime each line's draw cross, as
  `backfill-reread` does and no other gate figure.
- **Each leg is held by that figure's own checks** (`held.held_problems`),
  `insert_held` read as the `run` shape (`HELD_SHAPES`): the `--jobs 1` leg
  to saying no window (`parallel.probe_problems`), the unstated leg to having
  probed (`parallel.unstated_problems`), its cell saying the ceiling and
  width it settled at (`parallel.choice`). A sitting failing either is
  refused before a table is written. Its dry run reports as that figure's
  legs do (`stand_ins.parallel_scan`).

## What `47.21`, `47.22` and the gate inherit

- **The unstated cell's spread is its settled width.** Its reps settled at
  three widths (the cell's "settled at"), and each read its run at about the
  rate of its own probe windows at that width (`raw.json`'s `windows`); the
  rep at the narrowest is the cell's slowest. So a separation on
  this cell, `47.21`'s or the gate's, can be a width drawn differently rather
  than a build; the cell names each rep's width, which is what tells the two
  apart, but under `--baseline` only the tree's arm's
  ([`roadmap-P47.21-held-unit-aa-notes.md`](roadmap-P47.21-held-unit-aa-notes.md)). Why two reps read their wider windows slower than the other three is
  unattributed.
- **The `--jobs 1` leg is not `--count-pair`'s `insert_held` row**: that row
  is the `parse` shape, stating no `--memory`, in the register's container;
  this leg states `parallel-scan-throughput`'s allowance in its container. A
  count and this wall are of one reader and one input, not of one argv.
- **A sitting takes about twelve minutes past the build**, its ten reps
  well inside `gosub`'s handoff threshold.
- **`47.3`'s gate command gains `held-unit-join`** beside the figures its
  first sitting named (`runs/p47.3-gate-20261206-0615/run.sh`); its baseline
  leg, `db7f54c0`, joins a held line on the runtime, with no round.
