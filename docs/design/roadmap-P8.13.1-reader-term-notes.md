# P8.13.1 — A line's rows carved: notes

Slice 8.13.1 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), split on
pickup into this half, the carve, and `8.13.3`, the draw (the 2026-11-26
history entry, "8.13.1 split: the carve, then the draw"). The decision is
`decisions.md`'s D190.

## What the next slices inherit

- **The term is `charged(factor, RUN_ROW_FACTOR × chunk)`**, the chunk the
  read's (`reader_charge` in `stream/replay/plan.rs`, `line_rows`): a query
  reads it as its line at its factor, as `held_charge` reads a held line's
  rows; a pass's `Drawing::held` would read it as `2 × chunk`. It is charged
  where the read holds a run's block (`held_blocks`, the one predicate
  `held_line` reads too), so a run pruned whole charges none.
- **A run's line charge is never less than the term** (`held_line`): a held
  line's charge passes it, and a line within its chunk is charged the term
  keyed at the excess's tuple where the run records one, else at the run's
  data. So `8.13.3`'s draw, `max(term, held charge) + excess`, is what the
  plan's floor check already holds (D161), and the refusal names where that
  draw would be keyed.
- **The arrangement carves the term for each reader but the line's**
  (`ArrangementRequest::reader_charge`, `Lines`, `Parallelism::fit`'s
  `reader`): off the ceiling the count is solved against, an uncarved
  estimate's cap, and the statistics' room; the cap and the budget never pay
  it. Zero leaves every arrangement as it was. A source recommending no
  per-reader cost has no count the ceiling bounds, so its readers' terms, as
  its line, are the ledger's to place by parking (D163).
- **Both front ends hand it**: `pgdt query` (`Carve`, `reader_bytes=` on
  `resolved the arrangement`) and the provider's `ScanBudget::draw`, which
  holds the line and the other readers' terms as the scan's `lines` for its
  life, so a later scan's account and plan note count them.
- **Nothing draws the term yet** (`KD197`). What `8.13.3` meets: a pass's
  reader learns a run only once the scanner has read its `INSERT INTO` line,
  so a run opening inside a chunk writes that chunk's rows before any absorb
  could draw for them, and the scanner state at the absorb is `Outside`
  (`Scanner::line_kind`); a `Holder` re-keyed each chunk releases and draws
  anew, which may wait behind earlier lines; a parked reader keeping the term
  gives back less than `Terms` says; and `draw_absorbing`'s `None` (release)
  becomes the term wherever the reader reads a run.

## Negative results

- **The term was not put in the per-worker budget** (`plus_per_worker`):
  the budget is what a source's pools may spend, so they would spend the rows'
  room on buffers.
- **It was not carved for every reader**: the line's reader holds its own
  term inside the line's charge, so `n` terms beside the line over-carve one.
