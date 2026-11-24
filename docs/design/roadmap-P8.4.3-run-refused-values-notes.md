# P8.4.3 — A value a run's column is refused reaches its observer as such: notes

Slice 8.4.3 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "A refused
field in a run", rewritten to what landed by its split
([history](../status/history/2026-11-24.md), "`8.4.3` split, `8.4.7` and
`8.4.8` earned"). No cache-format bump: no persisted shape moved.

## What the next slices inherit

- **`RowObserver::refused(column, field)`** hands an observer a field
  PostgreSQL refuses to assign to its column, in its place in the row and
  instead of `fold`; `Recorder::run_row(offset, raw, refused)` routes each
  field `RunRow::refused` indexes there, and `Recorder::row` is it with none.
  `OpenRun::tuple` calls it, so the forward pass's observer meets every such
  field; the eager pass observes nothing.
- **What the observer does with one is `Reader::refused_field`'s**: a strict
  parse's reader refuses it whether or not its column has a `FieldCheck`, the
  refusal being known unread; otherwise its column's gathering answers, as for
  a value its type's `*_in` refuses — refused under `Default`, gone past under
  `Ignore` (`ColumnGatherer::observe_refused`, keeping of it exactly what it
  keeps of such a value), and nothing for a column no request tracks.
- **The refusal quotes the field as written** (the spelled number) and its
  column's declared type, at its row's `(`, numbered as a `COPY` row is and
  worded as `Error::FieldRefused`: the interim `8.4.2` set, which `8.4.7`
  replaces. `8.4.7` needs the field's own offset, which `RunRow::fields`
  holds and the observer is never handed.
- **The census folds such a field as written.** What a query reads for one
  is `8.5`'s.

## Negative results

- **Decoding the field cannot refuse it**: its column's `*_in` may take the
  spelling (`boolin` reads `1` as `true`), so an observer handed it by `fold`
  gathered `true` and the parse went on where a restore fails.
- **No fixture holds one**: `pg_dump` writes no bare number into a column
  that refuses it, so `crates/pgdt-mapping/tests/run_rows.rs`'s
  `a_value_a_run_s_column_is_refused_is_a_refused_field` writes its own.
