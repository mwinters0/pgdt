# P8.15.5 — The climb's step down and its carry: notes

Slice 8.15.5 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 15,
after [`8.15.2`](roadmap-P8.15.2-climb-notes.md), whose step narrower and
carry it replaces ([2026-11-30](../status/history/2026-11-30.md), "Decisions
reviewed: the climb's narrower step and its carry"). The decision is D201.

## What landed

- **`Kept`** (`interior/width.rs`): what a climb keeps and a pass carries, a
  width and the width it was set against — the width kept before it, so half
  it after a step past the margin and a quarter after a pass-through, the
  ceiling clamping the doubling included. `Climb::entered` takes one, and
  its step narrower is that width, read only where the block kept no wider
  step and kept at no loss, as before.
- **A width beating nothing narrower is set against half it**
  (`Kept::unset`): the pass's first block of each shape at one, a width the
  step narrower kept, and a carried width a lower ceiling clamps, unless what
  it carried was set against less.
- **`Width` carries a `Kept` a shape** (`Shape::carry`), a `COPY` block's
  apart from a run's, under a mutex where it held one atomic width.

## What `8.15.4` inherits

- **Each shape climbs from one once a pass**: a pass's first run is entered
  at one however wide its `COPY` blocks settled, so a dump of both shapes
  pays two climbs where `8.15.2` paid one. Unpriced; `8.20` reads it.
- **Nothing outside a test states a ceiling yet**, as `8.15.2` left it.

## Negative results

- **The half step down is absorbing after a pass-through**: on 1:100,
  2:118, 4:140 under a ceiling of four, a step down to two read a quarter
  fast keeps two, and the step back up to four is under the margin with no
  wider step to pass through to, so two stands for the pass
  (`two_steps_under_the_margin_keep_their_width_through_a_noisy_step_down`
  holds both sides). Set against one, four keeps through the same noise.
- **`tests/climb.rs`'s mixed dump discriminates**: with both shapes on one
  carry, the second `COPY` block opens at the first run's width.
- **No figure is re-taken and no `--count-pair` taken**: no front end
  reaches a probed pass.
