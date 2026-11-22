# P8.3.1 — The run's columns: notes

Slice 8.3.1 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), earned by
8.3's split ([its notes](roadmap-P8.3-bare-number-notes.md)). A cache-format
bump: `ColumnDef` gains `generated`.

## What the next slices inherit

- **`ColumnDef::generated`** records a stored or v18 virtual generated column
  (`ddl/column.rs`, `generated`), never an identity. A column a table
  inherits is generated as `declared_columns` finds it.
- **`insert::RunColumns`** is what 8.3.2's run state holds. `found(database,
  header, first, class)` founds it at a run's first tuple, the database the
  run's own and `class` the codec's `bare_number` over that database's types,
  handed in since the codec sits above; `layout(header, first)` places each
  later statement at its first tuple; `transcode(layout, …)` writes a tuple in
  the run's column order. Each returns a `Refusal`, `Construct::Columns` or
  `Construct::Generated` new beside the reader's, which 8.3.3 records.
- **The run's order is its founding statement's**, as a `COPY` block's is its
  header's; `TableColumns` reorders a table's blocks by name already.
- **A statement naming no columns fills the first as many declared columns as
  its tuples hold** (I99), so `INSERT INTO t VALUES (1)` lists `t`'s first
  column alone and `DEFAULT VALUES` lists none — a run then naming another set
  than a full one, as `INSERT INTO t (a)` does, rather than a refusal.
- **`transcode`'s `columns` is now an ordered list of `(position, class)`**,
  and `refused` holds a field's index in the row written, not its position.
- **The fixture differential settles every run by `RunColumns`**, holding its
  names to the reference block's header — the same set where a plain run
  writes through a partition root, the order 8.3.4's warning compares — and
  its rows to the block's rows as before.
- **8.5's manual row owes v13's refusal** of a multi-row `DEFAULT` in a
  generated column (I99): a v13 `--rows-per-insert` dump of such a table is
  read, as v14 on restore it, though v13 does not.

## Negative results

- **An identity is not recorded**, so a `GENERATED ALWAYS` identity's value
  under no `OVERRIDING SYSTEM VALUE` is read where the server refuses it
  (`KD186`); `pg_dump` writes the clause wherever one is `ALWAYS`.
- **With no DDL nothing is known to be generated**, so a `DEFAULT` in a
  no-DDL run refuses, a `--data-only --inserts` dump of a table with a
  generated column included: a call put to the maintainer under STATUS's
  "Decisions worth another look".
