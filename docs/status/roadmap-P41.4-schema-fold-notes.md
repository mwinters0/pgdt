# P41.4 — The schema fold over statements: notes

What the next slices inherit. The type is `pgdt_model::SchemaStatement`, the fold
`fold_schema` in `crates/pgdt-dump/src/ddl/metadata.rs`, their reasons
[`../design/decisions.md`](../design/decisions.md), "D300".

## What the table of contents reader calls (41.7)

- **`classify` parses one complete statement** and answers `None` for one the schema is
  not folded from. It expects no framing statement: the map builder takes a `SET` or a
  `set_config` out first (`looks_like_framing_statement`, `map.rs`), and a `defn` holding
  several statements is split before it.
- **`fold_schema` and `Stated` are private to `metadata.rs`**, whose plain walk is their
  one caller. A table of contents widens them to the crate and needs no `Segment`: its
  header and its `DATABASE` entry state the name and the versions.
- **A place is any ascending count**, a span's index for a plain dump. Several statements
  of one entry may share the entry's, the cut-off being the first entry past pre-data.
- **`dump_metadata_from_spans` over an archive's spans would answer wrongly**: no
  `\connect` names its database, and the first data span, its cut-off, follows every
  post-data statement, the table of contents lying ahead of the rows. The mapping pass
  re-derives a map's metadata by it (`whole_file.rs`, `forward.rs`), so a pass over an
  archive must keep the metadata its open folded.

## What moved for a plain dump

- **The schema is the parent's**: its fold and this one answered alike over every sequence
  of up to seven spans drawn from two databases' `\connect`s, two header pairs, a data
  span, a table and an `ALTER` amending it, the parent's put back for that one run.
- **`pgdt info --json` nests a statement's span**, `"body": {"Statement": {"Table": …}}`
  where it was `{"Table": …}`, with `--detail` and without: each export tags a span's body
  as the model does. Nothing in the tree reads one there, and no listing changed.
- **No count pair was taken.** What changed runs a statement or a database, never a row or
  a chunk, so it is no hot path's (D108).
