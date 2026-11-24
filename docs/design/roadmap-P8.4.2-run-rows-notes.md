# P8.4.2 — A run's rows recorded: notes

Slice 8.4.2 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "The row
unit, and the positions the map records". A cache-format bump
(`CACHE_FORMAT_VERSION` 103): a run's record now holds what its pass recorded
of its rows (D182).

## What the next slices inherit

- **`open::OpenRun`** records a run's rows as `open::open` records a block's,
  under the pass's `Policy`: opened at the run's first written row, its header
  the columns the scanner founded (`ChunkEvents::run_columns`), or at its end
  for a run of no rows, so an empty run records what an empty block does.
  `Builder::on_run_end` now takes that record and completes it with the run's
  count, findings, checkpoints and longest hold. The forward pass and
  `pgdt_fixtures`' eager pass drive it; a run is read on the leader's loop,
  never offered to the interior, and its rows are never streamed, the
  scanner holding each written row whole (D175).
- **A row's offset is its tuple's** (`RunTuple::offset`, a `DEFAULT VALUES`
  tuple's `DEFAULT`), so a group's window is counted as a checkpoint's (D181),
  and `OpenRun::finish` asserts each group starts at one in a debug build
  (`open::groups_start_on`). `crates/pgdt-mapping/tests/run_rows.rs` holds it
  over every fixture run at a stated 32 and 1024 bytes and the default, under
  a spacing of 256.
- **A run holding an unwritten tuple, an unread statement or a `\v` keeps
  nothing it recorded** but what [`8.4.8`](roadmap-P8.4.8-unkept-run-check-notes.md)
  keeps: no census, statistics or check; its count, findings, checkpoints and
  longest hold stay. What it raises is D182's.
- **A refused field fails the pass**, raised as its statement closes and
  named by it ([`8.4.7`](roadmap-P8.4.7-statement-raise-notes.md)).
  `pgdt_fixtures::REFUSED_FIELDS` now lists 13's three plain `partitions` sets,
  whose load routes a `shuffle` row to `shuffle_z`, so `int4in` meets `three`
  in `id` (I101); a `RefusedField` states the majors holding it, the other
  majors hashing every row to `shuffle_a`.
- **Every fixture run records its `COPY` reference's census, rows and each
  column's NULLs**, gathered as one group under `ignore`, but TS5's and TS8's
  chunk and root; the comparison is `8.5`'s differential in miniature, and
  bounds, dictionaries and sums are left to it, a float `-0` restored as `0`
  being its known difference.
- **Nothing reads a run's record yet**: runs are out of the block accessors,
  so `info --detail`, pruning and the provider meet none (`8.5`). A back-fill
  passes runs by (`8.4.4`), so `determinism.rs`'s carve-out stands.

## Negative results

- **A run's columns are not known at its `RunStart`**: with no DDL they are
  founded at its first tuple, and a hand-written run's order is its first
  statement's, so a recorder opened over the DDL's columns there would census
  and gather the wrong width or order.
