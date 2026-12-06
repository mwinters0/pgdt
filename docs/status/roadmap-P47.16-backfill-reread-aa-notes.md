# P47.16 — `backfill-reread`'s A/A: notes

What `47.3`'s gate inherits from `backfill-reread` timed as two builds
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The gate"). How `--separation` reads an A/A is
[`roadmap-P47.4-two-builds-notes.md`](roadmap-P47.4-two-builds-notes.md); the
figure is [`roadmap-P47.15-backfill-reread-notes.md`](roadmap-P47.15-backfill-reread-notes.md)'s.
This row lands no code.

## What landed

**The A/A separates no cell, so nothing is re-taken.** It is
`runs/measure-20261206T052513/`, `backfill-reread` alone under `--alone
--baseline HEAD` at `627694cf` with the tree clean; its launch, log and handoff
are `runs/p47.16-aa-20261206-0514/`. `cd scripts && uv run measure.py
--separation ../runs/measure-20261206T052513` reads it: one file's bytes, 4
cells, none separating either way, 0.03 expected by chance. With no cell
counted the re-take set is empty, so no cell can separate the same way twice
and the row is ticked on one sitting, as `47.4`'s and `47.12`'s were. The
sitting is otherwise clean: exit 0, no failure or kill, `builds.moved` empty
for the figure, and `llc_balancing`'s knobs those `47.2`'s sittings recorded.

Read beyond the verdict, the tree's median is higher in 3 of the 4 cells, their
ratio's geometric mean 1.024. The cell nearest separating is the `INSERT` run
stating no count, the tree slower in 22 of its 25 rep pairs, where separating
takes 0 or 25; next is the `COPY` block stating no count, 19 of 25. One binary
ran under both labels, cells share a sitting, and a sub-second cell's reps
spread over about a tenth of its median, so none of it is a verdict.

## What the gate inherits

- **The figure's apparatus carries through two builds unchanged**: its 4g
  container and allowance hold both arms, and each arm's untimed builder is
  that arm's build, so a baseline leg checks the baseline's own cache.
- **`backfill_problems` reads the tree's arm alone** (`47.4`'s notes, "What
  the gate inherits"), but `raw.json`'s `runs` carries every run's closing
  counts under either arm. Read by hand here, all 40 report one block checked
  and none re-gathered.
- **`held_to`'s verdict is tabled for the tree's arm alone.** Read by hand
  off the baseline's readings it says what the tree's does: the `COPY` block's
  unstated cell faster than its `--jobs 1` range, the `INSERT` run's within it.
- **The sitting took half an hour**: the baseline's build about ten minutes,
  then the figure's 40 reps, each behind its builder, about twenty
  (`runs/p47.16-aa-20261206-0514/log`). The gate's sitting holds the figure
  at that cost beside the others.
- **`raw.json`'s `resolved_jobs` and `resolved_budget` stay the builder's**
  under the baseline's arm too: every run, either arm, reads `1`.
