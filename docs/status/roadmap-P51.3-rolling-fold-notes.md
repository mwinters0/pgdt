# P51.3 — The rolling fold over a block: notes

A `COPY` block's pieces tile it at its source's cuts and fold in file order as they finish, the next one cut as one
folds: "D52" ([`decisions.md`](../design/decisions.md)), `run_region` (`crates/pgdt-mapping/src/interior.rs`). The probe
times laps, "D201" and `Laps` (`crates/pgdt-mapping/src/interior/width.rs`).

## One piece more out, whatever the pieces do, is not the freed reader

**With W pieces out and each counted until it is folded, one reader always waits where decoding is most of the work**:
a pass takes about (decode + scan) / (W - 1) a piece. [51.3.1](roadmap-P51.3.1-freed-reader-notes.md) frees that reader.
`runs/51.3-rolling-fold/` holds the readings: `README.txt` each prediction and what refuted it, `xz.log`, `zst.log` and
`plain.log` the tree before against after, `extra-*.log` and `level.log` a trial with one piece more out whatever the
pieces are doing, `trial.py` putting that change in and out.

**The trial's gain is not all the idle reader's.** Busy threads, CPU over wall, at the data level, the fold as built and
then the trial (`level.log`):

| Jobs | `.xz` | zstd | lz4 |
|---|---|---|---|
| 2 | 1.36, 2.58 | 1.71, 2.87 | 1.95, 2.89 |
| 4 | 3.70, 4.55 | 3.88, 4.59 | 3.75, 4.52 |
| 8 | 6.89, 7.48 | 7.35, 7.75 | 6.72, 7.50 |

It holds 33 to 38 MiB more over `.xz` and 13 to 41 over zstd at the metadata level, 12 to 52 over the three at the data
level: a parcel and a decoder, at two jobs mostly those of the reader the fold leaves idle, which its charge bills
([51.3.1's notes](roadmap-P51.3.1-freed-reader-notes.md)).

## What the next slices inherit

- **51.4**: `run_region`'s `cuts` holds the pieces out to `Laps::width` and the one past it, the one place a ramp goes.
  `KD22` stands: a block is still entered at its whole width.
- **51.6**: a run still drains, `read_run` handing each window to the probe as one lap, and `cut` and a `window_end` of
  several pieces are now its alone.
- **A lap's first at a new width is set aside**: it holds the pieces out as the width moved. A closing lap counts the
  wait for the pieces read past the block.
- **51.13**: `PROBE_MARGIN` stands on the table read over drained windows, and `measurements.md`'s tables and prose under
  "What the probe's windows read" keep their word until that figure is sat again. The harness reads both the old event,
  `scan window`, and the new, `scan lap`, a baseline leg saying the first.

## What was read

- **Each parcel of `.xz` is decoded once at the metadata level**, at one, four and eight readers (`count.log`,
  `one.log`); over lz4 at the data level some are decoded twice (`KD258`).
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
