# P47.4 — two builds in one sitting: notes

What `47.3`'s gate and the A/A sitting inherit from the harness
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The gate"). The rule is [`../design/measurements.md`](../design/measurements.md),
"The apparatus"; the mechanism is `scripts/measurement/separation.py` and
`scripts/measurement/builds/checkout.py`.

## What landed, and what is left

The harness times a figure as a baseline commit's build and the tree's,
interleaved, and says which cells separate, reading an A/A as the spec's slice 4
states: a sitting whose two builds are one file's bytes (`builds.identical`)
counts a cell separating either way, prints the re-take for every figure holding
a counted cell, and reads "twice" as the same way twice
(`separation.counted`, `separation_table`). The interleave puts neither arm
first more often over a sitting: a leg's first arm alternates rep by rep, and
at an odd rep count each leg taken under several arms starts on the other arm
than the sitting's last such leg did (`Session._arm_offset` in `timing.py`), so
each cell's surplus rep alternates leg by leg. The A/A sitting, the row's proof,
is not taken: it is a reading, and a reading is taken from a commit, never from
a tree carrying its own apparatus uncommitted. It is the next round's, from the
commit landing this one, with the tree clean so `HEAD` is both builds' source:

```sh
cd scripts && uv run measure.py --alone --baseline HEAD --figure scan-throughput-cold,scan-throughput-warm,scan-throughput-nvme,chunk-size,parallel-scan-throughput,dynamic-filter-join,dynamic-filter-topk,projection-widths,predicate-terms,statistics-pruning,nested-end-to-end
cd scripts && uv run measure.py --separation <that sitting's runs/measure-* dir>
```

then the figures `--separation` names re-taken with the command it prints, and
`--separation <sitting> <re-take>`, which says whether any cell separates the
same way twice, refusing a re-take missing a cell the sitting counts.
`47.2`'s two sittings of those figures took about 1.9 hours on one build, so
the A/A is about twice that: detached, per `CLAUDE.md`, "Long-running
processes". The row is ticked as the spec's slice 4 says: no cell separating
the same way in both sittings, either way. A cell that does returns the gate's
rule to a grilling.

**The A/A's two legs are one file's bytes.** `HEAD`'s baseline, built from a
checkout of it into its own target dir, is the tree's register build byte for
byte (`runs/p47.4-baseline-check/check.log`, made by `check.py` beside it, at
`b8335197`). So the A/A times one binary under two labels, and its sitting
records `identical` in `raw.json`'s `builds`. The baseline's target dir is now
built, so the A/A's baseline build is incremental.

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
  cold build there takes as long as a cold build of the shipped binary.
