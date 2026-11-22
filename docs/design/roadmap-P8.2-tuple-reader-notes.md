# P8.2 — The tuple reader and transcoder: notes

Slice 8.2 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), split: what
landed is the reader and the transcoder, held to the `COPY` reference wherever
the reference is of the same database load; `8.2.1` regenerates the three
schemas whose `INSERT` sets are not ("What remains").

## What the next slices inherit

- **`crate::insert`, unreachable but by its tests** (`lib.rs` expects its dead
  code outside a test build). `InsertReader::statement(src, at, out)` reads one
  statement from `at` and returns its `;`, its end, and a `Refusal`; it hands
  `out: impl Tuples` the `Header` at `VALUES` and each `Tuple` at its `)`, with
  the `(` and `)` offsets and each `Field`'s span. A refused statement is still
  read to its `;`. `transcode(src, tuple, keep, out)` writes the fields `keep`
  names as one `COPY` row, a kept `DEFAULT` refusing; the run's columns and
  which positions to keep are 8.3's.
- **The reader's regions are the lexer's**: `Lexer::line_boundaries` reports
  each region's open and close (`lex::Boundary`), its literal prefix and
  `quotecontinue` included, and the reader cuts only the code between them.
  `Lexer::line` is that lexing with no observer, so the scanner's and
  `StatementScan`'s calls are unchanged.
- **Two statement ends exist until 8.3 merges them** (the concept map's "Not in
  one place"). The reader's `;` is psql's, the first outside every region and
  parenthesis; `StatementScan::complete` wants a line whose last byte is a `;`,
  so `INSERT …; -- note` (`ceiling.sql`'s `commented`) is incomplete to it and
  the map joins it to the next statement. The spec moves `StatementScan` into
  `insert` extended with this `;`.
- **Some refusals are found only by transcoding**: an escape the server's
  lexer refuses, `\v` (I97), an `X''` digit. 8.3's unreadable-statement record
  either transcodes each tuple at the map or is joined by 8.4's refusal of the
  row; the reader alone does not find them.
- **A header is parsed into `String`s per statement**, a table name and its
  columns, which under `--rows-per-insert=1` is per row. 8.3, settling a run's
  columns once, can compare the next statement's header bytes instead (`KD9`).
- **`Construct` has no message yet**; 8.3's refusal error gives it one.
- **`pgdt_fixtures::inserts(name)`** gives a hand-written dump and its `COPY`
  reference, `HAND_WRITTEN_INSERTS` naming the five; `pgdt-dump` reaches
  `pgdt-fixtures` as a dev-dependency without `mapping`.
- **The test finds a run by its `TABLE DATA` comment** and pairs it with the
  reference's block by entry name, so a partition written through its root is
  paired with its own block, both dumps naming the root
  (`insert/tests/fixtures.rs`). 184 generated dumps hold every row byte for byte
  but three schemas' ("What remains").

## What remains: `8.2.1`

- **`objects`', `partitions`' and `timescaledb`'s `INSERT` sets are of another
  load than their `default.sql`**: 8.1 regenerated the sets alone, so a
  `now()` value (`objects.widgets`, TimescaleDB's catalog), a hash-on-enum
  partition's rows (routed by the enum's OIDs: `partitions`' `feel_*`,
  `shuffle_*`, `spread_*` at 14) and a TimescaleDB chunk's rows differ from
  the reference's. `OTHER_LOAD` reads and transcodes their rows and holds none.
  Regenerating each schema whole at every major (TimescaleDB at its pins)
  makes the pair one load, moving every set's `\restrict` key and those
  `default.sql`s' times, and the tests pinning them. Holding their rows is
  8.5's differential too.

## Negative results

- **The generator wrote every dump through Python's text mode**, which reads a
  raw CR as a newline: `edge_cases`' `escapes` row 13, a CR, which
  `--inserts` writes raw (I90), was a newline in its four `INSERT` sets at every
  major. `generate_fixtures.py` now writes `pg_dump`'s bytes and restores from
  them; the 24 files carry the CR by hand, regenerating them alone moving their
  `now()` values off `default.sql`'s. The regeneration that showed the byte is
  `runs/p8.2-cr-regen/generate.log`.
- **A bare number is transcoded as spelled**, `+` and `_` dropped. A ceiling
  form `*_out` writes otherwise is not the reference's bytes: `ceiling.sql`'s
  `signed` reads `1.5e+3` and `-2.5E-1` where its restore's `COPY` says `1500`
  and `-0.25`, held to their spelling. Likewise a float's `-0`, which a restore
  stores as `0` (`doNegate` negates the integer constant), reads `-0` as `COPY`
  does; and a bare number in a non-numeric column reads as spelled (`007`) where
  a server stores its text (`7`). STATUS, "Decisions worth another look".
- **A non-decimal integer (`0x1F`, PG16) is refused**, not read: reading it
  needs a conversion no decoder makes. `U&''` under `off` is refused as the
  server refuses it.
