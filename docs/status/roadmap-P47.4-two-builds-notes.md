# P47.4 — two builds in one sitting: notes

What `47.3`'s gate inherits from the harness and its A/A sitting
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The gate"). The rule is [`../design/measurements.md`](../design/measurements.md),
"The apparatus"; the mechanism is `scripts/measurement/separation.py` and
`scripts/measurement/builds/checkout.py`.

## What landed

The harness times a figure as a baseline commit's build and the tree's,
interleaved, and says which cells separate, reading an A/A as the spec's slice 4
states: a sitting whose two builds are one file's bytes (`builds.identical`)
counts a cell separating either way, prints the re-take for every figure holding
a counted cell, and reads "twice" as the same way twice
(`separation.counted`, `separation_table`). The interleave puts neither arm
first more often over a sitting: a leg's first arm alternates rep by rep, and
at an odd rep count each leg taken under several arms starts on the other arm
than the sitting's last such leg did (`Session._arm_offset` in `timing.py`), so
each cell's surplus rep alternates leg by leg.

**The A/A, the row's proof, separates no cell, so nothing is re-taken.** It is
`runs/measure-20261205T035912/`, every gate figure under `--alone --baseline
HEAD` at `1a292b13` with the tree clean; its launch, log and handoff are
`runs/p47.4-aa-20261205-0349/`. `cd scripts && uv run measure.py --separation
../runs/measure-20261205T035912` reads it: one file's bytes, 139 cells, none
separating either way, 1.33 expected by chance. With no cell counted the
re-take set is empty, so no cell can separate the same way twice and the row
is ticked as the spec's slice 4 says. The sitting is otherwise clean: exit 0,
no failure or kill, `llc_balancing`'s knobs those `47.2`'s sittings recorded.

Read beyond the verdict, the same `raw.json` gives no sign of a label effect
short of separation: the tree's median is lower in 73 cells, the baseline's in
58, tied in 8, their ratio's geometric mean 0.996 over the 139; two cells sit
one rep pair from separating, one each way (`nested-end-to-end`'s
`query-strings`, the tree's faster; `parallel-scan-throughput`'s `control_xz`
at eight jobs, the baseline's). Cells share a sitting, so these are not
independent trials, and none of it is a verdict.

**The A/A's two legs are one file's bytes**, by digest in `raw.json`'s
`builds`, though staged under two tags: `HEAD`'s baseline, built from a
checkout of it into its own target dir, is the tree's register build byte for
byte (`runs/p47.4-baseline-check/check.log`, made by `check.py` beside it, at
`b8335197`). So the A/A times one binary under two labels and two paths, which
is what a two-build sitting holds constant apart from the build.

## What the gate inherits

- **`--baseline` refuses a commit that is not an ancestor of `HEAD`** or that
  builds under another image. It does not refuse a commit outside P47: the
  harness cannot tell P47's rows from others. The sitting records, per figure,
  every commit between the baseline and the tree touching that figure's
  declared paths, and every uncommitted declared path, in `raw.json`'s
  `builds.moved` and the log's head. `47.3` holds that list to P47's rows.
- **Only legs of the shipped binary are taken twice** (`pgdt`, `pgdt sql`).
  A `dd` floor or an instrument build is one program under both builds, so it
  is taken once. Its key is absent from the baseline's arm, and `--separation`
  reads no such cell.
- **`parallel-scan-throughput`'s prebuilt cache is built by each build for
  itself.** The baseline's is written beside the tree's as
  `<input>.baseline.pgdt`, because a cache is refused by any build but the one
  that wrote it. Every other figure's untimed builder runs in its leg's
  container, so it is already the leg's build.
- **Only the tree's legs are checked as a figure checks its own.** The
  answer digests, the readers a pass ran and the probe's windows are read off
  the recorded arm alone (`Session.reported`, `windows`, `statuses`), so a
  baseline leg answering differently is not caught. For the A/A the two builds
  are one source. For the gate, the fix's rows have their own tests.
- **A baseline leg killed by the OOM killer runs no gate twin.** The twin is
  the tree's `system` build, which says nothing about the baseline's.
- **The gate counts slower cells alone; `--separation` prints the faster
  ones beside them, never as the verdict**, and given a re-take says how many
  of them it holds, since the printed re-take names the slower cells' figures
  alone. Its exit status is 1 only where a counted cell separates the same way
  in both sittings. An A/A is told apart by `builds.identical` alone, so the
  gate's sitting, its builds differing, can never be read as one.
- **What chance alone separates is printed**, summed over the sitting's cells
  at their own rep counts, so a count of separated cells is read against it.

## Negative results

- **No cell is balanced at an odd rep count, only the sitting.** One arm of a
  leg taken three or five times goes first once more whatever the order; the
  offset makes which arm that is alternate across legs, so an order effect
  cannot sit on one label sitting-wide, but a single cell still carries it.
- **`--count-pair`'s checkout and image refusal moved into
  `builds/checkout.py`**, so the two comparisons of another commit's build
  share one checkout and one refusal. `count_pair_image_refusal` is
  `checkout.image_refusal`. No behaviour changed.
- **The baseline's build target is `alloc-builds/image/baseline`**, and its
  binary `runs/pgdt-baseline`, overwritten by the next two-build sitting. A
  cold build there takes as long as a cold build of the shipped binary, and a
  warm one still recompiles every workspace crate, the checkout being fresh:
  the A/A's took 9m55s before its first rep (`runs/p47.4-aa-20261205-0349/log`'s
  head), its dependencies reused.
