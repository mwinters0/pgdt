# P51.3 — The rolling fold over a block: notes

A `COPY` block's pieces tile it at its source's cuts and fold in file order as they finish, the next one cut as one
folds: "D52" ([`decisions.md`](../design/decisions.md)), `run_region` (`crates/pgdt-mapping/src/interior.rs`). The probe
times laps, "D201" and `Laps` (`crates/pgdt-mapping/src/interior/width.rs`).

## What is left of `KD252`

**One reader always waits**, so the spec's claim that the fold closes `KD252` does not hold: a pass takes about
(decode + scan) / (W - 1) a piece. Two readers of a compressed file still take about one's time. What to do is under
STATUS's "Decisions worth another look", and 51.3.1 is its slice. `runs/51.3-rolling-fold/` holds the reading:
`README.txt` each prediction and what refuted it, `xz.log`, `zst.log` and `plain.log` the tree before against after,
`extra-*.log` a trial with one piece more out, `trial.py` putting that change in and out.

## What the next slices inherit

- **51.4**: `run_region` cuts while fewer pieces are out than `Laps::width`, the one place a ramp goes. `KD22` stands:
  a block is still entered at its whole width.
- **51.6**: a run still drains, `read_run` handing each window to the probe as one lap, and `cut` and a `window_end` of
  several pieces are now its alone. A run's fold inherits the waiting reader too, unless 51.3.1 settles it first.
- **A lap's first at a new width is set aside**: it holds the pieces out as the width moved. A closing lap counts the
  wait for the pieces read past the block.
- **51.13**: `PROBE_MARGIN` stands on the table read over drained windows, and `measurements.md`'s tables and prose under
  "What the probe's windows read" keep their word until that figure is sat again. The harness reads both the old event,
  `scan window`, and the new, `scan lap`, a baseline leg saying the first.

## What was read

- **Each parcel is decoded once** at one, four and eight readers (`count.log`, `one.log`).
- **A plain file reads level or faster at every stated count, and an unstated one settles at 8 or 16 under either
  tree.** The one-job legs differ by nothing the program does: 3 MiB of resident followed the binary's file, gone when
  both were copied afresh (`plain-swapped.log`).
- **The statistics account holds over the fold**, pieces gathering while one is folded in: twelve passes of its test, six
  of them two at a time, and 51.2's trial over the fold, its fault still found (`account.log`).

## The instrument's fault, found on the way

**An `introspect` build crashed on a strict metadata parse at two jobs.** `Reader::free_attributed` left a check's walks
to be freed in whatever scope dropped the reader, so the live count of statistics fell below zero, on the drained loop
as on this one and serially too, and an addition crossing zero panicked inside the allocator. Fixed, with four legs of
`crates/pgdt/tests/statistics_account.rs` that fail without it. The shipped build has no such count. A reading of
`statistics_live_bytes` or its worst cases taken off a strict parse before this was wrong; the account's own was not.
