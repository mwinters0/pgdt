# P54.4 — A window stored compressed: notes

What the next slices inherit. The decisions are [`../design/decisions.md`](../design/decisions.md), "D114"
and "D115". **The readings it owes are not taken**, so nothing here says what the compression costs a first
pass or a resumed read.

## What remains

From the commit holding this change, each published alone
([`../design/measurements.md`](../design/measurements.md), "A figure may be published outside the sweep"):

- **What it costs, as two builds**: `cd scripts && uv run measure.py --alone --baseline <that commit's
  parent> --figure frame-first-pass,gzip-first-pass,cache-written`, read with `--separation`.
  `frame-first-pass` and `gzip-first-pass` were last taken many commits back, so neither's old table prices
  this change. `cache-written`'s repeat query is the resumed read, eight zstd units each begun from a stored
  window. A zstd first pass slower past small is the maintainer's to weigh (P54's spec, "What must pass").
- **The three figures themselves**: `uv run measure.py --figure
  frame-first-pass,gzip-first-pass,cache-written`. `cache-written`'s prose says a zstd cache's windows are
  stored as they are and are 98% of it, which is true of the table it holds until then.
- **`gzip-resident` and `zstd-resident`**, the compression's context being billed no term: `--figure
  gzip-resident,zstd-resident`.
- **The maintainer's number for 54.8 waits on `cache-written`**: the windows' share of a default zstd dump,
  8.6% by hand ([54.2's notes](roadmap-P54.2-cache-figure-notes.md)).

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

## Negative results

- **The frame a window is stored in must be written as a stream.** Compressed whole into a buffer, a `long`
  frame's 128 MiB window wants up to as much again while the pass's decodes are live; streamed, libzstd's own
  window stops at 512 KiB (`a_stored_window_s_frame_declares_a_bounded_one`). Read back, the stored form is
  held whole, before the decode it is for begins.
