# P8.13 — A row's excess recorded and carved: notes

Slice 8.13 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), split on
pickup into this half and `8.13.2` (the 2026-11-25 history entry, "8.13
split: the record and the carve, then the draw"). The decision is
`decisions.md`'s D188.

## What the next slices inherit

- **The excess is measured off the row the scanner writes**
  (`Excess::of`, in `Closing::tuple`): the row's length less
  `RUN_ROW_FACTOR` times the tuple, its `(` to its `)`, folded the larger and
  the earliest of equals as `ScannedLine::fold` keeps a longest line. Every
  pass that maps a run writes every tuple's row, so the record costs no
  sizing. `8.13.2`'s sizing before the write answers the same number for a
  tuple it flags, which `a_run_s_end_states_its_largest_row_excess` holds
  the record to; a tuple whose row is not written records none.
- **`BlockRecord::row_excess`** sits beside `longest_line`, block-relative,
  `None` for a `COPY` block and for every run `pg_dump` writes; a back-fill's
  re-read finding another is reading other bytes (`reads_as_recorded`), and
  the merge keeps the map's.
- **`held_line` charges a block its line and its excess together**, the
  excess at the query's factor as a run's rows are read (D187), whether or
  not the line passes its chunk; the line named is the longest's, or the
  excess's tuple where the line fits its chunk. `8.13.2`'s live draw is what
  this carve is sized for: what a reader holds at the tuple's `)` and the
  excess.
- **A pass carves nothing for it**: a mapping pass has no record to carve
  from, so until `8.13.2` its ledger never meets a row's excess.

## Negative results

- **The larger of line and excess was not carved**, though the spec's
  sentence says so: where the excess's tuple is held past its chunk, its
  draw is that line's charge and the excess, which the larger is short of —
  one `X''` field held past its chunk, its unit `U`, needs `U` and its row of
  `4U` where the larger carves `3U`. Nor the exact carve, a frontier of holds
  and excesses per block (D188).
