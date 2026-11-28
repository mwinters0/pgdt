# P8.3.9 — The carry holds a unit across lines: notes

Slice 8.3.9 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md). No format
change, and nothing outside its tests holds a unit yet: `Scanner::hold` is
the run state's to call, which `8.3.10` builds.

## What the next slices inherit

- **`Scanner::hold(Some(at))` and `hold(None)`** keep a unit unconsumed
  though scanned: `take_consumed` answers the bytes before it, `ahead()` the
  bytes scanned past it, which the next buffer begins with and the scanner
  reads on past. `at` lies in the buffer, at or before `position()`. The run
  state sets it after each line it feeds the reader, from
  `InsertReader::held_from()`.
- **`position()` stays the scan's cursor**, every event's offset; **`held_from()`
  is the first byte not consumed**, what a carried line's start, a resume and
  `LineTooLong` name. They differ only while a unit is held.
- **Every line of a held unit is scanned from a span holding the unit from its
  first byte** (`ChunkEvents::span`), so the reader is handed that span and
  its base as `src` and `base`, whichever pass and chunk the line falls in.
- **A unit released is measured to `position()`**, the end of the line that
  ended it, and refused past the bound as `LineTooLong` with no table; one
  carried past it is refused by the read loop before the read is absorbed,
  naming `held_from()`. `8.3.10` names the run's table on either.
- **A carry pass over a unit's line hands out no frozen line**
  (`ChunkEvents::held` is `None`): a replay reading a run (`8.5`) keeps no
  view of the carry, a run's rows being transcoded.
- **An interior piece holds nothing**: `scan_read` records what it consumed
  through `Passes::consumed`, no bytes ahead. A run's pieces read a chunk at a time (`8.7.4`) need
  `consumed_ahead` reached from `pgdt-mapping`.
- **A hold is never open at a `COPY` header or a large-object `BEGIN;`**:
  `hold` asserts it is outside a block, and nothing releases one there; the run
  state ends its run before either.

## Negative results

- **A unit is held past what its draw and the bound say**, by up to a chunk
  and the carry pass's line, and the whole-chunk join draws past the unit by
  up to a chunk: `8.3.11` joins a unit past its chunk term a line at a time,
  so the bound, the draw and a map's record all measure its hold.
- **`scan/chunked.rs` grows further past the soft function limit** (the
  `seams` meter): `Leftover::Unit` is one more case of the carry's one
  matched value rather than a type of its own, which the next seams round
  weighs.
- **No figure is re-taken**: a `COPY` row's path is unchanged but for one
  subtraction where each pass ends, and the figures declaring the scanner are
  stale by path already.
