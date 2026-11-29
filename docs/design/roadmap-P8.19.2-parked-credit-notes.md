# P8.19.2 — A parked sub-stream credited what it frees: notes

Slice 8.19.2 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 19's
last clause ([2026-11-29](../status/history/2026-11-29.md), "Decisions
reviewed: a parked sub-stream's credit"). Strikes `KD204`; D163 rewritten.

## What landed

- **The ledger measures a park's return** (`crates/pgdt-io/src/ledger.rs`,
  `ledger/park.rs`): `Holder::park` takes what its reader keeps, each parked
  `Reader` holds it until it resumes, and `Readers::returned` is what `Terms`
  schedules for the count parked less what they keep, each reader's keep
  taking no more off than the batch term it was lent (`Terms::batch`, the
  span `BatchSpan::derived` pays). `parked_enough` reads that return, and
  `rebalance` asks for the parks that cover the excess plus what the parked
  keep, so one more reader is asked where the return falls short, `Terms`
  the bound. Where nothing passes the room none is asked, whatever the
  parked keep.
  A newly parked reader rebalances as it parks, so the extra ask is made at
  once rather than at the next stand. `Ledger::returned` is public, which the
  tests read.
- **`Terms::of` takes the batch term apart** from the source's charge
  (`arrangement.rs`), so the clamp knows it; the falls are as before.
- **The replay says what its batch keeps** (`stream/replay.rs`):
  `RowBatcher::own_views` answers the bytes of every value past a view's
  inline twelve held by its re-owned text columns, each column's figure kept
  from its last re-owning until the batch flushes, so a second park counts a
  column it re-owned at the first. `Drawing::keeping` carries it to
  `draw_absorbing`'s park. Every mapping pass parks keeping nothing
  (`Drawing::parking`).

## What it does not do

- **A column holding no view is not measured**: a text column whose values
  were all escaped, or all owned since its last re-owning, keeps copies the
  span term covers and is not counted, since its builder exposes no data
  size apart from its views. What is counted is what re-owning copied, which
  is what the freed chunks held. A re-owned column's figure counts the
  escaped values it held beside its views too, so a park can be credited
  slightly less than it frees, never more.
- **`KD172`'s held read is not measured**: the read before the park, which
  `ChunkedScanner` still holds, still comes off no credit. Its trigger, the
  next slice touching the park, fired with this slice; the read is let go
  rather than credited, `M328`
  ([2026-11-29](../status/history/2026-11-29.md), "Decisions reviewed:
  `KD172`, the read a park holds").
- **`KD203`** stands apart, as decided: a plain pool's depth floor keeping a
  parked reader's chunk.

## Negative results

- **No `--count-pair`**: no per-row path moved. A limited ledger's
  `rebalance` sums the parked keeps only where something passes the room,
  and `own_views` runs only on a park.
