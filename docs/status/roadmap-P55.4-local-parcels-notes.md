# P55.4 — The local arm reads by parcel: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D322"; no cache
format moved.

## What is there to build on

- **`Codec::parcels()` is a file's parcels** (`codec.rs`'s `Parcels`): each one's plaintext, the pallet holding it and
  its place there, the largest, read off a complete index as each codec is built, an `.xz` block a pallet of one.
  `CompressionIndex::largest_parcel()` answers the same number from an index alone.
- **The parcel cache is keyed by parcel number** (`DecodeBudget::over` takes the slot). `DecodedParcel`,
  `ParcelCache::parcel` and `for_parcel` are the renamed slot; the fetched arm is on parcel numbers too (55.5).
- **A pallet of one parcel is decoded whole, as before**; only a pallet of several leaves a decoder standing, so a file
  whose first pass kept every place it owed, a `long` zstd file's aside, reads as it read.
- **`PalletRead::read_parcel` and `parcel()`** are the handle's parcel contract, written once over each adapter's
  `step` (`codec::read_parcel`, the `Steps` trait); `read()` still runs on past a parcel's end for the piecewise arm.
  `.xz`'s handle answers its block as its one parcel.
- **`Standing` is shared by the source, not held by a reader**, its cap over every decoder of the
  parcel path (55.4.1).
- **A decode's input term is capped by the file** (`input_chunk`, gzip's, lz4's and zstd's), so the charge does not
  move with the share; the buffer a decode builds is still capped by its pallet's compressed extent.
- **A worker's partitions are still cut at pallet starts**; its first read of one ends where its parcel does
  ([`roadmap-P55.4.4-first-read-notes.md`](roadmap-P55.4.4-first-read-notes.md)).

## What is unread, and what the next slices meet

- **A held batch over a pallet of several parcels pins more than `RetainedUnit::Partition` bills**, as one across
  pallets does — `KD23`.
- **A read inside a wide pallet decodes to its parcel and stops** (`cache-written`). `Parcels` adds a term per parcel
  beside the index, billed by nothing, as the index is (`KD26`).
