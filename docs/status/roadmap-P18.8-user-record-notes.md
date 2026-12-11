# P18.8 — the user's record: notes

What the wrap inherits from writing P18 into what a user reads
([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "Slices", 8).

## What landed

- **The manual**: [`../manual/dump-inspection.md`](../manual/dump-inspection.md),
  "zstd and lz4 files", after gzip's section: the serial first pass, the
  window-derived spacing and the cache's windows growing by a twelfth of a
  zstd dump, `zstd:long`'s warning and its decode's memory refusal, a
  later wider frame, the window ceiling and the dictionary refusal, the
  seekable format read at open, and what is checked. A paragraph in "Reading
  a dump over HTTP"; the codec lists elsewhere in the manual, in
  [`../manual/pgdt-sql.md`](../manual/pgdt-sql.md)'s SOURCE, and in
  `--jobs`'s help (`crates/pgdt/src/parallel.rs`, its four snapshots
  re-accepted) name zstd and lz4.
- **The matrix**: [`../design/pg-dump-compatibility.md`](../design/pg-dump-compatibility.md)'s
  `--compress` row names the zstd and lz4 fixtures, and the `.zst`, `.lz4`
  row is `Tested (fixture)`.
- **The README**: zstd ticked, lz4's seekability stated as gzip's is.

## What the wrap inherits

- **`pgdt info` says nothing of a file's checks, for any codec**: the spec's
  clause naming a zstd or lz4 file unchecked is struck, and the manual says
  what each codec checks, xz's and gzip's included
  ([2026-12-11](history/2026-12-11.md), "Decisions reviewed: 18.8, a frame
  with no check").
- **Every example is a run's output**, at `c36e1b2e`'s check build
  (`target/release-image/target/debug/pgdt`) in `contained.py`, the paths
  shortened: the `long` refusal over the `compress-zstd-long` fixture, the
  rest over a 100 MB synthetic dump compressed by the `zstd` 1.6.0 and `lz4`
  CLIs, and the seek-table lines over a seekable file written by hand (98
  one-MiB frames and the RT35 footer), no seekable writer being installed.
  None of those inputs was kept.

## Negative results

- **A cache's windows are measured, not modelled**: the 100 MB level-3 file's
  cache held 8.5 MB, four 2 MiB windows, which is where the manual's
  twelfth comes from; the `lz4` CLI's file held 75 KB, its default blocks
  independent and so carrying no window.
