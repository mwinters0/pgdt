# P8.3.8 — A run's tuples written as its block's rows: notes

Slice 8.3.8 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), split: what
landed is each tuple written as its row; the dump's
`standard_conforming_strings` carried across a resume is `8.3.14`
([history](../status/history/2026-11-23.md), "P8.3.8: split, `8.3.14`
earned"). No format change.

## What the next slices inherit

- **After each `Event::RunTuple`, `ChunkEvents::run_row()`** (and
  `Scanner::run_row()`) is the row written for it, until the next event
  (D175): `raw`, its `COPY` text with no newline; `fields`, each column's
  token offset in the file, a sign and a literal's prefix included; and
  `refused`, the row's indexes of the bare numbers PostgreSQL refuses to
  assign. A reader must refuse those by the index: the spelling written in
  their place can be a value of the column (`1` in a `bool`).
- **`None` is our shortfall** — a kept `DEFAULT` or a generated column's
  value, a constant transcoding refuses (`\v`, an escape no major reads, an
  `X''` digit), a bare number whose value is the restoring server's
  (`money`), a statement's columns its run refuses — and the `Refusal` saying
  which is dropped in `Written::write`. `8.3.3`'s record keeps the first. A
  statement the reader refuses at a later token still has the tuples before
  it written; its refusal is `InsertReader::refused`'s.
- **Each statement's layout is settled at its first tuple**
  (`Founding::settle`), the run's columns founded there where none are, so a
  `--column-inserts` statement listing them in another order is written in
  the run's. Its header is cloned per statement, a row's under
  `--rows-per-insert=1`.
- **A run's rows are written whether or not anything reads them**: every
  mapping pass now transcodes every tuple, at the metadata level too, and
  nothing reads a row until `8.4`. A `stream_rows`-like say from the reader
  is the obvious cut, for `8.6`'s profile to price.
- **`crate::insert` has no crate-wide dead-code expectation**:
  `InsertReader::statement`, `Header::qualified_name` and the `Statement`
  re-export, which only tests read, are `cfg(test)`.

## Negative results

- **A run a resumed pass reads is written under `on`**, the prepass's stop
  included, so an `off` dump's backslashes are each the value's twice in
  every mapping pass until `8.3.14`; `a_run_s_tuples_are_written_as_its_block_s_rows`
  reads the difference.
