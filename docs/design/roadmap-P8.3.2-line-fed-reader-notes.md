# P8.3.2 — The tuple reader fed a line at a time: notes

Slice 8.3.2 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), split: what
landed is the reader the scanner's run state will drive; the scanner reading a
run, the run as a block and its rows handed on are `8.3.6`–`8.3.10` (STATUS's
checklist, and the 2026-11-22 history entry for why). No crate code reaches it
outside its tests, and no format change.

## What the next slices inherit

- **`InsertReader::begin(at)` and `line(src, base, line, out)`** read a
  statement a line at a time, the lexer's region, the grammar's state and an
  open literal carried between lines. `statement(src, at, out)` is the two over
  every line of one slice. A line after a `;` on the same line is the next
  statement's first, begun at the byte past it.
- **Positions are the caller's**: `src[0]` is at `base`, and every `Tuple`,
  `Field` and `Refusal` names a position, not an index. A scanner can give a
  run absolute file offsets or offsets from the run's start.
- **`held_from()` is what the caller keeps**: the statement's start until its
  header is handed on, then an open tuple's `(`, and `None` between tuples and
  once refused. A tuple spanning lines is the unit a run holds past its chunk,
  where a `COPY` block holds a line (the spec's "The row unit, and the
  positions the map records"). A line handed without a held byte is caught
  by a `debug_assert` and an out-of-range slice, never read past.
- **`Tuple` carries its bytes** (`Tuple::bytes`), so `transcode` and
  `RunColumns::transcode` take no `src`.
- **The fixture differential feeds every line in a buffer of its own**,
  holding no byte before `held_from` (`insert/tests.rs`, `fed`), and every
  unit test reads its statement both ways and holds the two equal.

## Negative results

- **A run's statement is not held whole** and read by the slice reader at its
  `;`: under `--rows-per-insert` a statement holds as many tuples as asked, up
  to the statement bound, where the spec's unit is the tuple. So the reader is
  fed lines, and holds the header's bytes only until `VALUES`, the grammar
  reading the name and column list there.
