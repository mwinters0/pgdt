# P49.1 — 19 in the matrix: notes

`fixtures/19` is taken at 19.0 by the generator's own runs, with its oracles, floor and emitter register. No product
code moved but `MajorFloor::NEWEST` and the messages naming the supported majors.

## How it is taken

- **A flag set run only at some majors is a `Majors`** (`scripts/generate_fixtures.py`), with a first major, a last one
  or both. `standard-conforming-strings-off` ends at 18. `emitter_register.flags_at` reads a major's sets through
  `flag_sets`, so the two cannot disagree on which run.
- **`objects` and `partitions` are of the run the generator's header gives every major after 13**, both schemas in one
  container. `shuffle_z` is given two rows there, so `refused.rs` holds at 19 as written. A run of every schema gave it
  one, which holds as well.
- **The tests' own lists are gone**: `SAMPLED_VERSIONS` (the oldest, 16 and the newest) and `NEWEST_VERSION`
  (`pgdt-fixtures`) follow `VERSIONS`, so the next major edits `VERSIONS` and `COMPRESS_METHOD_VERSIONS`. A test naming
  18 alone still reads 18.

## What did not move

- **Both digests are pinned again under the same `CACHE_FORMAT_VERSION`.** With 19 left out, each test passes at the
  pin it had, so no older major's cache moved.
- **The comparison oracle agrees 18 to 19 in every cell**, and the ADBC floor owes no new mapping.

## What the next slices inherit

- **49.2**: the emitter register is green at 19 without that slice's forms. None is written by a function it lists, so
  it will not ask for them. `regdatabase` is held `Unread` by `bare_number/tests.rs` and `bit_string/tests.rs`, which
  move with it.
- **49.2**: `pg_shdepend`'s block is in every `--binary-upgrade` dump of 19 and **holds no row in any**, so nothing yet
  holds how its rows are read. Two tests pass the table by name: `preamble.rs`'s of what a strict parse leaves
  unchecked, and `value_oracle.rs`.
- **49.3**: I111 is read at 19 against its archives. **No entry there is longer than one chunk**, 19 filling 128 KiB
  before it writes one, so no committed archive of 19 holds an entry of two. The compatibility matrix has only its
  counts and spans moved to 19: each row's claim is still to be read there. The `<13–18>` spans of
  `postgres-invariants.md` are the two walks'.
- **`KD223` is narrowed** to 19's two types and the invariants unread there.

## For `cid`, at the merge

- **`scripts/generate_archive_input.py`'s comment changed and its image did not**: it called 18 the newest major read.
  The file is hashed into its input's stamp, so the next sitting writes the same archives again.
- **The README's "v13-v18"** is left for the wrap to tick.
- **`a_run_s_piece_decodes_the_parcel_it_is_in_once`** (`crates/pgdt-mapping/tests/parcels_alive.rs`) fails in a whole
  suite here, and does at `50832ad8` too: its arm of four readers over a source declining the read passes its limit of
  three decodes more a pallet wherever the machine is busy. `runs/49.1-parcels-load/README.txt` has the counts and the
  script. Alone it passes. Nothing else in the suite fails.
