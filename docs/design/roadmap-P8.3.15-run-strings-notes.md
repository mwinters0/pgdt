# P8.3.15 — A run's `standard_conforming_strings` on its tag: notes

Slice 8.3.15 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md). A
cache-format bump (`CACHE_FORMAT_VERSION` 97): a run's block records the
setting it opened under (D179).

## What the next slices inherit

- **`RowSyntax::Insert { strings }`** is the setting the scanner had reached
  at the run's `RunStart`, which now carries it (`RunStart::strings`), a run
  of no statement's included; `Run::new` reads its tuples under it. Test for
  a run with `RowSyntax::is_insert`, the variant carrying a field.
- **`Scanner::resume(offset, in_copy, strings)`** takes the setting from
  every caller, and `with_standard_strings` is gone: `map_forward` passes the
  map's frontier (D176), `ChunkedScanner::skip_to` the scanner's own, and the
  readers of `COPY` rows alone `On` — the back-fill (`backfill.rs`,
  `record_rows`), the interior pieces (`interior/piece.rs`) and the replay
  (`stream/replay.rs`, `COPY_ONLY`). Each of those is where `8.4` and `8.5`
  teach a reader runs, and passes the run's tag there.
- **`Scanner::standard_strings` and `Scanned::standard_strings` are a
  `StandardStrings`**, not a `bool`, so nothing between the scanner and the
  map converts.

## Negative results

- **Every `COPY`-only resume states `On` rather than reading a tag**: a
  `RowSyntax` helper answering `On` for a `COPY` block would read as
  run-ready at sites that still resume in `State::InCopy`, which a run's
  read cannot.
