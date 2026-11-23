# P8.3.11 — A held unit joins a read a line at a time: notes

Slice 8.3.11 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md). No format
change, and still nothing outside its tests holds a unit: the run state that
calls `CopyScanner::hold` is `8.3.10`'s.

## What the next slices inherit

- **A unit's hold is what the carry holds, to the LF ending it**, past the
  chunk term: `ChunkCarry::unit_join` is the one rule the bound
  (`passes_bound`), the draw (`charge_absorbing`) and the absorb share. Within
  the term a chunk still joins whole, drawn for nothing and short of the
  bound. `8.4`'s longest hold is that measure, so `8.5`'s carve and floor are
  exact for a run (D160, D161).
- **A chunk's `read()` can repeat the end of the one before**: while a carry
  pass leaves a unit, `ChunkedScanner` hands the read's rest out again as the
  next chunk (`kept`, a slice of the same allocation, `read_pos` moved back to
  it), read from no source. A replay retaining each chunk's `read()`
  (`stream/replay.rs`, `chunks.retain`) meets overlapping ranges once it
  reads a run (`8.5`); a loop counting bytes per chunk counts the rest again.
- **A loop driving `feed` by hand reads the kept rest first**, as
  `next_chunk_folding` does: the tests' `hold_units` is the pattern.
  `ChunkCarry` alone keeps nothing, so an interior worker over a piece, which
  holds no unit, is unchanged.
- **What the in-place pass leaves of a unit goes to `tail`**
  (`Leftover::Tail { ahead }`), at most a chunk, drawn for at the next chunk
  as a tail is; `Passes` no longer reaches the line's buffer.

## Negative results

- **A unit of many short lines is one `next_chunk` per line** once past the
  chunk term — a draw, a bound check and a pass each — where a whole chunk
  joined them in one. Each byte is still copied and scanned once; `8.6`'s
  profile prices the per-line cost (D173's "Reopens").
- **`scan/chunked.rs` grows further past the soft function limit** (the
  `seams` meter), by `unit_join`, `Leftover::ahead` and `Passes::kept`.
