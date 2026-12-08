# P18.2 — the first-pass shell drawn out of `deflate/`: notes

What `18.3` and `18.5` inherit from the move
([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "Where it
lives"). No behaviour changed: gzip's first-pass tests, unchanged but for the
names they reach the pass by, carry it.

## What landed

- **The shell**, `pgdt-io`'s `source/compressed/first_pass.rs`: `FirstPass<P>`
  over a codec's pass `P`, holding the feed, the hand-over to the indexed
  source, the hints replayed on it, the started line, the kept thread, the
  fetched read's step loop and the pulled read's serve-and-refill loop.
  Beside it `download.rs` and `spill.rs`, moved from `deflate/first_pass/`,
  and `codec_pass.rs`, the contract: `CodecPass`, the calls the shell makes
  under the pass's lock; `Sizing`, what the pass costs and how far it runs
  ahead, fixed at open; `Route`, `Served`, `Lift`, `Reads`.
- **gzip's pass**, `deflate/first_pass.rs` and its children: the
  constructors (`GzipFirstPass::fresh`, `spaced`, `resumed`), `DECODE_BYTES`
  and `PASS_BYTES` read into a `Sizing`, `ahead.rs`, `inflating.rs`,
  `pass.rs` (`impl CodecPass for Pass`), and `windows.rs`, the spill read
  beside the resumed index's provider as gzip's `WindowProvider`.
- **`KD138`, `KD156` and `KD157`'s markers** moved with the shell's
  `leave_behind`, `compression_index` and `partitions`; `KD152`'s stayed on
  `DECODE_BYTES`.

## What `18.3` inherits

- **A codec's pass owns its windows; the shell holds none.** The spill is a
  `Spill` the pass holds, its failures worded by the codec's `Spilling`. The
  provider a saved index reads windows through stays the codec's own type,
  `WindowProvider` being gzip's public trait, so the shell names nothing in
  `deflate/` and the module graph stays one-way.
- **`CodecPass::lift` is where a fetched download's room is set**: gzip's
  frontier sets it to its tasks' pieces. A serial pass may leave it at the
  download's opening two pieces, the frontier's own, which it never refuses.
- **The started lines with tasks ahead say "inflating in parallel"**, and the
  harness reads them (`test_gzip_resident.py`); only a pass running tasks
  reaches them, which is gzip's alone, so a serial codec says "reading
  serially" as gzip's serial pass does.
- **The openers name `GzipFirstPass`** in their `Format::Gzip` and
  `CompressionIndex::Gzip` arms; a codec's opener arm is one more such arm.

## Negative results

- **The shell is still past the soft function limit**, as
  `deflate/first_pass.rs` was before it (`file_limits.py`): the contract's
  declarations moved out to `codec_pass.rs`, the step loop and the read job
  moved in.
- **One message lost its codec**: a window read for a checkpoint the pass has
  not placed, a defect's message, now says "a checkpoint", the spill holding
  no codec name but its failures' wording.
