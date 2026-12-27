# P51.3 — The rolling fold over a block: notes

A `COPY` block's pieces tile it at its source's cuts and fold in file order as they finish, the next one cut as one
folds: "D52" ([`decisions.md`](../design/decisions.md)), `run_region` (`crates/pgdt-mapping/src/interior.rs`). The probe
times laps, "D201" and `Laps` (`crates/pgdt-mapping/src/interior/width.rs`).

## What is left of `KD252`, which 51.3.1 takes

**One reader always waits where decoding is most of the work**: a pass takes about (decode + scan) / (W - 1) a piece, so
two readers of a compressed file take about one's time. The rule that frees it is P51's spec's, "The scheduler", its
rejected alternatives beside it. `runs/51.3-rolling-fold/` holds the readings: `README.txt` each prediction and what
refuted it, `xz.log`, `zst.log` and `plain.log` the tree before against after, `extra-*.log` and `level.log` a trial
with one piece more out whatever the pieces are doing, `trial.py` putting that change in and out.

**The trial is not the rule, and its gain is not all the idle reader's.** Busy threads, CPU over wall, at the data
level, the fold as built and then the trial (`level.log`):

| Jobs | `.xz` | zstd | lz4 |
|---|---|---|---|
| 2 | 1.36, 2.58 | 1.71, 2.87 | 1.95, 2.89 |
| 4 | 3.70, 4.55 | 3.88, 4.59 | 3.75, 4.52 |
| 8 | 6.89, 7.48 | 7.35, 7.75 | 6.72, 7.50 |

It holds 33 to 38 MiB more over `.xz` and 13 to 41 over zstd at the metadata level, 12 to 52 over the three at the data
level: about a parcel and a decoder, one decode more in flight, by arithmetic and no attribution.

**What a waiting piece holds**: no parcel, `Piece::scan_on` dropping its bytes before the next read, and no decoder,
`Standing` keeping those of the seated readers; its carried line, drawn on the ledger past a chunk, its recorder, and a
blocked thread.

**What 51.3.1 meets in the code**:

- **A read can cross a piece's limit before its own rows are scanned.** `PartitionRead::first` ends the first read at
  its parcel's end and each after it is a chunk, so in a pallet of several parcels the read crossing the limit waits on
  the neighbour's parcel with rows of the piece's own unscanned. Reads end at the limit there.
- **A framed entry inside a whole-file codec is left out** (`EntrySource::partitions`): the spec's "What it leaves" says
  why. `KD252` is rewritten to a run and that entry as 51.3.1 lands, and as 51.6 lands to that entry alone, unowned,
  promoted by a reading of such an archive parsed at several workers that shows readers idle.
- **The ledger's parks are carved for the width** (`Terms::of`, its falls one a reader), so `parks_for` asks at most one
  fewer than the width. With one piece more out, and the block's oldest holding a line past the room, a reader after it
  is left reading where "D163" parks them all.
- **A line longer than a parcel** can have the piece past the width decode a parcel itself, one decode past the bill.
- **Until 51.10 bills it**, the carried line is unbilled, up to a chunk. That and the decode above are each a register
  entry owned by P51 as 51.3.1 lands, unless it stops them, and `KD24` is not widened for either.

**What 51.3.1 is held to**: over `.xz` at the metadata level two readers at least 1.6 times as fast as one; busy threads
past the stated count by no more than a margin stated before the run, read there and over lz4 at the data level at two
and four jobs; resident level with this fold's, short of the trial's decode; and a test, over a source holding a
neighbour's decode, of the next piece cut meanwhile and never more pieces than the width reading rows of their own. And
a test of the ledger with a piece past the width out: once a line alone past the room is admitted, no reader standing
after its piece is left reading, whichever piece holds it, the oldest's being the case that fails without a fix.

## What the next slices inherit

- **51.4**: `run_region` cuts while fewer pieces are out than `Laps::width`, the one place a ramp goes. `KD22` stands:
  a block is still entered at its whole width.
- **51.6**: a run still drains, `read_run` handing each window to the probe as one lap, and `cut` and a `window_end` of
  several pieces are now its alone. A run's piece reads by chunks from its start ("D325"), so a read of its crosses its
  limit too, and must end there for 51.3.1's rule to free its reader.
- **A lap's first at a new width is set aside**: it holds the pieces out as the width moved. A closing lap counts the
  wait for the pieces read past the block.
- **51.10** bills the line carried by a piece past the width, once a pass, and strikes the entry 51.3.1 files for it.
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
