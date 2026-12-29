# P51.8.1 — The fold over an archive's entry still being indexed: notes

A gathering or checking parse reads the `COPY` block of an archive's entry by several readers as its first pass decodes
it, where that pass is one decode: a custom archive's zlib, zstd or lz4 entry, a directory's `.zst` or `.lz4` file. The
rules are "D333" and "D345" ([`decisions.md`](../design/decisions.md)); the code is
`crates/pgdt-io/src/source/entry/compressed.rs` and its `cuts.rs`.

## What was tried and dropped

- **The first cut beginning the pass itself**, on a thread the runtime has for work that blocks, the leader waiting for
  the parcel. It cost an archive of 3,000 small tables 2 to 6%, about 20 microseconds of processor time an entry. An
  entry's first piece is one read alone instead, whose read begins the pass, which is what the fold already did wherever
  nothing is decoding (`Placed::Resting`). So a pass begins at a read alone, and no cut has to find a runtime.

## What changed besides

- **What stopped a pass is told to every read with its own kind** (`pgdt_core::internal::Repeated`), a whole dump's
  zstd, lz4 or gzip pass too, where a later read was told only that the pass does not continue past a failure.
- **A park says whether it gives back a pass** (`Terms`, off the bill): a replay's does and a mapping's does not. What a
  source holds for its readers is no longer told when one resumes, nothing having used it.
- **`Holdings::decodes_ahead` is the one test of whether a pass goes ahead**, asked by the pass, and by an entry's advice
  ahead of one.

## What did not move

- **A directory's `.gz` file** runs tasks, is one reader's, and is dropped at any park: 51.9's.
- **One job, two jobs and the metadata level**, and an entry's `INSERT` run, 51.8.3's.
- **An entry's unstated `--jobs`** is still one while nothing is indexed: 51.10's.

## Evidence

- `runs/51.8.1-entry-fold/README.txt`, by hand and no figure, its predictions written first, against 51.8's build.
  **Lz4 is over twice as fast from 4 jobs and gzip half as fast again from 3**; zstd is level at every count, its one
  decode the floor already, as a zstd dump's is. Every cache is the one the build before writes, and no stream is
  decoded twice.
- **An archive of 3,000 small tables is level, and holds about 2 MiB more for each job past three.** The parcel pool
  keeps three slots and one a reader, so parcels of entries gone by stay until that many are held. That is inside the
  bill, and is read off the code and the rise's shape, not off the pool.
- `crates/pgdt-mapping/tests/first_pass_ahead.rs` holds each kind of entry to one reader's map at several counts, whole,
  cut short and damaged, a directory's cut file condemning its own table alone; `crates/pgdt/tests/determinism.rs` the
  saved cache byte for byte.

## What the next slices inherit

- **51.8.2**: `runs/51.8.1-entry-fold/walls.py` takes a directory as well as a file. Its inputs are the `measure` cache's
  `control_fc_{gz,zst}.dump` and `/mnt/ssd/fedora/scratch/pgdump_query/51.8.1-entry-fold/`, which `archives.sh` beside it
  rewrites from 51.7's `c.sql`. All deletable after it.
- **51.8.3**: `pgdt_fixtures::wide_archive` writes an archive whose one entry holds as many rows as asked, stored any way,
  its stream damaged as the test says: of `COPY` rows, `INSERT`s being for that slice to add.
- **51.9**: `Reading::runs_tasks` is what leaves a `.gz` entry out, of the advice and of the park that keeps a pass.
