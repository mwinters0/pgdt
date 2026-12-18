# P55.4 — The local arm reads by parcel: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D322"; no cache
format moved.

## What is there to build on

- **`Codec::parcels()` is a file's parcels** (`codec.rs`'s `Parcels`): each one's plaintext, the pallet holding it and
  its place there, the largest, read off a complete index as each codec is built, an `.xz` block a pallet of one.
  `CompressionIndex::largest_parcel()` answers the same number from an index alone.
- **The parcel cache is keyed by what its source decodes into a slot**: a parcel number on the local arm, a pallet
  number on the fetched one, which still decodes a pallet whole into a slot of its largest pallet (`DecodeBudget::over`
  takes the slot). `DecodedParcel`, `ParcelCache::parcel` and `for_parcel` are the renamed slot; 55.5 moves the fetched
  arm onto parcel numbers and the type needs no change.
- **A pallet of one parcel is decoded whole, as before**; only a pallet of several goes through `Standing`, so a file
  whose first pass kept every place it owed, a `long` zstd file's aside, reads as it read.
- **`PalletRead::read_parcel` and `parcel()`** are the handle's parcel contract, written once over each adapter's
  `step` (`codec::read_parcel`, the `Steps` trait); `read()` still runs on past a parcel's end for the piecewise arm.
  `.xz`'s handle answers its block as its one parcel.
- **`Standing` is shared by the source, not held by a reader**, its cap `DecodeBudget::readers()` (`Seats::reading`,
  the announced count less those parked, one at least). 55.5 can hold one beside the fetched arm's `HeldPallet` or in
  its place; the fetched arm also needs a parcel's compressed extent, which 55.3's stop gives lz4 and zstd and gzip's
  parcel start bit gives gzip, read by nothing yet.
- **A decode's input term is capped by the file** (`input_chunk`, gzip's, lz4's and zstd's), so the charge does not
  move with the share; the buffer a decode builds is still capped by its pallet's compressed extent.
- **`PartitionRead::Whole { parcel }`** is the field renamed; a worker's first read of a piece is a parcel, its
  partitions still cut at pallet starts.

## What is unread, and what the next slices meet

- **`CompressedParcelPathDeclined` still names the largest pallet** (`pgdt_query`'s `compressed_parcel_path_declined`,
  from the index), while the local gate compares the largest parcel: where a pallet holds several, its "largest is"
  overstates what was compared, and its `reader_bytes`, the source's own, does not. Once 55.5 puts both arms on a
  parcel slot, the note can name `largest_parcel` for either.
- **A held batch over a pallet of several parcels pins more than `RetainedUnit::Partition` bills** — `KD23` widened, and
  under STATUS's "Decisions worth another look".
- **No figure has read this path**: a reader's resident at a binding share is 55.6's `zstd-resident` leg, and the
  repeat query's cost of decoding from a pallet's start is its `cache-written` reading. `Parcels` adds a term per parcel
  beside the index, billed by nothing, as the index is (`KD26`).
