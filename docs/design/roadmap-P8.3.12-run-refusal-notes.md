# P8.3.12 — A query of a run's table refuses by name: notes

Slice 8.3.12 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md). A cache-format
bump (`CACHE_FORMAT_VERSION` 93), for the marker fix below.

## What the next slices inherit

- **A run's table is listed and refused, `Error::InsertRuns`**, naming the
  table and every run a read of it reaches by its `header_offset`. The one
  place is `pgdt-query`'s `dump/descendants.rs`: `listed_tables` lists a run's
  table and its declared ancestors as a block's, and `table_read` settles a
  `Refused::Runs` per mode by `through`'s derivation — with its descendants a
  run of it or of a descendant, or one through a root holding either; alone a
  run of its own rows, never one through a root it is. It takes precedence over
  the other refusals. Every front end meets it through `Table::read`: `Dump::table`
  and a cold pass's `Table::settle` hand the table back, and its `schema`,
  `summary`, `line_charge` and `plan` refuse; the provider's catalog lists none
  of them and reports each as a `RefusedTable`, as `pgdt sql` prints; `STORED
  AS PGDUMP` and `pgdt query` refuse. Its remedy is the user's own (no
  `--inserts` at dump time), so neither front end spells one. `8.5` deletes the
  variant with `Refused::Runs`.
- **`DumpIndex::blocks_and_runs_held`** replaces `runs_with_database`: every
  block in file order, runs included, beside its database and the partition
  it holds; `blocks_held` is it filtered to `COPY`, and `databases` counts a
  database a run holds rows in, so a plain `--inserts` dump has its unnamed
  one, which the provider registers a catalog for. A TimescaleDB database so
  counted states its catalog unreadable, as a `--create --inserts` dump's
  named one already did: the catalog's rows are runs, which `Catalog::of`
  does not read. `8.5` drops the filter.
- **A cold query of a run's table maps to the file's end before refusing**:
  `target_settled` (`pgdt-mapping`'s `forward.rs`) counts `COPY` blocks only
  and no `RunEnd` splices, so no run settles a target. Correct and slower;
  `8.5` teaches the forward loop a run when it reads one.
- **A `-- load via partition root` marker no statement consumed is dropped at
  the next TOC entry's header, a data entry's included** (`map.rs`,
  `feed_line`): a hash-on-enum
  partition whose rows `pg_dump` wrote all in a sibling's run writes its own
  entry with the marker and no statement, and the marker passed to the next
  table's run — `public.hollow` in `fixtures/14/partitions/inserts.sql` — so
  that run claimed to be written through `public.feel` while naming itself. A
  `COPY` dump writes a header for every entry, which consumed it. `8.3.13`'s
  zero-row run will consume the marker as such an entry's own.

## Negative results

- **`runs_refused`'s unlisted exception is `8.3.13`'s**: such a partition
  (`feel_z` above) is unlisted though its restore holds rows routed from a
  sibling's run through the root, a read of it finding no such table rather
  than short rows. Its zero-row run lists it, refused through its root.
