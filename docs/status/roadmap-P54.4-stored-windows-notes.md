# P54.4 — A window stored compressed: notes

What the next slices inherit. The decisions are [`../design/decisions.md`](../design/decisions.md), "D114"
and "D115".

## What it read

The five figures it moved are taken again and in [`../design/measurements.md`](../design/measurements.md):
`gzip-first-pass`, `frame-first-pass`, `cache-written`, `gzip-resident` and `zstd-resident`.

- **Its price is read between two builds and accepted**: a zstd first pass slower past small, lz4, gzip and a repeat
  query not ("D114"; [2026-12-16](history/2026-12-16.md), "54.4's readings reviewed: the price accepted,
  `zstd-resident`'s leg repaired"). The published tables price none of it: each one's last sitting is many commits
  back.
- **54.8's number: a default zstd dump's windows are 8.6% of it** (`cache-written`'s per-trace line, 72,273,826 stored
  bytes), the same as by hand before. That is past the "about 8%" at which P54's spec takes 10%, so the rule gives the
  next round share above, which the maintainer confirms at 54.8.
- **A save writes less, and more saves fall due**: over the saves' count, the bytes a trace's saves wrote are about 30%
  of what they were over the zstd file, 60% over the lz4 one and 70% over gzip's, whose map and statistics, copied as
  before, are most of them (`runs/measure-20261216T194139/` against `runs/measure-20261216T091055/`).
- **The compression's context, billed no term, shows in no resident**: every first pass, fresh or resumed, is inside
  `MEMORY_UNPOOLED_BOUND`, and no leg was killed.
- **Moves in the resident tables that nothing here attributes**, commits besides this slice's lying between each pair
  of sittings. The `long` frame's block path holds about a window less at one reader on the shipped build and the same
  on `system`. gzip's one-job cells hold 3 to 6 MiB more, the BGZF file's, which keeps no window, the most.

## What is there to build on

- **A provider answers a window's stored form, and one place decompresses it**
  (`WindowProvider::stored_window`, `read_window` over it), so a window put in a cache's file from elsewhere is bytes
  never decoded.
- **A seekable zstd file's windows are the one kind no pass places**: they are its
  seek table's entries, read at open and held.

## Negative results

- **The frame a window is stored in must be written as a stream.** Compressed whole into a buffer, a `long`
  frame's 128 MiB window wants up to as much again while the pass's decodes are live; streamed, libzstd's own
  window stops at 512 KiB (`a_stored_window_s_frame_declares_a_bounded_one`). Read back, the stored form is
  held whole, before the decode it is for begins.
