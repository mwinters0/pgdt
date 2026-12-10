# P18.7.2 — a zstd decode's blocks charged as held: notes

What `18.7.4` inherits. `18.7.2` was split
([`history/2026-12-10.md`](history/2026-12-10.md), "18.7.2 split: the blocks
charged first, the figure after"): the charge correction the spec puts ahead of
the reading ([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md),
"What a resident reading must show") landed here, the reading's instrument and
readings being the two rows after it.

## What landed

- **`pgdt_zstd_seek::decoder_bytes` counts five blocks**: this side's three —
  the engine's gathered block, and at a checkpoint holding an RLE table the
  resume's watched block and the one restated from it — each at a header and
  the largest body, and libzstd's two with `WILDCOPY_OVERLENGTH` past each.
  Its rustdoc is the account.
- **Each of the three is reserved to its own length**: `block::gather` and
  `block::restate` call `reserve_exact`, so a block buffer's capacity is the
  largest block it held, never the doubling of `extend_from_slice`; tested in
  `block/tests.rs`. A watched block stating more than its frame's largest is
  refused before its body is gathered.
- **libzstd's input buffer is not charged**, a call under STATUS's "Decisions
  worth another look", resting on RT36.
- **`KD226` rewritten** to the fourth window alone; `KD225`, `KD226` and
  `KD227` now name `18.7.4`.

## What `18.7.4` inherits

- **The charge a zstd decode is read against is this one**: a figure mirroring
  `decoder_bytes` mirrors `BLOCK_HELD` and `LIBZSTD_PAST_WINDOW`, not three
  bare blocks.
- **Two window-sized buffers still grow by doubling**: the history ring
  (`ring.rs`, filled by `extend_from_slice` up to the window) and a pass's
  handed-out window (`Forward::window`, cleared and refilled at each
  checkpoint). Neither writes past the window, so the capacity past it is
  touched only where the allocator reuses written memory. Nothing charges or
  reads it; a resident reading of a frame whose window is not a power of two
  is where it would show.

## Negative results

- **Reserving the history ring exactly is not the fix**: it grows a block at a
  time to a window of up to 128 MiB, so exact reservation reallocates and
  copies at every block, quadratic in the window.
