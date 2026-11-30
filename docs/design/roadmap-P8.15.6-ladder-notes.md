# P8.15.6 — The climb's ladder: notes

Slice 8.15.6 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 15,
after [`8.15.5`](roadmap-P8.15.5-step-down-notes.md), whose carried pair it
replaces ([2026-11-30](../status/history/2026-11-30.md), "Decisions reviewed:
the climb's carry, a ladder a shape"). The decision is D201.

## What landed

- **`Ladder`** (`interior/width.rs`): what a climb keeps and a pass carries
  for one shape, every width kept, each on the rung it beat. Its foot, one,
  is implicit (`above_one`), so a ladder always holds a rung under any
  ceiling and `Width::fixed` stays `const`, as `interior/tests.rs`' static
  needs. `Kept` and `Kept::unset` are gone.
- **`Climb`** pushes a step wider it keeps, reads the rung under the width
  entered at as its step narrower, and pops to it where it is kept at no
  loss. `Climb::entered` drops the rungs above the ceiling and enters at the
  top that remains, so the ceiling is its step wider.
- **`Width`** carries a `Ladder` per shape, copied into the pass's slot
  after each window (`clone_from`, no allocation once the slot has room).

## What `8.15.4` inherits

- **A lower ceiling's dropped rungs do not come back**: a later block under
  a higher ceiling climbs again from the widest rung kept. A block's ceiling
  is one per pass in practice (`interior.rs`, `arrange`), so this is unpriced
  and probably never paid.
- **Nothing outside a test states a ceiling yet**, as `8.15.2` left it.

## Negative results

- **The new pass test discriminates**: under the pair `8.15.5` carried, the
  third block of `a_step_narrower_kept_stands_on_the_rung_it_beat` steps
  down to two, half four, rather than to one, the rung four beat.
- **No curve `parallel-scan-throughput` reads moves**: each column's kept
  widths are doublings beating their halves past the margin, or four on one
  by a pass-through, where the pair and the ladder name the same step down
  until a step narrower is kept. `tests/climb.rs` passes unchanged.
- **No figure is re-taken and no `--count-pair` taken**: no front end
  reaches a probed pass.
