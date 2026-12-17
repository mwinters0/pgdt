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
  (`WindowProvider::stored_window`, `read_window` over it). So 54.6's store and a cache's section are read by
  one path, and a save copies bytes it never decodes.
- **The store knows each window's place and stored length, and no CRC-32**: a save takes one over the bytes
  it copies, for the section's table. A journal's frame names a CRC-32, so 54.7, or 54.6 in making the store
  the cache's file, takes it as the window is appended (`stored::write`).
- **A write failing partway through a window leaves the store's end where it was**, so the next window is
  written over the part: what a killed run leaves past its last frame is to 54.6 the same case.
- **The section's table follows the windows**, its length the index's checkpoint count, because a save learns
  a seek table's windows' stored lengths only by compressing them. 54.6 writes the head after the windows,
  so the table can then go into it, one per stream.
- **A seekable zstd file's windows are compressed at each save**, the one kind no pass places: they are its
  seek table's entries, read at open and held.
- **`zstd-resident`'s two builders are each stopped by its spill** (`scripts/measurement/shapes.py`, `SPILLED`): each
  waits for a file with no name in the cache's directory to hold bytes. 54.6 makes the cache's own file the store, so
  that wait then never ends but by the builder finishing, and 54.6 must teach it the new file, which holds the first
  builder's windows as the second begins: the wait is then for a window past those.

## Negative results

- **The frame a window is stored in must be written as a stream.** Compressed whole into a buffer, a `long`
  frame's 128 MiB window wants up to as much again while the pass's decodes are live; streamed, libzstd's own
  window stops at 512 KiB (`a_stored_window_s_frame_declares_a_bounded_one`). Read back, the stored form is
  held whole, before the decode it is for begins.
