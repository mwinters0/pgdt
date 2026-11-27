# P8.13.2 — A row's excess drawn: notes

Slice 8.13.2 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), the draw
half `8.13` left (the 2026-11-25 history entry, "8.13 split: the record and
the carve, then the draw"). The decision is `decisions.md`'s D189.

## What the next slices inherit

- **The stop is the scanner's, and the read loops are unchanged**: a
  `ChunkedScanner` handed draws (`next_chunk_folding` with a `Drawing`) tells
  its scanner so (`Scanner::draws`), and a run's reader stops at a sized
  tuple's `(` (`Tuples::stops`, `InsertReader::stopped`, `Parse::at_tuple`,
  `StatementScan::at_tuple`). The chunk ends there (`ChunkEvents::stop`):
  its rest from the `(` is the next chunk where the read holds the `(`, and is
  read again from the source where only the carry did. The next absorb draws
  the excess (`Scanner::run_drawn`, `absorbing_charge`). So `forward.rs`,
  `backfill.rs` and `backfill/run.rs` draw it unchanged; `stream/replay.rs`
  only marks the excess's row as a drawn line's, ending its batch (D159).
- **A loop drawing nothing never stops**: the preamble scan, a leader piece,
  `pgdt-fixtures` and every test reading through `next_chunk` read a run as
  before; `ChunkedScanner::drawing` turns the stop on for a test.
- **Sizing is a transcode into `Sizing`**, which counts and keeps nothing,
  `RowOut::since` answering `None` so an escape string's UTF-8 check is
  skipped; the write's `Excess::of` is held to the sizing by a
  `debug_assert` in `Closing::tuple`, so every debug test reading a run
  drawing is that check.
- **A run's rows are dropped as a chunk's events run out**
  (`Run::drop_rows`), every tuple the chunk closed having gone out, where
  they had lived until the next line was read; so a draw returning an excess
  is made once its row is gone. `8.13.1`'s term charges what a line within
  its chunk writes up to then.
- **`interior.rs` passes no excess**: a piece reads `COPY` rows only. `8.7.2`'s
  pieces over a run need the stop at a piece's read loop, which has no
  `ChunkedScanner`.

## Negative results

- **Stopping only where a draw would wait was not built**: the scanner is
  synchronous and the draw a future, so a tuple is stopped at whether or not
  its draw then waits; one admitted at once costs the chunk ending early, its
  rest kept without a copy.
- **A carry's bytes from the `(` are not kept** (`Leftover::Dropped`): kept,
  they join the next chunk's first line and are measured with it against the
  bound as one line. Read again from the source instead, on forms `pg_dump`
  never writes.
