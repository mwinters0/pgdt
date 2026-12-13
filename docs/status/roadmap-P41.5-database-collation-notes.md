# P41.5 — The database's collation: notes

What the next slices inherit. The collation is `pgdt_model::DatabaseCollation`, read by
`pgdt-dump`'s `ddl/database.rs` and judged by `pgdt-codec`'s `compare.rs`, its reasons
[`../design/decisions.md`](../design/decisions.md), "D301"; what a `CREATE DATABASE` states
is [`../design/postgres-invariants.md`](../design/postgres-invariants.md), I114.

## What the table of contents reader gets (41.7)

- **The `DATABASE` entry's `defn` is all it hands over**: `classify` answers
  `SchemaStatement::Database`, and `fold_schema` takes the collation from it where the name
  is the one its caller states, the header's. Every archive holds the entry, a `--data-only`
  one included (I107), so each states a collation where a plain dump needs `--create`.
- **An archive therefore answers differently from its `default.sql` twin**, whose
  collation is unrecorded: its columns on the database's collation announce it by name,
  and over a database on `C` they announce nothing and are pruned in PostgreSQL's
  semantics. `create.sql` is the twin to hold `edge_cases`' to.
- **Every fixture's database is `en_US.utf8`**, plain and archive alike. A test of a
  bytewise one writes its own `CREATE DATABASE`.

## What moved for a plain dump

- **Only a dump holding a `CREATE DATABASE`**, and only for what is on its database's
  collation. The unrecorded case keeps its verdict, its sentence now saying "this dump" for
  "a plain dump", which under `--create` was false.
- **`jsonb` is ordered exactly under a bytewise database**, so gathering keeps its bounds
  by `jsonb`'s order beside those by text (D79), and a data-level parse keys each value of
  up to 256 bytes and fails on one the server's input refuses, as it does for any type it
  keys. No column reached either before.
- **`pgdt info`'s listings are as they were**; `--json` writes a `CREATE DATABASE` span as a
  statement where it was unparsed, and a database's `collation` beside its versions.
- **No count pair was taken.** What changed runs a statement, a column or a term's
  resolution, never a row, so it is no hot path's (D108).
