# P55.7 — The default share, 10%: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D319"; no cache
format moved, an index recording the share it was placed within, and one begun at 15% is read and gone on with at it.

## What is there to build on

- **One constant moved**, `CheckpointBudget::DEFAULT`, which the flag's help is held to
  (`the_checkpoint_budget_is_a_share_and_its_help_names_the_default`). A cache begun under another share warns only where
  a run states one (`CacheMode::warn_of_another_budget`), so a cache begun at 15% is gone on with unsaid by a run that
  states none.
- **The five generated dumps read at it lose no place**: `control` in zstd at level 3 and under `long`, and `split` in
  zstd, gzip and lz4, one placing parse each, no figure (`runs/p55.7-default-20261220/places.txt`), so their pallets
  are as they were at 15%. `control_zst_long_tail` and the other gzip and lz4 inputs are unread.
- **`cache-written` reads the default, 8%, 5% and 2%**: a 10% leg would be the default's own, read twice
  (`shapes.REPEAT_SHARES`). It still refuses a sitting whose default leaves a place out of any of its three files, its
  prose saying none is, not because no dump meets the default (`default_problems`). Its published table stands as taken,
  its 10% row today's default.

## What the next slices meet

- **55.7.1**: a zstd dump at level 3 can now have a place or a few left out with nothing stated, and one is enough for
  the warning that few places are held, which the manual still describes so.
- **55.8**: koji's tar is expected to lose 17 places of 31,154, all in its first 260 MB compressed
  (`runs/p55.7-share-20261220/out.txt`), each making a pallet of two parcels.
