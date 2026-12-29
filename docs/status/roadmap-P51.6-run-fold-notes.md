# P51.6 — An `INSERT` run's loop joined to the fold: notes

One driver, `run_region`, reads a block and a run (`interior.rs`, `Pieces`); a run's half is `Statements`
(`interior/run.rs`). The rules are "D199", "D341", "D342" and "D343" ([`decisions.md`](../design/decisions.md)).

## What changed besides the loop

- **A cache mapped by several readers could hold a wrong checkpoint, and queries off it failed.** Where a piece was
  entered exactly from the exit of a guessed one, both inside one statement, `RunFold` kept the piece's entry as the
  statement's start. A query resuming there said the file had changed since it was scanned. It takes a statement wider
  than a piece and no refuted guess: seen at 4 KiB chunks and groups, and not on the one dump tried at the defaults.
  `RunFold::piece` now names the statement's own start always.
- **The cache format is 140 for it**, since a cache of 139 may hold such a checkpoint. A build from here refuses the
  two koji archive caches kept for P58, though a koji dump holds no `INSERT` run
  ([inbox](../design/roadmap-P58-cost-of-shape-inbox.md)).

## Evidence

- `runs/51.6-run-fold/README.txt`, a reading by hand and no figure: over `.xz`, blocks of 24 MiB, a run maps 1.62, 2.16
  and 2.32 times as fast at 2, 4 and 8 jobs as 51.4.6's build does, at the memory its readers are billed. A plain dump
  is faster at 4 and level elsewhere, and one job is level.
- **Its zstd leg tested nothing**: a whole-file zstd's first pass has no index, so its run is read serially, and a
  back-fill reads a run serially too. A run split over pallets of several parcels is held by
  `tests/parcels_alive.rs` alone, on decodes, never on time.
- `mutations.py` takes each part out in turn and each then fails a test (`mutations.log`; `mutations-2.log` for the two
  whose tests changed after it). `defect.log` is the checkpoint's, before and after.
- **Two caches are not compared by their hashes**: each holds a random id. `tests/determinism.rs`'s `held` strips it.
- The inputs, `/mnt/ssd/fedora/scratch/pgdump_query/51.6-run-fold/`, are deletable.

## What the next slices inherit

- **51.8**: a run's piece answers its reader's read at the file's end as a block's does, and `run_ends_in_hand` lexes
  the chunk in hand alone.
- **A run whose first line was carried in from an earlier chunk is not looked for in hand**, which costs it one read.
- **51.10.1**: `KD262` and `KD263` are a run piece's too. Over a source declining the read on a reader's thread, two
  readers hold one parcel more than they are billed.
- **51.11**: over such a source, a fetched one's, a run holds no parcel and tells no place, so some are decoded again
  (`KD270`), how many being the threads' scheduling, which no test bounds. A framed entry is never cut there
  (`EntrySource::partitions`).
- **51.13**: a run's laps are now cut by its fold, as a block's are. `parallel.py`'s text for the `INSERT` leg says so
  already, and `measurements.md`'s rendered line keeps its older words until the figure is sat again.
