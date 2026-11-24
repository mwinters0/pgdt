# P8.8 — A `\v` run kept as v17 reads it: notes

Slice 8.8 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "Which
statements are read", split: what landed is the map's half, a run holding a
`\v` recorded as every floor reading it reads it; the floor itself, on every
surface and in the replay, is `8.8.1`
([history](../status/history/2026-11-24.md), "P8.8: split, `8.8.1` earned").
Cache-format bump. The mechanism is D182, rewritten, and D183.

## What the next slice inherits

- **The scanner writes a `\v` tuple's row** as the transcoder leaves it, a
  vertical tab, and says so: `RunRow::vertical_tab`, the first such field's
  offset. No `Unwritten` carries `Construct::VerticalTab` any more; the
  construct names only `RunEnd::vertical_tab` and the record's
  `vertical_tab_statement`. `StatementEnd::read` is now false only for a
  statement a read takes under no floor, and `StatementEnd::vertical_tab`
  says a statement holds one.
- **The replay still refuses a `\v` row**: `table_read` refuses the table by
  `vertical_tab_statement` (`Error::InsertStatementUnread`), and a row
  carrying `vertical_tab` that reaches `replay` reads as a moved run. `8.8.1`
  lifts both under a floor of 17; the row it then pushes is already v17's.
- **A read under the floor needs nothing of `vertical_tab_refusals`**: the
  replay re-transcodes, failing at a field PostgreSQL refuses to assign as its
  statement closes in every mode (D185), and a field its type's `*_in` refuses
  as the read's value mode says. The record is for `pgdt info`, which lists
  it beside `ignored_refusals`, and for a strict parse's `checked_in_full`,
  which such a field no longer denies.
- **No parse fails over the record**: `refuse_recorded` (`whole_file.rs`)
  reads `ignored_refusals` alone, and the back-fill merges both
  (`BlockRecordExt::merge`).
- **A run's observer goes past every refused field** (`gather::read::Reader`,
  `met`), its columns told to ignore them at `reads_statements`
  (`Groups::ignore_refusals`), and the statement's end decides: raise the
  first where the parse was not told to ignore them and the statement holds
  no `\v`, keep them apart where it does, fold them into `ignored_refusals`
  otherwise. A strict check's refusal loses its column's value
  (`Gather::lose`) as a gone-past field does.
- **`pgdt info`'s `unread by a query:` lines still name a `\v` statement**
  (`labels::unread_statements`); whether they do under a floor is `8.8.1`'s.

## Negative results

- **A run's reader cannot stop at the first refused field**, as a `COPY`
  block's does: a statement's `\v` may sit in a later tuple than the refusal,
  so stopping left that statement's later fields out of the statistics a read
  under the floor plans over. Going past costs a failing parse nothing, the
  pass failing at the statement's end either way.
- **A strict check's refusal and the gatherer can disagree**: the check may
  refuse a value gathering keys. In a run the value is lost from its group
  whichever refused it, so no statistic holds what a read under the floor
  fails at or reads as NULL.
