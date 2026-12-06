# P47.17 — the `INSERT` back-fill cell attributed: notes

What the round taking `47.17`'s readings inherits
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"Slices"). The cell, its four readings and the account so far are
[`history/2026-12-06.md`](history/2026-12-06.md), "`47.3`: the gate stops the
fix" and "Decisions reviewed: the gate stopping the fix".

## What landed

**`--count-pair` and `--count-span` count `backfill-reread`'s `--jobs 1` leg
over `insert_run`** as a row of their own (`measurement/count_pair.py`,
`BACKFILL_ROW`), the figure's script as it is: the builder, a default parse
writing the cache, uncounted ahead of each rep, then the strict parse under the
counter. That parse states the figure's allowance, past the register's 2g
limit, so the row runs in the figure's container (`count_pair_memory`) and
every other row in the register's, as before. `--callgrind-recipe` places a
rise the row resolves, each run stating the allowance its counted run carved
(`count_pair_allowance`): the shape's own here, the container's elsewhere.
`test_count_pair.py` and `recipes/test_callgrind.py` hold both to `_script`.

## What remains: the readings

Taken from a commit carrying the row, its tree clean:

```sh
cd scripts && uv run measure.py --count-span db7f54c0..HEAD
```

Fourteen rows, five reps a leg and two builds; the last pair over thirteen took
38.5 min (`runs/count-pair-p8.7.5-20261128/log`), so it is launched detached
and handed off (`.claude/skills/gosub/handoff.md`). It is an account over
P47's fix rows and the harness commits between, never one change's price
(D155).

**How it is read**, written before any count exists:

- **More work**: the back-fill row resolves a rise of the order the wall's
  excess bears out — 4–5% of the strict `INSERT` scan's work, the dated
  entry's estimate — and the non-strict `insert_run` rows do not rise alike.
  Then `--callgrind-recipe`'s back-fill block places it on the span's two legs,
  which `--count-span` leaves where the recipe reads them.
- **The same work slower**: the row unresolved, or resolved at a fraction of
  that. Then both builds' re-read is profiled; `--profile-recipe` carries no
  back-fill shape yet (`recipes/profile.py`, `profile_argv`), and the row
  gains one first, as an instrument.
- **Read every row**, not the back-fill one alone: a rise on the data-level
  `insert_run` row as large would put the cost in the scanner every pass
  shares, not in `reread_run`, and contradict the non-strict scan's walls,
  which were not slower.

## Negative results

- **Nothing was counted**: the instrument stops before its readings
  (`docs/design/measurements.md`, "A figure may be published outside the
  sweep").
