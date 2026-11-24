# P8.4.5 — A run's checkpoints on the group windows: notes

Slice 8.4.5 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "The row
unit, and the positions the map records", earned by `8.4.1`
([history](../status/history/2026-11-24.md), "Decisions reviewed: a run's
checkpoints on the group windows, `8.4.5` earned"), split: the forward pass
stating its size is `8.4.6` (same entry, "`8.4.5` split, `8.4.6` earned, and placed before `8.4.2`").
A cache-format bump
(`CACHE_FORMAT_VERSION` 101): the same field, chosen another way (D181). The
fixtures' persisted indexes did not move, every fixture run being shorter
than the spacing.

## What the next slices inherit

- **A checkpoint is the first tuple in each window of the run's data but the
  run's first** (`Run::next_tuple`), a tuple's window
  `(RunTuple::offset - data_offset) / window`, the offset `8.4.2` hands the
  gatherer as the row's. So wherever `8.4.2` opens a group at a row whose
  window `Groups::open_row` changes, the row is a checkpoint, provided the
  group size is a multiple of the window — every size a pass states or a
  merge or a density re-read reaches, all powers of two at or past it.
- **A pass states the size with `ChunkEvents::gather_run(group_size)`**,
  said between a `RunStart` and the next event as `declare_run` is, and the
  window is the smaller of it and `ReadOptions::checkpoint_spacing`. A run
  nothing is said of is placed at the spacing; the forward pass says it of
  each run its request gathers (`8.4.6`).
- **A `DEFAULT VALUES` tuple first in its window is a checkpoint at its
  statement's start**, a head of none, its line the statement's
  (`Run::statement_line`). `Scanner::resume_in_run` takes an empty head
  there; the resumed run's first line is read as continuing it
  (`Run::at_statement`), its prefix unknown, so one after a `;` mid-line
  resumes too.
- **A resumed run counts windows from its block's data**, not from the
  checkpoint, and places none at the tuple it resumes at, so it places past
  it what the forward read placed. `Scanner::spaced` reaches a run it is
  resumed in.

## Negative results

- **The forward pass stating its size breaks the back-fill's equality until
  the back-fill re-reads a run**: a parse gathering at a finer size places
  finer checkpoints than a coarser parse back-filled at it, whose back-fill
  passes runs by, so `crates/pgdt/tests/determinism.rs`'s
  `every_fixture_backfills_to_the_cache_one_gathering_parse_writes` failed
  under `--row-group-size 32`, first on `fixtures/13/edge_cases/column-inserts.sql`;
  `8.4.6` holds such fixtures out of it until `8.4.4`
  ([history](../status/history/2026-11-24.md), "`8.4.5` split, `8.4.6` earned, and placed before `8.4.2`").
- **A tracked table cannot be told at a run's start from its columns**:
  they are founded at its first tuple. Asked over the columns its DDL
  declares, the request agrees wherever the DDL declares the table; with no
  DDL, stating the size wherever the request gathers places a superset,
  costing only extra checkpoints — the shape `8.4.6` inherits.
