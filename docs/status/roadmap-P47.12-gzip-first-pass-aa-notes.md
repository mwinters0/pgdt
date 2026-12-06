# P47.12 — `gzip-first-pass`'s A/A: notes

What `47.3`'s gate inherits from `gzip-first-pass` timed as two builds
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The gate"). How `--separation` reads an A/A is
[`roadmap-P47.4-two-builds-notes.md`](roadmap-P47.4-two-builds-notes.md); this
row lands no code.

## What landed

**The A/A separates no cell, so nothing is re-taken.** It is
`runs/measure-20261206T034303/`, `gzip-first-pass` alone under `--alone
--baseline HEAD` at `e45608e9` with the tree clean; its launch, log and handoff
are `runs/p47.12-aa-20261206-0322/`. `cd scripts && uv run measure.py
--separation ../runs/measure-20261206T034303` reads it: one file's bytes, 24
cells, none separating either way, 0.01 expected by chance. With no cell
counted the re-take set is empty, so no cell can separate the same way twice
and the row is ticked on one sitting, as `47.4`'s was. The sitting is otherwise
clean: exit 0, no failure or kill, `builds.moved` empty for the figure, and
`llc_balancing`'s knobs those `47.2`'s sittings recorded.

Read beyond the verdict, the tree's median is lower in 10 cells and the
baseline's in 14, their ratio's geometric mean 1.001 over the 24. The cell
nearest separating is the zlib-ng-compat file at 23 jobs, the tree slower in 9
of its 49 rep pairs, where separating takes 0 or 49. Cells share a sitting, so
these are not independent trials, and none of it is a verdict.

## What the gate inherits

- **The figure's own apparatus carries through two builds unchanged**: its
  6g container and `--memory 4697620480` allowance hold both arms, and every
  tree leg's `scan started` line names as many first-pass workers as its
  `--jobs` asks. That line is read off the tree's arm alone (`47.4`'s notes,
  "What the gate inherits").
- **Its 24 cells are four writers' files, each at the plain `parse` floor and
  the five counts.** The 1 MiB chunk leg is a build of its own, taken once
  under the tree's arm and read by no cell, so D121's reopening is read in the
  gate off the tree's legs alone.
- **The sitting took an hour**: the two leg builds about ten minutes each,
  then the figure, whose chunk leg's build took thirteen before the first rep,
  and whose reps the zlib-ng level 1 file's legs dominate
  (`runs/p47.12-aa-20261206-0322/log`).

## Columns read beside the walls

- **The outcome column differs from the published figure's on two level-6
  files**, zlib-ng-compat reading `shared` and GNU gzip `oversubscription`
  where `055c8d27`'s sitting read `level` on all three. Each still reads the
  physical cap holding (`gzpass_verdict`), so D2's gzip clause does not
  reopen, and the 1 MiB chunk is beaten on all three level-6 files, so D121's
  does not either. In both sittings the upper counts sit a few percent over
  the physical count, about the `gzpass_beats` threshold, so which label a
  file takes turns on that rule rather than on anything the cap's verdict
  reads. The tree's arm of an unpublishable sitting, so nothing is folded in.
- **The zlib-ng level 1 file reads faster at every count than the published
  figure does.** Across sittings and commits that is no comparison (the spec's
  "The gate"); it is unattributed, and a two-build sitting against
  `055c8d27` is what would attribute it.
- **The apparatus line's I/O stall, up to about 42%, is machine-wide PSI over
  each container's window** ([`../design/measurements.md`](../design/measurements.md),
  "What link-time optimization buys the shipped build"). Its two highest are
  the baseline arm's first rep of the zlib-ng level 1 file at 23 and 24 jobs,
  each wall inside its cell's range; unattributed, nothing concluded.
