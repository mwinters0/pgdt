# P55.1 — The index holds a pallet's parcels: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D320"; the cache's
format is 133.

## What is there to build on

- **A parcel start is each leaf crate's `ParcelStart`**: a plaintext offset, a compressed one (gzip's a bit) and the
  CRC-32 of the parcel it begins, gzip's as a `Check`. `Index::parcel_starts()` lists them in file order,
  `PalletTask::parcel_starts()` a pallet's own, and `Index::from_parts` takes them after the checkpoints. Every parcel has
  one, a pallet's first included ([55.1.1's notes](roadmap-P55.1.1-parcel-starts-notes.md)).
- **`PalletTask` is no longer `Copy`**: it carries the index's parcel starts as a shared slice, a clone a count, and
  `PalletRead::task` answers a reference.
- **`Forward::withdraw` keeps the place as a parcel start** in every pass, gzip's parallel one included (`Placement`),
  and folds no CRC-32 back into the pallet before: each pass already cut its check at every place it placed, kept or not,
  so a parcel's check is the run since the last place. lz4's and zstd's engines have no `uncut`.
- **An unfinished index holds no parcel start of its open pallet**, so
  `Forward::index` after a withdrawal is the index before it, and a resume over it places those parcel starts again.
- **gzip's resume combines its member's prefix over parcels**, a parcel start's check among them
  (`Index::member_prefix`), so a pass resumed inside a member with parcel starts before it still compares the member's
  trailer.
- **The persisted parts carry the parcel starts**, each with its CRC-32, after the checkpoints; a tail (`IndexTail::of`)
  holds the parcel starts from its first checkpoint's on, and `IndexTail::shared` counts a checkpoint alike only with the
  parcel starts of the pallet it begins.
- **`CompressionIndex::parcel_count`** is its parcel starts; `CompressionShape` carries `pallets` and `parcels`,
  `info --json` both, and `info --detail`'s line names the parcels only where they differ from the pallets.

## How a pallet's decode meets a parcel start

- **lz4 and zstd hold a parcel start to where it is**: each place a decode could begin reports its compressed offset,
  and the parcel start must be met there at its plaintext, or the decode is refused as disagreeing with its index.
- **gzip holds a parcel start to its plaintext and CRC-32 alone**, the output cut at each one's plaintext, as an end
  before a static deflate block's symbol is (D118): a pallet decode sets no mark, so it never stops at a symbol, and its
  compressed position there says nothing. 55.3's decode, stopping at a parcel's end, goes on with the same inflater and
  needs nothing of the parcel start's bit; the first to read one is 55.5, sizing a parcel's compressed extent by it.

## What is unread

- **Only a binding share makes a pallet of several parcels**, and the default leaves no place out of the fixtures (D319):
  `a_cache_keeps_the_checkpoint_budget_it_was_begun_under` is the one end-to-end case, at `none`, where every place of
  each codec's file is a parcel start and `info` says one pallet of three parcels.
