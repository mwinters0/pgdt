# P8.4.6 — A stated group size a power of two, and the run's size stated: notes

Slice 8.4.6 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "The row
unit, and the positions the map records", earned by `8.4.5`'s split
([history](../status/history/2026-11-24.md), "`8.4.5` split, `8.4.6` earned,
and placed before `8.4.2`"). A cache-format bump (`CACHE_FORMAT_VERSION`
102): a run's checkpoints under a stated size finer than the spacing are
chosen another way (D181). The fixtures' persisted indexes did not move,
`persisted_index_is_pinned_to_the_format_version` parsing at the default size,
which is the spacing.

## What the next slices inherit

- **A stated size is a `RowGroupSize`**, a power of two by construction
  (`RowGroupSize::new`, refusing zero and every other size with a
  `RowGroupSizeError`), held by `StatisticsSizing::Stated`. The CLI's
  `--row-group-size` refusal is that error's text, so the library and the
  CLI refuse alike. Every size a block's groups reach is therefore a power
  of two: stated, the default, doubled by a merge or halved by
  `predicted_group_size`.
- **The forward pass states each run's size** (`open::run_group_size`,
  called at `Event::RunStart` after the metadata's restatement): a parse's
  `gathered_size`, where its request tracks the run — asked over the columns
  the DDL declares but a generated one, or wherever the request gathers
  where the DDL declares none — and nothing for a query's pass. `8.4.2`'s
  recorders read the same request, opened at the run's first written row
  over the columns it founded, so a run its pass gathers has its group
  starts on checkpoints at every size.
- **The eager pass (`pgdt_fixtures::build_map`) states nothing**, gathering
  nothing, and places a run at the spacing; a parallel pass over a run (`8.7.5`) calls
  `run_group_size` as the serial pass does.
- **`determinism.rs`'s back-fill comparison compares every fixture again**
  (`every_fixture_backfills_to_the_cache_one_gathering_parse_writes`), the
  back-fill re-reading a run ([`8.4.4`](roadmap-P8.4.4-backfill-run-notes.md)).

## Negative results

- **The superset with no DDL is visible**: a request tracking only another
  table still places a no-DDL run finer than the spacing
  (`a_parse_places_a_run_s_checkpoints_at_the_size_it_gathers_it_at`'s last
  case), costing only extra checkpoints, as `8.4.5`'s notes foresaw.
- **A flag set's name does not say a fixture holds a run**:
  `emitters/dumpall-data-only` and `objects/omit` write `INSERT` runs at
  every major, and `pgdt_fixtures::holds_inserts`, naming the four `INSERT`
  flag sets, misses them; the carve-out reads the map instead.
