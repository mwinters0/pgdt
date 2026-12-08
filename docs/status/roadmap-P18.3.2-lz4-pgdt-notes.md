# P18.3.2 — lz4 in `pgdt`: notes

What `18.5` and `18.8` inherit from holding `pgdt` to `pg_dump`'s lz4 output
([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "Fixtures
and oracle").

## What landed

- **The fixtures**: `edge_cases`' `compress-lz4` flag set,
  `--compress=lz4` from 16, written as `fixtures/<16..18>/edge_cases/compress-lz4.sql.lz4`
  (`runs/p18.3.2-fixtures-gen.log`). `generate_fixtures.py`'s
  `COMPRESSION_METHODS` names each method's suffix and magic, and refuses a
  method it lacks; `pgdt_fixtures::lz4_fixture` and `COMPRESS_METHOD_VERSIONS`
  address them.
- **Their shape, pinned**: `pgdt-io`'s
  `pg_dump_s_lz4_plain_dump_is_one_frame_of_the_shape_the_tests_write` holds
  each to one frame whose descriptor is `test_support::lz4_frame`'s, so every
  test written over that writer, and `pgdt`'s `common::lz4_frame`, reads the
  shape a user hands us.
- **`pgdt`'s tests**: `tests/lz4_source.rs` (parity with the plaintext at
  every major, the first pass's announcement at one and three workers, a
  resumed pass naming its checkpoint), `tests/determinism.rs`'s
  `an_lz4_dump_writes_one_cache_however_its_first_pass_ran`, and
  `tests/remote.rs`'s two lz4 tests, one behind a skippable frame.
- **`info --detail` in lz4's words**: units in frames (`info/text.rs`).

## What `18.5` inherits

- **A zstd flag set is a `COMPRESSION_METHODS` entry** (`.sql.zst`, its
  magic) beside the two sets; until then `--compress=zstd` is refused by the
  generator. `COMPRESS_METHOD_VERSIONS` is its majors too.
- **Not built, and no row names it**: `pgdt info` saying a file whose frames
  carry no check is unchecked (the spec's "What checks a unit"). Every
  `pg_dump` lz4 frame is such a file; zstd's are too.
- **The determinism legs' many units come from `lz4_flex`, not `pg_dump`**:
  each fixture is one frame of one block, so one unit. The shape test
  above is what makes the substitution sound.

## Negative results

- **A codec failure is not tested at `pgdt`'s level**: a `pg_dump` frame
  carries no check, so a flipped byte reads as a block decode error or wrong
  rows, never as a checksum's sentence. `pgdt-lz4-seek`'s `tests/refusals.rs`
  holds the checked shapes.
- **A fetched source's read after its pass ends fetches its unit again**: the
  download-once property is the pass's, the read through the index being
  the fetched arm's own window. A probe's skippable-frame head reads are
  recognition's, outside the pass's download.
