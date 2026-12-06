# P47.19 — the back-fill cell's misses named: notes

What `47.20` to `47.22` and `47.3` sat again inherit from naming the strict
`INSERT` re-read's extra L1 data misses
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"Slices"; `47.17`'s notes, "The back-fill cell"). An attribution, no code. Every
reading is in `runs/p47.19-misses-20261206/`, each script stating what it reads
and what would falsify it: `control.sh`, `ibs.sh`, `build.sh`, `measure.sh`,
`measure2.sh`, `split.sh`, read by `where.py`, `sets.py` and `tab.sh`; the probe
builds' diffs are `variant-*.diff` and their binaries' digests `builds.sha256`,
each rebuilt by `build.sh` from `9010bd89` rather than kept, the span's legs
`legs.sha256`.

## The cell is gone at `9010bd89`, and the misses were never its cost

- **One sitting, five legs** (`five/`, three reps each, order rotated): the
  strict re-read at equal instructions, 227.10–227.19 G, takes 90.3–91.5 G
  cycles on the span's parent (`db7f54c0`), 94.3–95.0 G on its tree
  (`4814038a`) and 89.5–91.7 G at `9010bd89`, whose L1 misses, 0.70–1.08 G,
  are the tree's, 0.73–0.79 G, against the parent's 0.11–0.19 G. **The cell's
  cycles left with `47.18`, the one code commit between; its misses did not.**
- **Not by `47.18`'s second job a chunk**: `9010bd89` with that commit's
  back-fill hunk undone alone, the next chunk read in a job of its own again
  (`split/`, `variant-split.diff`), takes 89.9–90.6 G beside `9010bd89`'s
  89.2–90.7 G, the parent's 90.5–90.8 G and the tree's 95.0–95.5 G. **The
  candidate is layout**: the rest of `47.18`'s diff on this path is
  `ChunkedScanner`'s held read (`next`, `read_here`) and `run_reading`, beside
  the other readers' hunks, which move the fat-LTO binary's layout, and no
  instruction count moves with any of it — the signature of
  [`../design/measurements.md`](../design/measurements.md), "Two builds of one
  source can differ by layout", whose bisect over the hunks would land on
  whichever shifted the binary and explain nothing. Its test is an aligned pair,
  read only where the gate separates the cell again (the spec, "The gate").
- **Removing the misses moves no cycles**: a build seeding the kept thread's
  heap (below) misses 0.11–0.12 G times, the parent's count, at 91.0–91.3 G
  cycles, beside `9010bd89`'s 89.5–91.7 G. The extra misses are served near
  (IBS, of the tree's sampled misses: 2,069 from L2, 1,237 from elsewhere on
  the node, one from RAM), and cost no cycle the counter sees: `47.17`'s "the
  same order" account of them matched a size, not a cause.

## Where the misses come from: a fresh thread's heap

- **They crowd five of the 64 L1 sets.** IBS op sampling with data addresses
  (`ibs_op/swfilt=1/u`, user ops alone under `perf_event_paranoid` 2) puts
  3,307 of the tree's 193,763 sampled loads off L1 against the parent's 303 of
  194,154, two thirds of the tree's in sets 0–4 and three quarters in its eight
  busiest sets, against under half of the parent's (`where.py`).
- **What fills those sets is the first lines of blocks at 64 KiB-aligned
  heap addresses** (`sets.py`): the row's `COPY` text the check reads its fields
  from, the `INSERT` reader's state, its line, the row it writes, the statistics
  observer — each the first object of its size class on the kept thread, so the
  first block of a fresh mimalloc page — beside two lines of the kept thread's
  stack and one static: ten or eleven lines each taking 20 or more sampled loads
  in an 8-way set. On the parent's main thread, whose heap is not fresh when the
  re-read starts, most of them sit elsewhere in their pages.
- **Moved one candidate a build** (`build.sh`, from `9010bd89`): seeding the
  kept thread's heap before its first job, so no size class's next block sits at
  a page's start, takes the misses to the parent's (above) and IBS's sampled
  misses to 566, none of its busiest sets among 0–4; moving every job's frames
  `0x7c0` bytes down the kept thread's stack leaves them (0.58–0.73 G, 3,028
  sampled). The stack's lines are not what overfills the sets.
- **Not every kept thread's**: the non-strict serial `insert_run` scan, on a
  kept thread on the tree too, misses about as often on both legs at the
  metadata level (78–130 M) and less on the tree at the data level (1.71–1.82 G
  against 2.15–2.36 G) (`control/`). Which objects open a fresh page, and so
  which sets fill, is the reader's own allocation order.

## What the next rows inherit

- **No remedy row is owed for this cell**: at `9010bd89` there is no excess
  to remedy, and the grilling that admitted `47.17` and `47.18` admits no third
  row for a cost `47.18` removes
  ([`history/2026-12-06.md`](history/2026-12-06.md), "Decisions reviewed: the
  gate stopping the fix"). `47.3` sat again holds it, its `backfill-reread`
  `insert_run` cells being where a wall says so; nothing here is a figure.
- **A kept thread's fresh heap places a reader's first objects at page
  starts** on every reader's kept thread, a property of mimalloc's per-thread heaps. It cost
  this reader no cycles; a gate cell slower on an L1-bound reader after `47.3`
  is where it would show, and `sets.py` over an IBS recording is how it is read.

## Negative results

- **`L1-dcache-load-misses` is not a cost here**: two builds at one miss count
  differ by 3–4 G cycles, and two six or more times apart read alike. A miss
  excess is attributed by a build removing it and the cycles following, never
  by its size against a latency.
- **IBS's `--user-regs=sp` reads the kernel's stack pointer** for most samples
  under `swfilt`, so a stack address is told by the mapping holding it
  (`-d`'s mmap events), not by distance from the sampled SP.
- **`contained.py` mounts the host's `/usr/bin` over the image's** when a
  command names a path under `/bin`, which puts the host's `perf` in place of
  the image's; name the binary, not `/bin/…`.
