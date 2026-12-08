# P18.5 — zstd in `pgdt-io`: notes

What `18.5.1`, `18.5.2` and `18.6` inherit from wiring `pgdt-zstd-seek` into the
compressed layer ([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md),
"Where it lives", "A window wider than the spacing", "What the cache holds").
The charge is D287, the warning D19's; this records what they cannot.

## What landed

- **The adapter**, `pgdt-io`'s `source/compressed/zstd.rs`: `ZstdCodec` and
  `ZstdRead` over `pgdt_zstd_seek`'s units; `zstd/checkpoints.rs`, the public
  `ZstdIndex` with its persisted parts, the magic recognition reads and
  `FrameHead`, the probed bytes a first frame's descriptor is read from;
  `zstd/held.rs` (`internal::zstd_indexed_in_memory`).
- **The serial pass**, `zstd/first_pass.rs` and its `pass.rs` and
  `feeding.rs`: lz4's pass over `pgdt_zstd_seek`'s like API
  (`concepts.md`, "The byte sources", "Not in one place"). `fresh` reads the
  first frame's descriptor off the probe, so a frame naming a dictionary is
  refused at open, before any decoder; `resumed` reads it too, for the charge.
- **The probe reads a zstd header behind skippable frames**:
  `Skippable::HEAD` is `pgdt_zstd_seek::HEADER_MAX`, and `OriginProbe`
  carries where the head was read (`behind_at`), so a refusal names the
  frame's offset.
- **The wide-unit warning**: `ZstdIndex::is_seekable` against twice
  `CHECKPOINT_SPACING`, which moved out of `codec.rs` into a leaf,
  `spacing.rs`, so the index states the rule without a module cycle; and `CompressedContainer::Zstd { spacing }`, whose
  message names the seekable format.
- **The leaf states its charge**: `pgdt_zstd_seek::decoder_bytes` and
  `window_bytes`, its context term held by
  `the_context_holds_no_more_than_its_charge`.
- `pgdt info --detail` names a zstd file's units in frames;
  `CACHE_FORMAT_VERSION` 113.

## What `18.5.1` inherits

- **Nothing pins `pg_dump`'s zstd shape yet**: every test writes its frames
  with `test_support::zstd_frame`, `zstd::stream::encode_all` at level 3.
  18.5.1's shape test holds each fixture to that writer's descriptor, as
  lz4's `pg_dump_s_lz4_plain_dump_is_one_frame_of_the_shape_the_tests_write`
  does, and is what makes the `I` entry's claim checked.
- **`pgdt`'s tests have no zstd writer**: `pgdt`'s dev-dependencies gain
  `zstd` as `pgdt-io`'s and `pgdt-dump`'s did.
- **A probe's head is 18 bytes now**: `crates/pgdt/tests/remote.rs`'s
  skippable-frame test reads that many behind the frames.

## Negative results

- **A damaged byte in a frame with no checksum is not always refused**: a
  raw literal decodes to another byte with no error, so the first pass,
  which records each unit's CRC-32 from what it decodes, trusts it, as the
  spec's "What checks a unit" says. The pass's failure test flips a
  content checksum instead; a unit decode's refusal is the CRC-32's.
- **The serial pass was copied, not drawn out**: making lz4's generic over
  both leaf crates reworks its tested pass, a review of its own.
