# P41.4 — The schema fold over statements: notes

What the next slices inherit. The type is `pgdt_model::SchemaStatement`, the fold
`fold_schema` in `crates/pgdt-dump/src/ddl/metadata.rs`, their reasons
[`../design/decisions.md`](../design/decisions.md), "D300".

## What calls the fold

- **`classify` parses one complete statement** and answers `None` for one the schema is
  not folded from. It expects no framing statement: the map builder takes a `SET` or a
  `set_config` out first (`looks_like_framing_statement`, `map.rs`).
- **`fold_schema` has two callers**: `metadata.rs`'s walk over a plain dump's spans, and
  `pgdt-dump`'s `archive/mapped.rs` over a table of contents'. A place is any ascending
  count, a span's index for both.
- **`dump_metadata_from_spans` over an archive's spans would answer wrongly**: no
  `\connect` names its database, and the first data span, its cut-off, follows every
  post-data statement, the table of contents lying ahead of the rows.

## What moved for a plain dump

- **The schema is the parent's**: its fold and this one answered alike over every sequence
  of up to seven spans drawn from two databases' `\connect`s, two header pairs, a data
  span, a table and an `ALTER` amending it, the parent's put back for that one run.
- **`pgdt info --json` nests a statement's span**, `"body": {"Statement": {"Table": …}}`
  where it was `{"Table": …}`, with `--detail` and without: each export tags a span's body
  as the model does. Nothing in the tree reads one there, and no listing changed.
- **No count pair was taken.** What changed runs a statement or a database, never a row or
  a chunk, so it is no hot path's (D108).
