# P54.3 — The map's frontier appended to: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md),
"D62"; `KD5` is struck, its mechanism gone.

## What it read

- **With no cache, mapping goes as the block count**: `map-only`, `per-block-quadratic`'s no-cache table
  ([`../design/measurements.md`](../design/measurements.md), "Per-block cache saving is quadratic in
  block count"), a sitting of its own (`runs/measure-20261216T170332/`).
- **No other reading is owed by this slice.** Two tables price the old rebuild and are red for it: the
  cached one of `per-block-quadratic`, which is 54.7's to take, and the `--cache none` legs of
  `rss-attribution`, which borrows from `peak-rss`, so may not be published alone and waits for a sweep.

## What is there to build on

- **An interrupt saves every block that closed.** So a dump ending on a block, which `pg_dump` never
  writes, saves as a complete map without its spans' text wherever an interrupt lands after the close, not
  only where a save fell due there: `KD178`, a little wider.

## Negative results

- **An open reads a small file whole**, its check for an archive asking for more than the file holds,
  so a test whose source waits for a read of the file's end must put that source in place past the
  open (`a_read_dropped_attaching_the_text_leaves_the_map_at_its_last_block`).
