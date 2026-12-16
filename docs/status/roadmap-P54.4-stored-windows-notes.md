# P54.4 — A window stored compressed: notes

What the next slices inherit. The decisions are [`../design/decisions.md`](../design/decisions.md), "D114"
and "D115".

## What remains

**What it costs is read and accepted**: a zstd first pass slower past small, lz4 level, no gzip cell separating
([2026-12-16](history/2026-12-16.md), "54.4's readings reviewed: the price accepted, `zstd-resident`'s leg repaired").

- **`zstd-resident`**: `cd scripts && uv run measure.py --figure zstd-resident`, the compression's
  context being billed no term.
- **Then the five figures folded into the document**, the other four already taken, in the directories that entry
  names. `cache-written`'s prose says a zstd cache's windows are stored as they are and are 98% of it, which is true
  of the table it holds until then.
- **The maintainer's number for 54.8 waits on `cache-written`**: the windows' share of a default zstd dump, 8.6% by
  hand ([54.2's notes](roadmap-P54.2-cache-figure-notes.md)).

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
