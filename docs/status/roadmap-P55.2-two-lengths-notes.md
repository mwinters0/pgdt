# P55.2 — zstd's two lengths: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D286", rewritten to
this shape; the cache's format is 135.

## What is there to build on

- **`pgdt_zstd_seek::Spacing` is a pass's two lengths**, `parcel` and `checkpoint`; `spacing(base, window)` answers
  `base` for the first and the larger of it and twelve windows for the second, and `Spacing::uniform` one length for
  both, a seek table's index and every test pass at a stated spacing among them. `Forward::new` takes one,
  `Index::spacing()` answers it, and `Index::from_parts` refuses a parcel spacing wider than the checkpoints'.
- **A place the parcel spacing owes and the checkpoint spacing does not is a parcel start alone**, never handed to the
  caller: no step returns at it, and no window is judged against the budget there. Its acceptance rule is a
  checkpoint's (an RLE table's resume settled by the next block), so every parcel start is still a place a decode
  could have begun, and a frame's start is one at the skippable frames before it.
- **The checkpoints and their windows are a one-length pass's at the checkpoint spacing**, and where that spacing is a
  multiple of the parcel's the parcel starts, each with its CRC-32, are a one-length pass's places at the parcel spacing
  (`parcels_at_one_spacing_lie_inside_pallets_at_a_wider_one`). Where it is not — a window a descriptor's mantissa
  states — a checkpoint can fall between two multiples of the parcel spacing, so the parcel ending there is shorter.
- **A resume places the open pallet's parcel starts again** from the last checkpoint, the next parcel owed at the
  multiple after it as in the whole pass; a withdrawn checkpoint stays the parcel start it was, every other one
  unmoved.
- **The persisted form** carries `parcel_spacing` beside `spacing`, the checkpoints'. `ZstdIndex::spacing()` is still
  the checkpoint spacing, which `info`'s D19 warning and `is_seekable` read unchanged; nothing in `pgdt-io` reads the
  parcel spacing yet. `held::indexed_spaced` builds a test's index at two lengths.

## What is unread

- **No reader moved**: a pallet is still decoded whole and charged at the widest, so a `long` dump's 1.5 GiB pallets
  are now 24 MiB parcels in its index and in `info`, and still held whole. `pg_dump`'s default frame spaces both at
  the shipped spacing, so its index is the one 55.1.1 built.
