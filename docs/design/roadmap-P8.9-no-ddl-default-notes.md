# P8.9 — A no-DDL run's `DEFAULT` positions: notes

Slice 8.9 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "Which columns
a run has". No format change.

## What the next slices inherit

- **`RunColumns::found` settles a no-DDL, no-list run's positions at its
  first tuple**: `column1` … `columnN`, a position holding `DEFAULT` there
  left out, kept as the run's `positions` so each later statement naming none
  is placed against them, as the DDL's declared columns are. A statement
  naming `column<N>` reads against them alike.
- **A later value where the first tuple held `DEFAULT` refuses as
  `Construct::Columns`**, not `Generated`: with no DDL nothing says the server
  refuses it, only that the run does not state that column. A later `DEFAULT`
  where the first held a value refuses as `Construct::Default`, as before.
  8.3.3 records either as the run's unreadable statement.
- **A later statement naming no columns and stopping short of left-out
  positions alone is the run's set and reads**: `VALUES (2)` after
  `VALUES (1, DEFAULT)` lists `column1` both times, as the server fills both
  alike (I99). One stopping short of a kept position names another set and
  refuses, as with DDL.
- **`crates/pgdt-fixtures/inserts/data-only.sql` holds `generated`**, a stored
  generated column between two others, read as `column1` and `column3` and
  held to its `COPY` reference's rows; regenerated whole by PostgreSQL 18.6,
  so its `\restrict` key moved, and restored onto the DDL to read back equal.
  The fixture differential's `hold_columns` derives a no-DDL run's numbering
  from its first tuple's `DEFAULT` positions.

## Negative results

- **A `DEFAULT` in a no-DDL statement naming its columns still refuses**: a
  list says which columns the statement states, so a `DEFAULT` among them is
  the restoring server's value for a column a `COPY` lists. `pg_dump` writes
  none such, `--column-inserts` leaving a generated column out of the list.
