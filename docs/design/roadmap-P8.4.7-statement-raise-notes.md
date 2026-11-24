# P8.4.7 — A run's refused field raised as its statement closes: notes

Slice 8.4.7 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "A refused
field in a run", earned by `8.4.3`'s split
([history](../status/history/2026-11-24.md), "`8.4.3` split, `8.4.7` and
`8.4.8` earned"). A cache-format bump (`CACHE_FORMAT_VERSION` 104): a run's
`FieldRefusal` persists where its statement names it. The mechanism is D183.

## What the next slices inherit

- **`Event::RunStatementEnd(StatementEnd)`** follows a statement's last tuple
  and precedes the next statement's first: the line psql numbers its `;` on,
  and whether a read takes it (`read`, false for the statement a run's
  `unread` or `vertical_tab` names). A statement the run's end closes with no
  `;` (D172) is `RunEnd::unclosed` instead, named by its last line.
  `RunTuple::place` is the tuple's place in its statement. Every reader of
  events now matches the variant; the replay and the interior ignore it.
- **`OpenRun::statement_end`** is where a pass fails on a run's refused field:
  `Recorder::end_statement` names it and returns the error. A statement that
  is not `read` drops the recorder, as an unwritten tuple does, so neither its
  fields nor any after it are checked. `8.4.8` lands on this: the shortfall's
  own statement is the one whose end says `read: false`, and "after it" is
  what dropping the recorder there gives up.
- **`RowObserver::place_tuple` and `end_statement`** carry the naming into
  the observer: a refusal, or a column's first gone past, met in a tuple's
  row is placed by its place and the field's offset, then named by its
  statement's `;` line (`StatementPlace::end_lines`, LFs from the block's
  data, as `RunCheckpoint::lines` counts). A `COPY` row is never placed, its
  `FieldRefusal::statement` `None`.
- **`Error::InsertFieldRefused`** is a run's `FieldRefused` and `NullRefused`
  both: table, column, type, the `;` line, the tuple's place from 1, the
  field's offset, and the value or `None` for a NULL. `FieldRefusal::into_error`
  and `IgnoredRefusals::error_for` take the block's address line, which
  `Recorder::new` and `open::open` now take beside the data offset.
- **Nothing reads a run's recorded refusal yet**: `whole_file::refuse_recorded`
  walks `DumpIndex::blocks`, which holds no run, so a default parse over a
  cache whose ignoring parse went past a run's field does not fail. Its error
  is the run's naming already (`run_rows.rs`,
  `a_run_s_field_its_type_refuses_fails_a_data_level_parse`); the reader
  meeting runs is `8.4.4`'s or `8.5`'s, as `info --detail`'s line for one is.

## Negative results

- **A tuple cannot carry its statement's end**: a `;` on a line of its own
  closes a statement whose last tuple went out with the line before, and a
  statement the reader refuses may close with none. So the end is an event of
  its own, queued with how many of the run's tuples precede it.
- **Under strict and default parses a run that is later our shortfall now
  fails at a refused field before it**, where `8.4.2` raised nothing for such
  a run: the statement closes before the shortfall is met, as a restore
  fails it first.
