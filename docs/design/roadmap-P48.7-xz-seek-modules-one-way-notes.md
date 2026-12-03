# P48.7 — `pgdt-xz-seek`'s modules one-way: notes

Slice 48.7 of [`roadmap-P48-xz-seek-adoption.md`](roadmap-P48-xz-seek-adoption.md). The thirteen-module cycle 48.3
owed (`scripts/module_graph.py`'s `OWED`) is gone, and `OWED` is empty: the crate's module edges run one way with no
entry kept or owed. No item changed what it does, no visibility widened and no test changed but by moving with its
item; the unit tests number as they did, and every feature set `check.py` builds of the crate lints clean.

## The design, landed whole

Five upward references made the cycle, each one concept sitting below or beside what it served:

- **`error` read `backend`** (`Error::BackendUnavailable` holds a `Backend`) while the seam under `backend` read
  `block`, which reads `error`. `backend.rs` now holds the choice alone — `Backend`, `DEFAULT`, `COMPILED`, reading
  nothing of the crate — and `backend/seam.rs` the payload seam and its two arms, with the module doc and tests that
  were the old file's.
- **`block` and `walk` read each other** for the format's integer encodings and the inconsistency verdict, and `table`
  read `walk`'s sizes. `format.rs` holds them below all three: the stream sizes, `le32`, `vli`, `push_vli` and
  `inconsistent`.
- **`check` read `table`** for the `Check` id, and `decode`, `task` and `layout` read `reader` for `Verify`. Both
  moved to `check.rs`, which is now the integrity check whole: its id, what a reader verifies, the algorithms.
- **`table` read `walk`** (`SeekTable::from_source`) **and `decode`** (`INPUT_CHUNK`, for the footprint). Neither is
  the table's (M337): the walk stays a top-level module beside it, the table having two producers, and its
  synchronous driver is the public `walk` in place of `from_source`; the four footprint terms (`max_dict_over`,
  `decode_footprint`, `decoder_bytes`, `input_chunk`) are `plan.rs`'s functions over `&SeekTable`, with their tests,
  `Layout` and `RangePlan` their only callers. `table` is flat, below everything that walks or decodes.

```moves
pgdt-xz-seek::backend -> pgdt-xz-seek::backend::seam
pgdt-xz-seek::backend::Backend -> pgdt-xz-seek::backend
pgdt-xz-seek::backend::DEFAULT -> pgdt-xz-seek::backend
pgdt-xz-seek::backend::COMPILED -> pgdt-xz-seek::backend
pgdt-xz-seek::walk::STREAM_HEADER_SIZE -> pgdt-xz-seek::format
pgdt-xz-seek::walk::STREAM_FOOTER_SIZE -> pgdt-xz-seek::format
pgdt-xz-seek::walk::INDEX_SIZE_MIN -> pgdt-xz-seek::format
pgdt-xz-seek::walk::STREAM_SIZE_MIN -> pgdt-xz-seek::format
pgdt-xz-seek::walk::UNPADDED_SIZE_MIN -> pgdt-xz-seek::format
pgdt-xz-seek::walk::VLI_BYTES_MAX -> pgdt-xz-seek::format
pgdt-xz-seek::walk::le32 -> pgdt-xz-seek::format
pgdt-xz-seek::walk::vli -> pgdt-xz-seek::format
pgdt-xz-seek::walk::inconsistent -> pgdt-xz-seek::format
pgdt-xz-seek::block::push_vli -> pgdt-xz-seek::format
pgdt-xz-seek::table::Check -> pgdt-xz-seek::check
pgdt-xz-seek::table::SeekTable::from_source -> pgdt-xz-seek::walk
pgdt-xz-seek::table::SeekTable::max_dict_over -> pgdt-xz-seek::plan
pgdt-xz-seek::table::SeekTable::decode_footprint -> pgdt-xz-seek::plan
pgdt-xz-seek::table::SeekTable::decoder_bytes -> pgdt-xz-seek::plan
pgdt-xz-seek::table::SeekTable::input_chunk -> pgdt-xz-seek::plan
pgdt-xz-seek::reader::Verify -> pgdt-xz-seek::check
```

`module_graph.py --design` projected these onto the tree before the cut and reported no cycle in the crate; the index
rebuilt after it agrees (one cycle in the workspace, `pgdt-io`'s accepted one). The public paths are unchanged but one: `lib.rs`
re-exports `Check` and `Verify` from `check`, and `Request`, `Step`, `Walk` and `walk` from `walk`, the last in place
of `SeekTable::from_source`.

## What 48.6 inherits

- **The figures read a moved tree**, not a changed one: every `depends` entry names `crates/pgdt-xz-seek/src/` whole,
  so the register needs no edit, and no figure has been taken against the old layout.
- **Citations followed the files**: the `D<k>` entries' `Code:` lines, `KD209`, `KD210`, `KD212`, `KD218`, `KD219`'s
  detail paths, `UF7` and `UF8`, and every in-crate and harness comment naming `src/walk.rs` or `src/backend.rs`.

## Negative results

- **No crate question.** The tree splits by concept inside one leaf; nothing points at a second crate, the whole
  crate still changing together and depending on no member.
- **The parent's doc links into its children stay code spans** (`seam`): a link from a parent to a child that reads
  it runs against the edges, which `--docs` would list.
- **The walk is not the table's child**, though it builds one: the table is a plain value with two producers (D220),
  and `pgdt-io` drives `Walk` without it. Keeping `from_source` beside a top-level walk would split `SeekTable`'s
  impls across siblings, which the `seams` skill allows only by role inside the type's own tree, so it went.
- **The footprint is neither `Layout`'s nor `decode`'s**, though `Layout` is a caller and `decode` owns `INPUT_CHUNK`:
  `RangePlan` reads `max_dict_over` too, and `layout` reads `plan`, so under `layout` the range form would be read
  upward; `decode` decodes and does not price.
- **`INPUT_CHUNK` stays `decode`'s**: it is the decode's read size, which the footprint charges, not a table fact.
