# P8.5.1 — Every reader of the block accessors takes a run: notes

Slice 8.5.1 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "A run is a
block". No format change; no new decision — each reader treats a run as the
spec's block.

## What the next slices inherit

- **`DumpIndex::blocks`, `blocks_with_database` and `blocks_held` hold runs**
  (`pgdt-model`'s `span.rs`); `copy_block` and `blocks_and_runs_held` are
  gone. A reader wanting `COPY` blocks alone filters on `RowSyntax`, and none
  in production does.
- **`through_roots` holds the runs written through a root**, so the map's
  `PartitionsThroughRoot` finding names their offsets, and `table_read` no
  longer chains runs onto it. Its message and `Error::PartitionThroughRoot`'s
  say "blocks" for both.
- **A run closes in `map_forward` as a block does** (`close_block`): its
  `RunEnd` splices, takes the throttled save and the
  cancellation check, and settles a cold query's target, at
  `RunEnd::end_line`, the line the scanner stood on after the run's last line
  (`Run::end_line`) — the scanner reads blank lines past a run before it ends
  one, so its own line there is past the run's end. So a forward pass now
  resumes past a run as past a `COPY` block (D176 says so), and
  `KD178` reaches a hand-written dump ending on a run.
- **`pgdt info` lists each run** as its table's block: a `written as: INSERT
  statements` line (under `standard_conforming_strings off`, said so), an
  `unread by a query:` line per statement its record names, by line, offset
  and construct (`labels::unread_statements`, which `--json`'s `resolution[].unread`
  carries too), a refused field a parse went past named by its `;` line and
  tuple, and under `--detail` its `longest hold` and `checkpoints`. The
  totals count runs apart. `8.8`'s floor changes which statements the
  `unread` lines name.
- **The calendar check refuses a cache whose only census is a run's**, as
  `a_cache_counted_under_another_calendar_is_refused` now holds over the
  `statistics` schema's `inserts` set.
- **The provider differential**:
  `a_run_s_table_states_its_copy_block_s_statistics`
  (`datafusion-pgdump`'s `tests/statistics.rs`) holds every generated `INSERT`
  set's tables' column types and scan statistics to their `COPY` reference's,
  a float bound's `-0` read as `0` and a float column's distinct count left
  out.

## Negative results

- **A float column's distinct count cannot be held across the two dumps**:
  a run reads `pg_dump`'s `-0` as `0`, so where a column holds both zeros
  the emitted texts' dictionaries differ by one.
- **A root or partition a plain run writes through the root in another
  column order states other statistics than its `COPY` dump** (`public.swap`,
  `public.shuffle`): its values read in the root's columns, held to the
  restore by `pgdt-query`'s `run_reads.rs` and `descendants.rs` instead.
