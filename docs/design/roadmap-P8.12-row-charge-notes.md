# P8.12 — A held tuple's row charged beside it: notes

Slice 8.12 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md). **The
mechanism landed and its evidence has not been taken**: a figure is taken from
a commit, never from the tree that changes what it measures
([`measurements.md`](measurements.md), "A figure may be published outside the
sweep"). The decision is `decisions.md`'s D187.

## What the next round takes

- **The re-take**: `cd scripts && uv run measure.py --figure
  long-line-resident`, from the commit carrying this slice, detached per
  `CLAUDE.md`'s protocol and `.claude/skills/gosub/handoff.md` — hours, as
  `runs/long-line-resident-20261125-0207/HANDOFF.md` expected M318's, the
  inputs kept by stamp. The whole figure moves, its
  declared paths (the scanner, the carry, the replay's plan) having changed,
  and its allowance is unchanged: `long_line_allowance`'s `insert` charge
  grew, and `text[]`'s at the bound stays the widest.
- **What it is read against**: `run_long_line_resident`'s docstring, "Over
  `insert` the question is whether the charge bounds what a run's read
  holds", rewritten in this slice before any reading. A one-worker parse
  should hold about one and 65/64 units, flat along the ladder, nothing
  outgrown at `pgdt`'s purge delay, where `dff6dace`'s held the row's
  doubling and its outgrown blocks besides — and a one-partition query that
  and its batch's copy, under its charge of five units. Its `insert` account in `measurements.md`,
  "What a held line holds resident", is then rewritten from the reading, and
  8.12 ticked.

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
  writing the row.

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
