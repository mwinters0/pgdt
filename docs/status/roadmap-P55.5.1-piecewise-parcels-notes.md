# P55.5.1 — The fetched piecewise arm fetches by parcel: notes

What the next slices inherit. The decisions are [`../design/decisions.md`](../design/decisions.md), "D15" and
"D323"; `KD251` is struck; no cache format moved.

## What is there to build on

- **The fetched piecewise arm holds one parcel's window** (`HeldPallet`): the live handle, the window of the parcel it
  was fetched for, and the pallet's first parcel. `FetchedCompressedSource::seat` walks a read's covering
  parcels the way `by_standing` walks a pallet's, a window fetched from where the decode stands to the parcel's end,
  each parcel before the wanted one skipped out of its own window, so no fetch is wider than `widest_compressed`.
- **Leaving a pallet checks the parcel its decode is in, on either piecewise arm** (`LivePallet::leave`, `M407`): the
  pallet's last parcel is completed, the pallet's own checks with it; any other is decoded to its end; one nothing of
  which was read owes nothing, and on the fetched arm one the window was not fetched for (`HeldPallet::leave`). A pallet
  of one parcel, every `.xz` block and every file whose share kept each place, leaves as before.
- **The piecewise partition is charged its chunk and `decode_bytes`** on both arms (`partition_advice`), the shape an
  archive entry's one partition already had: the local arm's decoder and input chunk, the fetched arm's decoder and
  parcel window. `the_piecewise_arm_is_charged_its_chunk_and_its_decode` holds it equal at every share.
- **`LivePallet` answers its parcel, its compressed position and a parcel skip**, which the fetched arm's walk reads.

## What is unread, and what the next slices meet

- **A read behind on the fetched piecewise arm begins its pallet again**, one request a parcel passed, as a read inside
  a pallet does on its parcel path. No figure prices the requests; 55.6's sittings are local.
- **No figure reads either piecewise arm's resident at a binding share**: `reserve` reads that arm's resident alone,
  and the charge moved here is arithmetic held by a test.
