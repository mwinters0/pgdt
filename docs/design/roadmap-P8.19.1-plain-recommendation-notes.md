# P8.19.1 — A plain source recommending what a reader costs: notes

Slice 8.19.1 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 19's
second half ([2026-11-29](../status/history/2026-11-29.md), "Decisions
reviewed: `8.19`'s split and the plain provider's count"). Strikes `KD25` and
`KD32`; files `KD203`.

## What landed

- **`LocalFileSource::default_worker_memory`**
  (`crates/pgdt-io/src/source/local.rs`): `per_worker` of the chunk a read
  loop announced, or `SCAN_CHUNK_DEFAULT_SIZE_BYTES` before one has, the
  fallback `DecodeBudget::charged_chunk_bytes` prices a compressed reader by.
  So `--memory` and a discovered limit carve a plain budget, a chunk a
  reader, and `Terms` credits a parked plain reader that chunk.
- **`BatchSpan`** (`crates/pgdt-io/src/parallelism.rs`), a floor and a
  ceiling, and **`ArrangementRequest::span`**: `Parallelism::fit` solves the
  count with each reader at the floor and lets the budget rise toward the
  ceiling at that count, inside the cap and what the margin's ceiling leaves
  beside the readers' terms, on every arm (`within_shared`, `estimated`, the
  carved `NoneFound`). `one_reader_leaves` takes the span off one reader's
  line. `Terms` credits a parked sub-stream its charge and the span
  `BatchSpan::derived` pays it. A zero span, a mapping pass's, moves nothing.
- **`BatchSpan::derived`** is `derived_source_span` moved into `pgdt-io`, so
  the carve's park credit and the plan's span read one rule; `plan_partitions`
  calls it.
- **`Table::span_charge`** (`crates/pgdt-query/src/dump.rs`, `span_term` in
  `stream/replay/partition.rs`): the read's blocks' advice asked under the
  source's one-reader recommendation, read chunk announced first, by the
  retained-unit rule `plan_partitions` now shares (`charged_span`). A
  compressed source on its block path states none.
- **Front ends**: `pgdt query` and `pgdt parse` announce the read chunk before
  carving (a plain reader's cost is the chunk; unannounced, `--chunk-size 16m`
  carved 1 MiB a reader); `pgdt query`'s replay and each provider scan hand
  `span_charge` to the carve (`Carve::span`, `ScanBudget::draw`). `Resolved`'s
  `asks` holds the span ceiling beside the source's charge.
- **Plan notes**: the budget clause says whether a larger allowance raises it
  (`PlanNote::budget_clause`), the caveat about a source recommending no cost
  kept for that case alone.
- **The record**: D84 rewritten; the manual's `--chunk-size`, `--jobs` and
  `--memory` paragraphs and `pgdt-sql.md`'s sample warning; the `--jobs` and
  `--memory` help; the P22 inbox's "plain-source inertness" entry deleted, its
  contingency (`KD32` standing) gone; the P22 sketch's `KD32`/`KD25` bullet.

## What `8.15` inherits

- **A plain `parse`'s ceiling is a carve now**: the CPU quota the budget
  affords at a chunk a reader. At the default chunk any allowance but one
  near the reserve affords every count the quota names; `--memory` moves it
  only at a large `--chunk-size` or a small allowance.
- **A serial plain `parse`'s budget is one chunk**, not `DEFAULT_MEMORY_BUDGET`,
  so its pool keeps one free buffer (two live across a read's swap) and
  `statistics_bytes=` grows by the difference. No figure was re-taken: no
  per-read code moved, and the read loop reuses one buffer either way.

## What it moves beyond `parse`

- **A plain replay seats its count at narrowed spans**: at `--memory 1g
  --jobs 32` the count is 32 at the floor and the budget the margin's ceiling,
  each batch narrowed to what it leaves (`a_replay_s_span_is_carved_at_its_floor_and_rises_toward_its_ceiling`).
  With room, each sub-stream is budgeted its chunk and the whole span.
- **`KD38` stands as written**: a plain join's first-planned scan can take
  `target_partitions` readers at full spans and the second one reader, where
  each drew at most `DEFAULT_MEMORY_BUDGET` before.
- **`span_charge` re-announces the source**: a one-reader hint between a live
  scan's plan and a second scan's, as `plan_partitions`' own announcement
  already was; a replay never waits on its pool, so a live scan reads on with
  fewer pooled buffers until the second plan's announcement.

## Negative results

- **A park credits more than a plain pool frees while fewer than
  `POOL_DEPTH` read** (`KD203`): the pool's depth floor keeps a parked
  reader's chunk on the free list. Filed, not fixed; the fix is a floor only
  the replay's retention states.
- **No `--count-pair`**: no per-row or per-read path moved; the carve runs
  once a pass.
