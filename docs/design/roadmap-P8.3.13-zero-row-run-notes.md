# P8.3.13 — The zero-row run: notes

Slice 8.3.13 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "A run is a
block". A cache-format bump (`CACHE_FORMAT_VERSION` 94): an `--inserts` dump's
table holding no rows is now a block where it was none.

## What the next slices inherit

- **The scanner, not the map builder, reads the run of no rows**
  (`scan/run.rs`, `Entry`; D174): it opens at a `-- Data for Name: …; Type:
  TABLE DATA` line beginning between tokens with no statement in flight, and
  is handed out as an ordinary `RunStart` and `RunEnd` with no `RunTuple`
  between, so every pass already handling a run — the forward pass, the eager
  pass, the preamble prepass's stop — handles it unchanged, and the pass's
  `declare_run` gives it the DDL's columns. The 8.3.7 split had placed it in
  the builder; the builder holds no DDL.
- **Its address is one offset**, just past its comment block or the
  partition-root marker after it: `header_offset`, `data_offset`,
  `terminator_offset` and `end_offset` all equal, inside its span, which runs
  from the entry's comment to the next entry's. A test tells one from a run
  of a statement by `RunStart::offset == RunEnd::end_offset`. `8.4` and
  `8.5` read it as a block of no bytes; nothing reads it yet.
- **Through a root it names the root**, as a `COPY` header does, its columns
  the root's DDL in the root's order — the partition its TOC entry names is
  the span's, as `blocks_and_runs_held` reads a `COPY` block's. `public.spread_z`
  in `fixtures/<v>/partitions/inserts.sql` is the case, now listed and
  refused through its root; `runs_refused`'s unlisted exception is gone.
- **`RunEnd::columns` is an `Option`**: `None` only for a run of no statement
  whose table was declared nowhere, which `Builder::on_run_end` closes as the
  `Framing` comment span it was before, so a `--data-only --inserts` dump's
  empty table stays unlisted, as the spec says. Its comment is still split
  from the next entry's, which it used to merge into.
- **The scanner now reads `-- Data for Name: ` and `TABLE DATA`**, rows of
  `emitter_register.py`'s `READS` (`_printTocEntry`), and the `map`'s TOC
  line parser and marker parser are `pub(crate)` for it. `opens_with_line_comment`
  moved to `lex.rs` so `scan/run.rs` reads it without a cycle with `scan`.
- **`hold_statementless`** (`insert/tests/fixtures.rs`) holds every entry
  holding no statement, in every generated `INSERT` set, to its `COPY`
  dump's block of no rows: its columns, sorted where it names a root, or none
  where nothing declares its table.

## Negative results

- **Under `--disable-triggers --inserts` an empty table is unlisted**: I31's
  `ALTER TABLE … DISABLE TRIGGER ALL;` follows its entry, a statement, so no
  run of no rows is; its `COPY` dump lists it. Filed as part of `KD1`, no
  fixture holding the shape.
- **"Any `--` line after a blank ends the entry" was not enough**: the I2
  marker follows the entry's blank line, so it is recognised first and taken
  as the entry's own.
