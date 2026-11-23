# P8.3.7 — The run as a block: notes

Slice 8.3.7 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md). A cache-format
bump (`CACHE_FORMAT_VERSION` 92): `DataBlock::InsertRun` is gone, a run being a
`CopyBlock` whose `syntax` is `RowSyntax::Insert`. The zero-row run and a query
refusing a run's table by name were split off as `8.3.13` and `8.3.12`
([history](../status/history/2026-11-23.md), "P8.3.7: split, `8.3.12`–`8.3.13`
earned").

## What the next slices inherit

- **A run's block**: `syntax: RowSyntax::Insert`, `header` the table its first
  `INSERT INTO` names and the columns its end lists, `partition_root` the
  marker it consumed as a `COPY` header does, and an address whose header and
  data offsets are its first `INSERT INTO` byte and whose terminator and end
  offsets are just past its last line. `BlockId` is derived from it as from a
  block's. The record carries its tuple count and nothing else yet: `8.4`
  fills the rest.
- **Runs are out of every block accessor**: `blocks`, `blocks_with_database`
  and `blocks_held`, so `tables`, `blocks_of`, `through_roots`,
  `total_rows` and `statistics_heap_bytes` too, each through `copy_block` in
  `pgdt-model`'s `span.rs`; `DumpIndex::runs_with_database` reaches them. The
  back-fill, which walks spans itself, skips a run by its syntax. `8.4` and
  `8.5` let runs into the readers they teach; `8.5` drops `copy_block`'s
  filter.
- **The columns are founded by the scanner** at the run's first tuple
  (`scan/run.rs`, `Founding`), over the `DeclaredColumn`s the pass hands it
  between `Event::RunStart` and the next event (`ChunkEvents::declare_run`),
  which `pgdt_mapping`'s `open_run` reads off the DDL with each column's
  `bare_number` class. So `RunStart` is handed out before the run's first
  line is read, the scanner rewinding to it. `8.3.8` transcodes with the
  `RunColumns` the scanner already holds; each later statement's `layout` is
  not computed yet. A statement whose columns are refused founds none, the
  next statement's first tuple founding them, as the reference reader in
  `insert/tests/fixtures.rs` does; with none founded the end lists the DDL's
  columns but a generated one, or none.
- **The preamble prepass stops at the first run** as at the first `COPY`
  block, so the forward pass maps every run, restating the metadata at a
  database's first block or run (`forward.rs`, `restate_metadata`), and the
  eager pass in `pgdt-fixtures` does the same over a read loop of its own,
  `scan`'s callback having no chunk to declare on.
- **A pass resumed past the preamble lexes under
  `standard_conforming_strings = on`** (`CopyScanner::resume`), whatever the
  preamble set, so an `--inserts` dump's runs are now read from `on` where the
  prepass used to read them from the file's setting. Tuple bounds of what
  `pg_dump` writes lex alike (I50); a value's meaning does not, so `8.3.8`,
  which transcodes values, must carry the setting across a resume — nothing
  persisted states it today.
- **`RunEnd` is boxed** as `RunStart` is, carrying the columns, and
  `RunStart` carries the schema and table apart (`qualified_name`).

## Negative results

- **The pass cannot found the columns itself from the events**: under
  `--rows-per-insert` the first tuple is on a later line than the run's
  start, and `8.3.8` must transcode the first tuple as the reader closes it,
  so the scanner holds the columns from the first tuple on.
- **`CopyBlock` and `DataBlock::Copy` keep their names** while holding a run,
  until `M317` renames them ([history](../status/history/2026-11-23.md),
  "Decisions reviewed: a `Copy` prefix names bytes the dump wrote as `COPY`;
  `M317` admitted").
