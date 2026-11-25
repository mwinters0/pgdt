# P8.12 — A held tuple's row charged beside it: notes

Slice 8.12 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md). The
decision is `decisions.md`'s D187; its evidence is `long-line-resident`, taken
at `259bcd91` from `dcf9dc19`'s code ([`measurements.md`](measurements.md),
"What a held line holds resident").

## What the evidence settled

- **The charge bounds what a run's read holds**, read against
  `run_long_line_resident`'s falsifiers, written before the reading: a parse
  holds the unit and its row, a query those and its batch's copy, flat along
  the ladder to the bound, nothing outgrown kept at `pgdt`'s purge delay. No
  factor or charge moved.
- **Two remainders are left unattributed**, each with what would attribute it
  in the figure's account: what a four-partition query over a run holds at
  once, which spreads widely between reps, and a run's one-reader read
  running slower than at `dff6dace`'s take.
- **The figure's secant table states one and the factor as a query's
  "planned"**, the decode's bound, for `insert` as for `COPY`; a run's query is
  charged by `held_charge`, which its account reads it against.

## What the next slices inherit

- **`held_charge` is the one formula** a read loop's draw and a query's line
  charge are read off: a line writing a run's rows is charged its bytes and
  `RUN_ROW_FACTOR` times them charged as its reader's line. `8.13`'s exact
  excess (`KD197`) is a draw beside it, not a change to it.
- **Whether a carried line writes rows is the scanner's**, said at each
  chunk's end as `streams` is (`Scanner::line_kind`, `RunLine`): a run's
  line, or outside a block and a run one opening `INSERT INTO`, which the
  carry tells by its first bytes — so a run's first line is charged though
  the scanner meets the run only once that line is read. An interior piece's
  carry is never told, reading `COPY` rows alone.
- **The transcoder writes through `insert::RowOut`**, a `Vec` and a
  `LineMapping` each; `Written` picks one before a tuple, so the `Vec` path
  is the one that shipped. `Written` moves its rows to a mapping where a
  tuple's bound could take them past the chunk (`Scanner::chunked`, the read
  loop's), and a later tuple of the line writes there too; a `KD197` form past
  its reservation grows the mapping by `mremap`, keeping nothing.
- **A run's block is charged whatever a query decodes** (`held_line`): the
  replay streams only a `COPY` block's rows, a run's units being held by its
  scanner regardless, where the plan had charged a run read for no field
  nothing while its replay drew for each held unit.
- **`8.6`'s profile reads the `Written` that ships**, as the 2026-11-25
  history entry settled; its third cut (`8.6.3`) stops a metadata-level pass
  writing the row. The row's mapping, faulted afresh each unit, is the
  candidate the figure names for a run's slower read, and that profile is
  what would attribute it.

## Negative results

- **A `Vec` reserved at twice the tuple was not taken**: it would end the
  doubling but not what mimalloc keeps of it under the purge delay (D165),
  which a mapping never reaches.
- **A query's term is not the unit at its factor plus twice the unit**,
  four units for `text` where `held_charge` charges five: a nested column's
  builders are reserved off its field as the row holds it, escaped, up to
  twice the unit (D154, D187), so a floor of four admits a `text[]` query
  committing past its charge. Charging the factor on the unit for a query
  reading no walked column, and on the row otherwise, would give a query's
  factor a second term to save one unit on one input's shape.
