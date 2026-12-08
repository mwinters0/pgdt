# P18.5.1 — zstd in `pgdt`: notes

What `18.5.2`, `18.7` and `18.8` inherit from holding `pgdt` to `pg_dump`'s
zstd output ([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md),
"Fixtures and oracle", "Invariants it adds").

## What landed

- **The fixtures**: `edge_cases`' `compress-zstd` and `compress-zstd-long`
  flag sets, `--compress=zstd` and `--compress=zstd:long` from 16, written as
  `fixtures/<16..18>/edge_cases/compress-zstd{,-long}.sql.zst`
  (`runs/p18.5.1-fixtures-gen.log`); `COMPRESSION_METHODS` names zstd's suffix
  and magic, and `pgdt_fixtures::zstd_fixture` addresses them.
- **Their shape, pinned**: `pgdt-io`'s
  `pg_dump_s_zstd_plain_dump_is_one_frame_of_the_shape_the_tests_write` holds
  each to one frame whose descriptor is the `zstd` crate's level-3 stream's,
  or its long stream's, so every test written over `test_support::zstd_frame`
  and `pgdt`'s `common::zstd_frame` reads the shape a user hands us. It is the
  observation behind I105 and RT34, which D286's Evidence now cites.
- **`pgdt`'s tests**: `tests/zstd_source.rs` (parity with the plaintext at
  every major under both flag sets, the first pass's announcement at one and
  three workers, a resumed pass naming its checkpoint),
  `tests/determinism.rs`'s
  `a_zstd_dump_writes_one_cache_however_its_first_pass_ran`, and
  `tests/remote.rs`'s two zstd tests, the first over the long fixture and
  behind a skippable frame too.

## What later slices inherit

- **A long frame is one unit in every test above `pgdt-zstd-seek`**: its
  spacing is twelve 128 MiB windows, and the fixture is a few KiB. The wide
  unit's warning is reached by `pgdt-io`'s 8 MiB-window frame alone, and a
  long frame's interior resume by `pgdt-zstd-seek`'s own; `18.7`'s
  `zstd-resident` is the first to read a long frame at size.
- **Still unbuilt, and no row names it**: `pgdt info` saying a file whose
  frames carry no check is unchecked (the spec's "What checks a unit"),
  handed on by 18.3.2's notes. Every `pg_dump` zstd and lz4 frame is such a
  file.

## Negative results

- **No `pgdt`-level test reads a damaged zstd byte**, as for lz4: a
  `pg_dump` frame carries no check, so a flipped byte reads as a decode
  error or wrong rows. `pgdt-io`'s pass test flips a content checksum.
