# P8.2.1 — Every `INSERT` set of its reference's load: notes

Slice 8.2.1 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), earned by
8.2's split ([its notes](roadmap-P8.2-tuple-reader-notes.md)). No crate code
but the test.

## What the next slices inherit

- **`objects`, `partitions` and `timescaledb` are regenerated whole** at every
  major, TimescaleDB at its pins (`runs/p8.2.1-regen/generate.log`), so every
  generated `INSERT` set is of its `default.sql`'s load, and
  `insert/tests/fixtures.rs` holds every row of every set byte for byte but two
  tables'. `OTHER_LOAD` is struck.
- **Two tables are answered otherwise by the server, not by the load**, and
  `ANSWERED_OTHERWISE` holds each run to its own row count, failing once it
  equals the reference's. `pg_dump --inserts` reads a table by `SELECT … FROM
  ONLY`, its `COPY` by `COPY … TO`, and TimescaleDB answers the two apart:
  - **2.21.4's `hypercore` chunk** (`_hyper_6_20_chunk`, at 15): its block is
    empty and its rows are batches in `compress_hyper_7_21_chunk` (TS5), but
    the access method answers `ONLY` it with every row, so the run writes the
    seven rows decompressed beside the batches, and a restore holds fourteen
    (`fixtures/15/timescaledb/inserts.answers.tsv`).
  - **2.31.0's hypertable root** (`public.metrics`, at 18): its block holds the
    root's own row, but the planner plans `ONLY` a hypertable as empty from
    2.28 (TS8), so the run holds none and the restore loses it.
  8.5's differential holds both to their runs' own counts and the restore's
  answers (the spec's "What verifies it"); `pgdt` owes neither a finding
  (D134).
- **The hash-on-enum routing is the load's**: at 13 this load sends every
  `shuffle` row to `shuffle_a`, so its `inserts` and `on-conflict-do-nothing`
  restore whole and only 14–18 hold `shuffle_z`'s refusal; the value each
  error names differs by major. The routing follows the enum's OIDs, which
  the server assigns at load, so a later regeneration may move it.
- **What moved besides the rows**: every set's `\restrict` key, `now()` values,
  large-object and chunk OIDs, `creation_time`s, and each partition's rows and
  answers in `partitions`; `cache.rs`'s persisted-index digest is re-pinned,
  `CACHE_FORMAT_VERSION` unchanged, no dump saving other bytes.
