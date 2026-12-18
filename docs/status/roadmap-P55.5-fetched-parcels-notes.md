# P55.5 — The fetched arm reads by parcel: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D323"; no cache
format moved.

## What is there to build on

- **Both arms' parcel paths are one shape**: the slot the largest parcel, the parcel cache keyed by parcel, a pallet of
  one decoded whole, a parcel of a pallet of several by a decoder standing in `Standing`, which both sources hold. The
  local arm decodes through `Standing::decode`; the fetched one takes and stands its decoders around the fetches between
  parcels (`FetchedCompressedSource::by_standing`), so `Standing::take` and `Standing::stand` are the shared contract.
- **`Parcels` carries each parcel's compressed extent** (`Parcels::compressed`, `widest_compressed`), read off each
  codec's parcel starts as `ParcelMark`s: lz4's and zstd's from their offset to the next's, gzip's from its bit's byte
  less `STOP_LAG` to the next bit's byte rounded up, an `.xz` block's its whole extent. `Codec::widest_compressed` and
  `Codec::largest_pallet` are gone; `CompressionIndex::largest_pallet` answers the second where it is still wanted.
- **A fetch begins where the decode stands** (`PalletRead::compressed_position`), not at the parcel start's byte: a
  gzip decode stops by its plaintext and may still have a block's end code or a member's trailer to read before the
  next parcel start (D320), and a decode begun at the pallet's start fetches from the extent's start.
- **A decode is fed no further than the source holds** (`Positioned::held_end`), so a parcel's window stops its decode
  at the parcel's end. A file holds itself to its end, and a pallet's window its pallet's, so neither arm's other paths
  moved.
- **`PalletRead::skip_parcel`** passes the parcel a decode is in, checked and dropped; `read_parcel`'s passing loop is
  written over it.
- **The declined-parcel-path note names the largest parcel** (`PlanNoteKind::CompressedParcelPathDeclined`'s
  `largest_parcel`), in its container's words: a block for `.xz`, a parcel elsewhere. The manual's example says "its
  largest block".

## What is unread, and what the next slices meet

- **The fetched piecewise arm still fetches a pallet's whole window** (`HeldPallet`), so where a share leaves
  checkpoints out, the window that arm holds widens with the pallet, past the parcel window the source's charge names:
  55.5.1 fetches it by parcel and charges it (`KD251`).
- **A read landing inside a fetched pallet fetches each parcel before it**, one request each, from the pallet's start,
  where the local arm reads them in one decode. No figure prices the requests; 55.6's sittings are local.
- **`STOP_LAG` is arithmetic, not a reading**: a gzip decode standing further back than it still reads correctly, its
  window then wider than the charge by the difference. No test builds a pallet whose parcel starts sit at a member's
  start, which no pass places today, a member start being a checkpoint.
