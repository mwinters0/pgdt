# P8.3.4 — The partition-order warning: notes

Slice 8.3.4 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "Which
columns a run has", earned by 8.3's split. No cache-format bump: the finding
is derived, as every map finding is (`derived_diagnostics`).

## What the next slices inherit

- **`DiagnosticKind::PartitionColumnsReordered`**, one per partition, from
  `DumpIndex::reordered_partitions` (`pgdt-model`'s `span.rs`): a run holding
  rows, through a root, its TOC entry naming the partition, the DDL declaring
  both in different orders, and the run's columns the root's in the root's
  order. That last test is what tells a plain run from a `--column-inserts`
  one, whose columns are the partition's own (I101); nothing persisted says
  whether a statement named its columns. It names the root, the partition,
  both declared orders, generated columns included, and the runs' offsets.
  It is raised at every level, a `Warning`, and reaches every caller as the
  map's other findings do.
- **`swap`** in `scripts/fixture_schema_partitions.sql`: a root hash-partitioned
  on the enum whose two leaves are attached with `a` and `b`, both `text`,
  swapped, so whichever leaf the load routes a row to holds it reordered. Its
  plain sets' answers hold each row with `a` and `b` swapped against its
  `COPY` set's, which the test asserts: the reading `8.5`'s differential
  holds the root's read to.
- **I101** files `pg_dump`'s side: the partition's values in its own order
  under the root's name, the partition's DDL in its own order.
- **The regeneration moved the routing** (`runs/p8.3.4-regen/generate.log`):
  `shuffle_z` now holds rows, and its plain sets' restores fail, at 13 alone,
  and `feel_z` is empty from 14; `spread_z` is empty at every major. The 8.1,
  8.2.1, 8.3.12 and 8.3.13 notes and I100 now say so. `cache.rs`'s
  persisted-index digest is re-pinned, `CACHE_FORMAT_VERSION` unchanged.
- **The manual says nothing yet**: `8.5`'s row owes the warning beside
  `--inserts`'s reading.

## Negative results

- **A hand-written run naming the root's columns in the root's order is
  warned of too**: its columns cannot be told from a plain run's, and its
  values are read as the finding says. Recording whether a run named its
  columns would tell them apart, at a cache-format bump.
- **A run of no rows is not warned of**: it holds no value to read in either
  order, though its columns are the root's (`8.3.13`).
