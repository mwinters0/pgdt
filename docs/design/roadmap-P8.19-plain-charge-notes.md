# P8.19 — A plain reader billed the chunk it holds: notes

Slice 8.19 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 19, split:
this slice is its first half, the bill; the second, a plain source
recommending what a reader costs so `--memory` carves a plain budget, is
`8.19.1`, which waits on the decision STATUS's "Decisions worth another look"
names ([2026-11-29](../status/history/2026-11-29.md), "8.19 split: the bill
landed, the recommendation waits").

## What landed

- **`Partitioning::anywhere(piece_bytes, partition_bytes)`**
  (`crates/pgdt-io/src/partition.rs`): a source cut anywhere states the width
  of a window's piece apart from what a reader is billed, and
  `window_end` sizes the window by the piece, so neither number can move the
  other (D8, rewritten).
- **`LocalFileSource::partitions`** (`crates/pgdt-io/src/source/local.rs`):
  pieces `PLAIN_PARTITION_CHUNKS` chunks wide, capped at `POOL_MAX_BYTES`, as
  before; a reader billed the one chunk it holds. At the shipped chunk and the
  default budget a plain pass affords 64 readers where it afforded 8.
- **The region floor** (`interior::arrange`) still reads the charge, so a
  plain region is cut once one chunk is left in the file rather than eight,
  the floor being a memory charge by its own doc.
- **The harness**: `shapes.PARSE_READER_CAP` and
  `figures.parallel.QUERY_SUBSTREAM_CAP` are both empty, no leg of
  `parallel-scan-throughput` being clamped inside `PARALLEL_JOBS` any more;
  their renderer tests supply a cap rather than read the shipped one.
- **The record**: `KD25` rewritten to its second half and owned by `8.19.1`;
  D84's "pricing a plain reader" rejection struck, a plain reader now being
  priced; the manual's `--jobs` paragraph, `roadmap.md`'s `POOL_MAX_BYTES`
  Future item and P22 sketch, and the `parallel-scan-throughput` write-up's
  account of its rows past eight corrected.

## What `8.15` inherits

- **The warm `INSERT` column's stop at eight is no longer a bill**: under the
  default budget a plain `parse` at a stated `--jobs` runs every reader asked
  up to 64, so a re-take reads what a ninth reader buys. No figure was
  re-taken here.
- **The probe's ceiling is the CPU quota, not the budget**, on this machine's
  24 threads: 64 readers fit the default budget at the shipped chunk, so the
  budget binds a plain probe there only under a `--chunk-size` past a
  twenty-fourth of it, or a `--memory` leaving less than it.

## What it moves beyond `parse`

- **A provider scan over a plain dump seats its `target_partitions`**: the
  span narrows toward the chunk before the count is cut (D84), and at 1 MiB a
  reader the default budget seats every count up to 32 with the span above
  its floor, where it stopped at seven. `KD112` — the count is
  `target_partitions` on any device — is no longer masked by the bill.
- **`pgdt query` over a plain dump is unchanged unasked**: its count is the
  source's recommendation of one (D2); at a stated `--jobs` it seats more, its
  merge still reading one at a time past the first round (`KD57`).

## Negative results

- **No `--count-pair`**: no per-read code moved, and a serial pass never
  reads the charge past `arrange`'s early return.
- **The pool is unchanged**: its slots are the budget's over the chunk,
  clamped at the readers it seats, so the default budget still pools every
  reader up to 64; nothing here charges a free list (`KD24` is a compressed
  source's).
