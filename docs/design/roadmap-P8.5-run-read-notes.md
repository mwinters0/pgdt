# P8.5 — The replay reads a run whole: notes

Slice 8.5 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "A run is a
block", split: what landed is the query path reading a run whole from its first
statement; every other reader of the block accessors is `8.5.1` and a run
entered at a checkpoint `8.5.2`
([history](../status/history/2026-11-24.md), "P8.5: split, `8.5.1`–`8.5.2`
earned"). No format change. The mechanism is D185.

## What the next slices inherit

- **`table_read` (`pgdt-query`'s `dump/descendants.rs`) takes a run as a
  block**, off `DumpIndex::blocks_and_runs_held`; a run written through a root
  refuses as the root's blocks do (`KD158`), the through-root loop chaining
  runs onto `through_roots`' blocks, whose finding (`tiling.rs`) still names
  `COPY` blocks alone. `8.5.1` folds both into `through_roots`.
- **`Error::InsertRuns` is gone; `Error::InsertStatementUnread`** names the
  first statement a read cannot take of the first such run a read reaches —
  the earlier of its `unread_statement` and `vertical_tab_statement` — by
  `address.line.after(lines)`, its offset and `Construct::describe`. `8.8`'s
  floor lifts the `\v` half.
- **`Segment::syntax`** says what a segment's scanner resumes under. A run's
  segment is always `SegmentEntry::Header` at its `data_offset`, whole:
  `cut_blocks` never cuts one, `prune_blocks` keeps one whole or as an empty
  run of groups, `DynamicBlock::new` gives one no pruning, and
  `Segment::resumed_at` keeps one whole. `8.5.2` replaces each with a
  checkpoint.
- **A token paused in a run carries `InCopyResume::in_run`** and the tuples
  read; the replay re-reads the run from its start and passes them by
  (`RunRead::skip`). `8.5.2` resumes at the checkpoint before the pause.
- **`RowBatcher::rows_written`** and **`push_written_row`**: a run's rows
  copy every field and count the tuple's bytes as their span, the
  `bytes_in_batch ≤ span` assertion `push_row`'s alone, and
  `OFFSET_CUT_BYTES` installed unless `max_bytes` implies it.
- **A refused field** (`RunRow::refused`) a typed read decodes, filters on,
  or might under a dynamic filter fails it at `RunStatementEnd`, or at
  `RunEnd`'s `unclosed`, as `Error::InsertFieldRefused`, the statement's later
  rows not pushed; its declared type is the DDL's. A strings read reads it.
- **The TimescaleDB catalog and `root_rows` read runs**, so a
  `--column-inserts` dump's catalog resolves; a plain `--inserts` one's names
  `column<N>` and does not, so a table with descendants there refuses read
  with them and a compressed chunk reads alone unchecked, as under any
  unreadable catalog (D137).
- **Every other block accessor still holds runs out** (`copy_block` in
  `pgdt-model`'s `span.rs`): `pgdt info` lists none and counts none, the
  calendar check reads none, a cold query of a run's table maps to the file's
  end (`target_settled`). `8.5.1`'s.

## Negative results

- **A run's written row may outgrow its tuple** — a bare `1e300` written as
  its 301 digits — so its text is not within its span and a span cap does not
  imply `OFFSET_CUT_BYTES` for it.
- **The differential cannot hold a plain run of a table its DDL declares
  nowhere to its block's schema**: it names its columns `column<N>`
  (`roadmap-P8-inserts.md`, "Which columns a run has"), TimescaleDB's catalog
  tables among them; `tests/run_reads.rs` compares their columns alone.
- **`with_query` of the hand-written `refused` dump reads short of its
  restore** (`KD188`): its `WITH … INSERT` opens no run, and until this slice
  the refusal of every run's table hid it.
