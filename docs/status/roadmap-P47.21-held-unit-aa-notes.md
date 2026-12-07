# P47.21 — the held-unit figure's A/A: notes

What `47.22` and `47.3`'s gate inherit from `held-unit-join` timed as two
builds ([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The gate"). How `--separation` reads an A/A is
[`roadmap-P47.4-two-builds-notes.md`](roadmap-P47.4-two-builds-notes.md); the
figure is [`roadmap-P47.20-held-unit-notes.md`](roadmap-P47.20-held-unit-notes.md)'s.
This row lands no code.

## What landed

**The A/A separates no cell, so nothing is re-taken.** It is
`runs/measure-20261206T234252/`, `held-unit-join` alone under `--alone
--baseline HEAD` at `cc176821` with the tree clean; its launch, log and handoff
are `runs/p47.21-aa-20261206-2333/`. `cd scripts && uv run measure.py
--separation ../runs/measure-20261206T234252` reads it: one file's bytes, 2
cells, none separating either way, 0.02 expected by chance. With no cell
counted the re-take set is empty, so no cell can separate the same way twice
and the row is ticked on one sitting, as `47.12`'s and `47.16`'s were. The
sitting is otherwise clean: exit 0, no failure or kill, `builds.moved` empty
for the figure, and `llc_balancing`'s knobs those `47.2`'s sittings recorded.

Read beyond the verdict, the tree's median is 0.996× the baseline's at
`--jobs 1` and 1.017× unstated. The tree is slower in 6 of the `--jobs 1`
cell's 25 rep pairs and 21 of the unstated cell's, where separating takes 0 or
25; one binary ran under both labels, so none of it is a verdict.

## What the gate inherits

- **The figure's apparatus carries through two builds unchanged**: its 4g
  container and allowance hold both arms, and every run under either arm
  reports one job at `--jobs 1` and the ceiling of 24 stating none
  (`raw.json`'s `runs`, `reported`).
- **Each unstated rep's settled width is recorded for the tree's arm alone**:
  `raw.json`'s `windows` and the cell's "settled at" are the primary arm's,
  and this sitting's baseline runs' records say no width. The gate excuses no
  cell for its width ([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
  "The gate"); every run's record keeps its widths under either arm since
  `47.23` ([notes](roadmap-P47.23-layout-test-notes.md)), for a stopped cell's
  attribution and its layout count. Here the
  tree's reps settled at 4/4/8/4/4, the width-8 rep the slowest, against
  `47.20`'s sitting, whose narrowest rep was its slowest; unattributed, and
  nothing concluded from five reps.
- **`held_problems` and `held_to` read the tree's arm alone** (`47.4`'s
  notes, "What the gate inherits"). Read by hand off the baseline's readings,
  `held_to` says what the tree's does: the unstated cell faster than its
  `--jobs 1` range.
- **A rep's kernel time is a large share of its wall**: `--jobs 1` reps spend
  about 38 s in `sys` of a 95–97 s wall, the unstated ones about 26 s of
  38–42 s, under either arm. Consistent with the per-line round `47.22`
  removes, whose cost is the kernel's wakes; nothing here attributes it.
- **The sitting took 33 minutes**: the baseline's build ten, then the
  figure's 20 reps 23 (`runs/p47.21-aa-20261206-2333/log`).
