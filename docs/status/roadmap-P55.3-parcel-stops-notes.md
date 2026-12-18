# P55.3 — A pallet's decode stops at a parcel's end: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D321"; no cache
format moved, and no reader in `pgdt-io` changed.

## What is there to build on

- **Every `PalletRead::read` stops at the end of the parcel it is in**, in each leaf crate: it produces nothing past
  `parcel_end()` and returns once that parcel is checked, possibly having produced nothing, and the next read goes on
  into the next parcel with the same decode. `parcel()` is which of the pallet's parcels the decode is in (their count
  once finished) and `checked()` the plaintext offset every byte before which has been checked: the parcel's start, or
  the pallet's end once finished. A caller hands on a parcel once `checked()` has reached its end, never on
  `position()`: lz4's and zstd's plaintext reaches a parcel's end before its check where a frame's end mark, checksum
  or skippable frames lie between it and the next parcel start, and a short supply can stop the read there.
- **lz4 and zstd stop where the decode rests at the next parcel start's compressed offset**, so after a stop
  `compressed_position()` is that parcel start's `offset`: what 55.5 fetches a parcel from. A decode rests at every
  place before reading it, a legacy frame's next frame included, so a place read at a parcel start's offset was
  already met there. gzip stops as its plaintext reaches the parcel's end; its compressed position says nothing (D320).
- **A parcel of no plaintext is real**: a withdrawal owes the next checkpoint at the first place carrying no window, so
  a frame start can follow its parcel start at the same plaintext (lz4's
  `concatenated_frames_of_every_kind_are_one_index`). Its stop produces nothing and checks the CRC-32 of nothing, so a caller decoding a parcel at a time loops while
  `parcel()` is the one it wants, not while `checked()` is short of its end.
- **Each leaf crate's tests decode every multi-parcel pallet a parcel at a time** (`by_parcel`, in lz4's and zstd's
  `tests/support` behind `check_pallets`, and in gzip's `pallet/tests.rs`), each parcel into room exactly its length
  with the rest of the file fed, against the pallet decoded whole; and a changed byte is refused at its parcel, the
  parcels before it handed out checked.
- **What a run does today is unchanged**: the default share keeps every place, so a pallet is one parcel and its reads
  stop where they stopped. A binding share's multi-parcel pallets are now read in reads that stop at each parcel start,
  which the `pgdt-io` wrappers already loop over, a read producing nothing being theirs to repeat.

## What is unread

- **lz4's room is the parcel's, not the pallet's**: a block is decoded straight into the caller's room only where the
  frame's largest block fits there, so the last block of each parcel now goes through the engine's own buffer, as the
  pallet's last did. The cost is a copy of at most one block a parcel; no figure prices it, and 55.6's sitting is the
  first to read a run with parcels narrower than pallets.
