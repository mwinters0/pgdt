# P54.3 — The map's frontier appended to: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md),
"D62"; `KD5` is struck, its mechanism gone.

## What it read

- **With no cache, mapping goes as the block count**: `map-only`, `per-block-quadratic`'s no-cache table
  ([`../design/measurements.md`](../design/measurements.md), "Per-block cache saving is quadratic in
  block count"), a sitting of its own (`runs/measure-20261216T170332/`).
- **No other reading is owed by this slice.** Two tables price the old rebuild and are red for it, the
  cached one of `per-block-quadratic`, which `preamble-prepass` borrows from, and the `--cache none`
  legs of `rss-attribution`, which borrows from `peak-rss`; so neither may be published alone, and
  they wait for a sweep. `cache-written` is red too, its reader's files having moved; its sizes are
  of a cache whose form this slice leaves alone.

## What is there to build on

- **Every `COPY` block's and `INSERT` run's close joins its spans to the map in one place**
  (`close_block`, by `splice` and `Builder::take_spans`), whatever the save throttle says, the file's
  end being the one other. It is where 54.7 finds the closed spans it journals.
- **A span that has joined is not yet all it will be**, which 54.7's frames must allow for: the last
  one's `end` moves to where the next one joined starts, and a span past the preamble has no text
  until the pass reaches the file's end and attaches every span's.
- **An interrupt saves every block that closed.** So a dump ending on a block, which `pg_dump` never
  writes, saves as a complete map without that text wherever an interrupt lands after the close, not
  only where a save fell due there: `KD178`, a little wider.
- **54.7 owes that cached table**, `per-block-quadratic` with a cache, so it needs a sweep or a
  figure of its own.

## Negative results

- **An open reads a small file whole**, its check for an archive asking for more than the file holds,
  so a test whose source waits for a read of the file's end must put that source in place past the
  open (`a_read_dropped_attaching_the_text_leaves_the_map_at_its_last_block`).
