# P55.1 — The index holds a unit's blocks: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D320"; the cache's
format is 133.

## What is there to build on

- **A stop is each leaf crate's `Stop`**: a plaintext offset, a compressed one (gzip's a bit) and the CRC-32 of the
  block it begins, gzip's as a `Check`. `Index::stops()` lists them in file order, `UnitTask::stops()` a unit's own, and
  `Index::from_parts` takes them after the checkpoints. A checkpoint's own CRC-32 is now its unit's first block's.
- **`UnitTask` is no longer `Copy`**: it carries the index's stops as a shared slice, a clone a count, and
  `UnitRead::task` answers a reference.
- **`Forward::withdraw` keeps the place as a stop** in every pass, gzip's parallel one included (`Placement`), and no
  longer folds a CRC-32 back into the unit before: each pass already cut its check at every place it placed, kept or
  not, so a block's check is the run since the last place. `Engine::uncut` is gone from lz4's and zstd's engines.
- **An unfinished index holds no stop of its open unit**, and its last checkpoint no CRC-32, so `Forward::index` after
  a withdrawal is the index before it, and a resume over it places those stops again.
- **gzip's resume combines its member's prefix over blocks**, a stop's check among them (`Index::member_prefix`), so a
  pass resumed inside a member with stops before it still compares the member's trailer.
- **The persisted parts carry the stops**, each with its CRC-32, after the checkpoints; a tail (`IndexTail::of`) holds
  the stops past its first checkpoint, and `IndexTail::shared` counts a checkpoint alike only with the stops of the unit
  it begins.
- **`CompressionIndex::block_count`** is units plus stops; `CompressionShape` carries `units` and `blocks`, `info
  --json` both, and `info --detail`'s line names the blocks only where they differ from the units.

## How a unit's decode meets a stop

- **lz4 and zstd hold a stop to where it is**: each place a decode could begin reports its compressed offset, and the
  stop must be met there at its plaintext, or the decode is refused as disagreeing with its index.
- **gzip holds a stop to its plaintext and CRC-32 alone**, the output cut at each stop's plaintext, as an end before a
  static block's symbol is (D118): a unit decode sets no mark, so it never stops at a symbol, and its compressed
  position there says nothing. 55.3, whose decode stops at a block's end and goes on, needs the decode to stand at the
  stop's bit; for a symbol that is the walk the forward pass does, with the stop's plaintext as the mark.

## What is unread

- **Only a binding share makes a stop**, and the default leaves no place out of the fixtures (D319):
  `a_cache_keeps_the_checkpoint_budget_it_was_begun_under` is the one end-to-end case, at `none`, where every place of
  each codec's file is a stop and `info` says one unit of three blocks.
