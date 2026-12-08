# P18.3.1 — lz4 in `pgdt-io`: notes

What `18.3.2` and `18.5` inherit from wiring `pgdt-lz4-seek` into the
compressed layer ([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md),
"Where it lives", "What the cache holds", "Recognition"). The charge is D285;
this records what it cannot.

## What landed

- **The adapter**, `pgdt-io`'s `source/compressed/lz4.rs`: `Lz4Codec` and
  `Lz4Read` over `pgdt_lz4_seek`'s units, both arms reading them as they read
  gzip's; `lz4/checkpoints.rs`, the public `Lz4Index` with its persisted
  parts and the magics recognition reads; `lz4/held.rs`, an index built in
  memory for the tests above (`internal::lz4_indexed_in_memory`).
- **The serial pass**, `lz4/first_pass.rs` and its `pass.rs` and
  `feeding.rs`: `Lz4FirstPass::fresh`, `spaced` and `resumed` over the shell,
  one chunk and no task, so its started line says it reads serially and it
  recommends one worker; a fetched pass's download pieces are the input chunk.
- **Codec-neutral now**: `WindowProvider` (`compressed/window.rs`, its public
  path unchanged), the provider a pass's windows are read back through beside
  a resumed index's (`first_pass/windows.rs`, out of `deflate/`), and
  `CHECKPOINT_SPACING` (`spacing.rs`) and `INPUT_CHUNK` (`codec.rs`). `CompressionIndex`
  answers its window section (`window_count`, `window_len`, `read_window`,
  `with_windows`), so `pgdt-dump`'s section code names no codec.
- **The leaf counts frames** (`pgdt_lz4_seek::Index::frame_count`, persisted
  in its parts), what a cache's `CompressionShape` reports as an lz4 file's
  streams, as a gzip file's members are.
- **Recognition behind skippable frames**: an origin's probe reads up to
  `SKIPPABLE_PROBES` frames' heads past a leading skippable frame, locally and
  over HTTP (one ranged GET a head, pinned to the probe's version), and
  `OriginProbe::behind_skippable` carries the head behind them; a zstd magic
  there reads as plain until `18.5`.
- `CACHE_FORMAT_VERSION` 111.

## What `18.3.2` inherits

- **Nothing in `pgdt` names lz4 yet**: `pgdt info`'s compression line reads
  any container but gzip as blocks in streams (`info/text.rs`), so an lz4
  file prints "block(s) in N stream(s)" where its units and frames are meant.
- **`tests/remote.rs` holds the probe's walk only**
  (`a_probe_reads_past_leading_skippable_frames_a_round_trip_each`); no lz4
  file has been opened over HTTP end to end.
- **`pgdt` has no lz4 writer**: its tests need `lz4_flex`'s, as `pgdt-io`'s
  and `pgdt-dump`'s now dev-depend on, pinned as the leaf pins it.

## Negative results

- **A fresh pass's first checkpoint is placed by `Forward::new`, not by a
  step**, unlike gzip's, so the spill's base is one: a provider asked for
  checkpoint zero's window would refuse, which nothing asks, it being empty.
- **An lz4 index is always seekable** (D19), every block a place a decode
  begins, so `non_seekable_compression_diagnostic`'s lz4 arm is unreachable
  and no `CompressedContainer` names lz4.
- **A unit ends anywhere past a multiple of the spacing**, not a spacing past
  its own start: `pgdt_lz4_seek` owes a checkpoint at each multiple, so a
  unit can be shorter than the spacing, which gzip's never is.
- **The decode behind the frontier and its feed are gzip's written again**
  (`concepts.md`, "The byte sources", "Not in one place"): the shell's trait
  takes each codec's whole, and drawing the shared half out would rework
  gzip's tested pass.
