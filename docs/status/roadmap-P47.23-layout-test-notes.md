# P47.23 — the gate's layout test: notes

What `47.3`'s gate inherits for a cell separating the same way twice
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The gate"). The rule is [`../design/measurements.md`](../design/measurements.md),
"The apparatus"; the mechanism is `scripts/measurement/cell_count.py`,
`scripts/measurement/builds/checkout.py` (`ensure_tree_binary`) and the run
record in `scripts/measurement/timing.py` (`Session.time_run`). An instrument:
no reading was taken, and none is owed; `47.3` is its first use.

## What the gate runs

- **`--separation <gate> <re-take>` names the next two commands** wherever a
  cell separates the same way twice in a sitting that is neither an A/A nor
  aligned: `measure.py --count-cells <gate> <re-take>`, and `measure.py --alone
  --baseline <rev> --aligned --figure <the cells' figures>`.
- **`--count-cells` counts the sitting's own two builds or refuses.** It
  rebuilds the baseline from its commit and the tree from the checkout,
  aligned where the sitting was, and refuses unless each digest is the one
  `raw.json`'s `builds` recorded. So the tree must not move between the gate's
  sitting and the count, and the baseline's rebuild leans on the image's
  builds being reproducible, which `47.4`'s A/A found them to be
  ([its notes](roadmap-P47.4-two-builds-notes.md), "What landed"). Given one
  sitting alone it counts every cell that sitting counts, which is how an
  aligned sitting, sat once, is read.
- **A count is the cell's recorded run under the counter**: its spec read off
  `raw.json`'s `runs`, its figure's container, staging and untimed builder
  built for each build, `release-profile`'s five reps, the build going first
  alternating rep by rep. A cold cell drops the page cache before each run, as
  its figure does; only the timed `/pgdt` is counted.
- **The verdict a row prints**: counts apart, the tree's more or fewer, is
  attributed as a stopped cell is; counts meeting are alike, and for a probed
  cell only where every counted run on both builds settled at one set of widths
  (the ceiling aside); counts meeting at different widths say nothing of
  layout. It prints and writes nothing; a long count is launched detached with
  its output under `runs/`.
- **`--aligned` builds both legs aligned**, the baseline into
  `alloc-builds/image/baseline-aligned` and the tree into
  `alloc-builds/image/tree-aligned`, their binaries `runs/pgdt-baseline-aligned`
  and `runs/pgdt-tree-aligned`, each asked what it is as the baseline is. Each
  is a cold build the first time, as long as the baseline's
  ([`47.4`'s notes](roadmap-P47.4-two-builds-notes.md), "Negative results").
  It refuses without `--baseline`, and where `PGDT_MEASURE_BIN` names another
  binary, which the aligned tree leg would silently replace. `raw.json`'s `builds.aligned` says which a sitting was, and
  `--separation` says it in its head.
- **Every run's record keeps a probed leg's windows and settled widths**
  (`windows`, `probe_status`) under either build, a killed run's what it said
  before the kill; `None` on a leg not run under the probe's environment.
  `Session.windows` and `statuses`, which the tables render, still hold the
  first arm's alone.

## Negative results

- **No count is taken inside a timed sitting.** Counting a figure's every leg
  on both builds would re-take the figure under a wrapper its walls were not
  timed under, and count cells that did not separate; the count runs after,
  on the cells alone.
- **No real sitting was counted or sat aligned here**: the tests and a dry run
  (`--alone --baseline HEAD --aligned --figure held-unit-join --dry-run`)
  exercise the path, and the aligned build's first real run is `47.3`'s.
