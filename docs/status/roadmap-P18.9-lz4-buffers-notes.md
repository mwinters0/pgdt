# P18.9 — an lz4 decode's buffers reserved to its charge: notes

What `18.7.7` inherits. Admitted ahead of the readings
([`history/2026-12-10.md`](history/2026-12-10.md), "Decisions reviewed:
18.7.4, the lz4 file") because no resident reading could show `KD225`, which
this slice strikes.

## What landed

- **Each of an lz4 decode's two buffers is sized at a frame's header**:
  `Engine::fit`, called where a frame's header is read and where a decode
  begins inside a frame, gives the gathered piece a capacity of
  `Descriptor::gathered_max` (the longest stored block and its checksum) and
  the plaintext one of `block_max`, the two terms `Descriptor::decoder_bytes`
  counts for them, which now sums `gathered_max`. Neither grows inside the
  frame; tested by `engine/tests.rs`'s
  `a_decode_holds_the_capacity_its_charge_counts`, which fails without the
  reservation at the first frame header.
- **The charge is unchanged**: `decoder_bytes` and `DECODER_BYTES_MAX` count
  what they counted, so neither `pgdt-io`'s lz4 adapter nor `zstd-resident`'s
  charge mirror moves, and no cache format does.

## What `18.7.7` inherits

- **No buffer a decode in `pgdt-lz4-seek` holds grows past its term**: the
  two above, and the history, reserved at 64 KiB when a decode is built and
  drained before it is extended (`remember`). A pass's handed-out window
  (`Forward::window`) is refilled from empty and never passes 64 KiB.
  `lz4_flex`'s block decoder writes into the slice it is handed and allocates
  nothing, so the lz4 cells' secant reads what lies outside this crate,
  `pgdt-io`'s fed input among it.
- **A frame of another descriptor reallocates both buffers**, larger or
  smaller, so a decode's capacity is the frame it is in, not the largest it
  has read; frames of one descriptor reuse them.

## Negative results

- **The plaintext buffer is reserved where no block uses it**: a block whose
  room fits the caller's output decodes there, leaving `decoded` untouched. It
  is reserved anyway, the charge counting it; its pages are never written, so a
  resident reading does not see them.
