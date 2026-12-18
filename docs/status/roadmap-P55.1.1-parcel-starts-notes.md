# P55.1.1 — Every parcel its own start: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D320", rewritten to
this shape; the cache's format is 134.

## What is there to build on

- **A checkpoint is where a decode begins and its window**: its offsets and kind, no check. **Every parcel has a
  `ParcelStart`**, a pallet's first at its checkpoint's offsets, so `Index::parcel_starts()` holds one for each parcel of
  the decodable pallets, `PalletTask::parcel_starts()` a pallet's own with its first first, and `parcel_count` is the
  list's length. Parcel `n` of a file is `parcel_starts()[n]`, with no merge of two lists.
- **A pass keeps the open parcel's start last in its list**, its check empty until the parcel closes at the next place,
  kept or withdrawn. `withdraw` pops the checkpoint alone; nothing else moves. `Forward::index` leaves out the open
  pallet's parcel starts, as before, and a resume pushes the open start of the checkpoint it resumes at — gzip's only
  inside a member, a member's start being placed again as its header is read.
- **Two kinds of parcel carry no check, each a pallet of one parcel**: a zstd seek table's, its frames held to their
  entries, and a gzip pallet of whole BGZF members, held to their trailers, a walk's every pallet among them.
  `from_parts` refuses a parcel start with no check anywhere else, a second parcel inside either, a decodable pallet with
  no parcel start at its checkpoint, and a parcel start at a checkpoint's offset but elsewhere in plaintext.
- **gzip's `member_prefix`** combines the checks of the parcel starts between the member's start and the checkpoint
  resumed at, one list read once.
- **The persisted form** is a checkpoint with no CRC-32 and each parcel start with its own, `None` in the two cases
  above (`lz4`'s never). A tail from checkpoint `k` (`IndexTail::of`) holds the parcel starts from `k`'s own on, and
  `IndexTail::shared` compares each checkpoint with its pallet's parcel starts, its first included.
- **A kept place now costs a checkpoint and a parcel start**, where it cost one checkpoint carrying the check, each
  size held by `a_checkpoint_is_held_at_a_stated_cost`; the index is still billed by no charge (`KD26`).

## What is unread

- **`PalletTask`'s derived equality compares its index's whole parcel start list**, which it shares by count, not the
  pallet's own: a pallet of a partial index and the same pallet of the complete one are unequal. Nothing outside the
  tests compares tasks, and the test that did compares `parcel_starts()` and the ranges instead. 55.4, keying the parcel
  cache by parcel, should key by index and number, never by a task's value.
