# P8.4 — A run's longest hold: notes

Slice 8.4 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "The row unit,
and the positions the map records", split: what landed is the longest hold;
checkpoints, the rows recorded, the refused field and the back-fill are
`8.4.1`–`8.4.4` ([history](../status/history/2026-11-23.md), "P8.4: split,
`8.4.1`–`8.4.4` earned"). A cache-format bump (`CACHE_FORMAT_VERSION` 99): a
run's record now keeps a `longest_line` (D140).

## What the next slices inherit

- **`RunEnd::longest_line`** is the run's longest hold as a `ScannedLine`,
  which `Builder::on_run_end` makes relative to the run's `data_offset` as
  `finish_block` does a `COPY` block's, so every pass building spans through
  the `Builder` — the forward pass, the preamble prepass, `pgdt-fixtures`'
  eager pass — records it. `None` for a run of no statement, which reads no
  line.
- **The measure is the carry's** (`Scanner::measure_hold`): at each line a
  run reads, from the first byte of the unit held before the line, or else the
  line's start, to the line's end — what I71's bound (`Scanner::hold`) and a
  read's draw (D158, D173) measure. A blank line between statements is
  measured once a statement follows it (`Run::blank_line`); one no statement
  follows lies past the run's end, outside its block.
- **`ScannedLine` moved to `scan/measure.rs`**, re-exported where it was, so
  `scan/run.rs` names it with no cycle through `scan`.
- **Nothing reads a run's `longest_line` yet**: runs are out of the block
  accessors, so `Table::line_charge` (D160), `TablePartitions::new`'s floor
  check (D161) and `info --detail` meet none. `8.5` lets runs into them.
- **A replay resumed at a checkpoint holds no more than the record says**: it
  starts at a tuple's `(`, short of the line head the forward read held, so
  the record bounds it from above.

## Negative results

- **The spec's literal measure, a tuple's `(` to the LF of the line ending
  it, under-states what a read holds** wherever the line opening the tuple
  begins before its `(`: by `INSERT INTO … VALUES ` under `--inserts` and
  `--column-inserts`, whose column list is a wide table's, and by the `\t`
  under `--rows-per-insert`. The carry holds that line whole until its LF, so
  a carve from the tuple alone would be short; the measure takes the line
  where it is longer, which "Decisions worth another look" puts to the
  maintainer.
