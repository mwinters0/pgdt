# P41.1 — Paired fixtures, and the format's invariants: notes

What the next slices inherit. The format is
[`../design/postgres-invariants.md`](../design/postgres-invariants.md), I106 to
I113; what each flag set is, `scripts/generate_fixtures.py`'s `Archive`.

## What is there to test against

- `fixtures/<major>/<schema>/custom.dump` for every schema at every major, and
  `timescaledb`'s at its pins; `edge_cases`' `custom-uncompressed`, `-lz4` and
  `-zstd` (both from 16), `-pipe`, `-cut`, `-inserts`, `-data-only` and
  `-schema-only`. An archive's plain twin is the schema's `default.sql`, but for
  `-inserts`, `-data-only` and `-schema-only`, whose twin is the set of that
  name.
- `<flag-set>.list` beside each is `pg_restore --list --verbose`'s: every entry's
  dump ID, OIDs, kind, schema, tag and owner, and its dependencies, 41.7's oracle.
- `scripts/custom_archive.py <file> [--entries]` prints one archive's header, its
  entries and its chunks. It holds the file in memory, so it is not for koji's.
- `pgdt-fixtures` names no archive yet: the first slice to read one adds its
  accessor, and `all_fixtures` passes `.dump` by.

## What the spec does not say

- **An `ACL`, a `COMMENT` or a `SECURITY LABEL` states no section** and belongs to
  the last one stated before it (I107). 41.4's cut-off at the pre-data section is a
  position in the table of contents, not a test of an entry's own section.
- **`STDSTRINGS` quotes its value**, `SET standard_conforming_strings = 'on';`, where
  a plain dump writes `on` (I107). `pgdt-dump`'s `standard_conforming_strings`
  (`lex.rs`) reads either.
- **v17 moved a large object's definition into the data section**, so a custom
  archive's `BLOB METADATA` lies past the cut-off where v16's `BLOB` is before it
  (I12, which said it was before on both).
- **A `--data-only` archive still holds its `DATABASE` entry** (I107), so it names
  its collation where the plain one cannot (41.5).
- **A table of no rows has a data block**: its `\.` and newlines, compressed (I108,
  I112). Only under `--inserts` is it two newlines alone.
- **Through v18 an lz4 entry's first chunk is its seven-byte frame header** (I111), so a
  codec recognised or opened on one chunk's bytes sees no block.

## What no fixture holds

- A `SECURITY LABEL`, no server here having a provider.
- An archive v19 wrote: its 128 KiB chunks are read in its source alone.
- An uncompressed `--inserts` entry, several chunks to a row, and an entry of
  several chunks in lz4 or zstd past the frame header; `statistics`' gzip entry of
  several chunks is the one past 4 KiB. A wide entry is its test's to generate, as
  the spec says.

## Regenerating

`edge_cases`, `objects`, `partitions` and `timescaledb` regenerate whole: `now()`,
OIDs or a chunk's creation time reach their rows, so a set taken alone is refused
against a twin of another load (`twin_problems`). A `partitions` load's OIDs also
decide which partition holds a row, and they follow from what the container loaded
before it, so its answers move with the schemas a run names: a load leaving
`shuffle_z` no row fails `REFUSED_FIELDS`' tests, v13 loaded after `objects` being
one, and `--schema partitions` alone is the run to repeat. A regeneration re-pins
`PERSISTED_INDEX`'s digest and not `CACHE_FORMAT_VERSION`, no encoding having moved.
