# P58 inbox — facts filed for its grilling

Evidence found in earlier phases that P58 (the shape read against what it costs) will need.
**This is a queue, not a document**: when P58 is grilled, walk every entry, fold
it into the spec or discard it as stale, and delete this file. See
`docs/process.md`, "Inboxes: facts filed by destination".

Each entry says what the fact is, why *this* phase cares, and where it came
from — go re-check the origin rather than trusting an entry that has aged.

---

## P56's wrap accepted three groups of slower cells

**Fact.** Against the commit before P56, `4a9aa2d5`, the tree at `d712d814` reads slower by 5% or more in three groups
(`runs/p56-wrap-sitting-20261222-1939/READING.md`, each cell's reading; the readings `runs/measure-20261222T200032/`),
each accepted by the maintainer and none attributed:

- **A long `bytea` line's parse, at every length**, a constant share of the length under a diff touching no decoder,
  code placement in the shipped build ranked first by that shape and named by nothing; every other type over the same
  lengths is level or faster, and the DataFusion CLI's `long_int8array_*` query slower. `measure.py --count-pair
  4a9aa2d5..d712d814` over a `long_bytea` strict parse says whether it is instructions.
- **Warm runs over many blocks**, in `per-block-quadratic`, `peak-rss`, `rss-attribution` and `map-only`. The phase
  moved `block_source`, the mapping pass and the replay, so a cost per block is a candidate the code could name.
- **Two scattered cells**: `purge-delay`'s DataFusion CLI query at 24 jobs, of wide spread, and `zstd-resident`'s lz4
  parcel path at 24 readers.

**Why P58 cares.** They are the first cells it attributes. The first two each name the instrument or the code that
would settle them, and a later phase of the arc reads its figures against the same commit, so each of its sittings
reads these cells again.

**Origin.** P56's wrap sitting, 2026-12-23 (`runs/p56-wrap-sitting-20261222-1939/READING.md`). *Contingent on* no
later phase of the arc reading a group level against `4a9aa2d5`.
