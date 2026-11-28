# P8.18 — A plain chunk pool seating its readers: notes

Slice 8.18 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 18. The
pool change has landed; the count that ticks the row has not been read. It is
read on the commit carrying this change, never on a tree carrying it
uncommitted: `cd scripts && uv run measure.py --slot-recipe`, run as printed,
every report and log kept in a directory of its own under `runs/` (by hand,
as `8.16`'s were, until `M326` lands). The row is done when no acquisition
waits at eight readers — every `INSERT` `parse` run at eight, its
`slots_chunk_waited` zero; `KD202` is struck in that round with every copy
that names it (the slot recipe's docstrings, `instrument/slots.rs`,
`introspect.rs`, `measure.py`'s recipe line).

## What landed

- **`Seats`** (`crates/pgdt-io/src/source/pool.rs`): the readers announced
  less those parked, and the depth a pool seating them takes, `POOL_DEPTH` or
  the readers still reading. `DecodeBudget` seats its block pool by it, as
  before, and `LocalFileSource` its chunk pool, announced by
  `hint_parallelism` and moved by `hint_parked` (`BufferPool::set_depth`,
  the budget standing). D4 and D162 are rewritten; a compressed source's
  chunk pool and a gzip first pass's keep `POOL_DEPTH`.
- **Tests** (`crates/pgdt-io/src/source/local/tests.rs`): the depth at the
  readers announced under the budget, a park's seat given back and its free
  chunk dropped, and eight readers holding a chunk each under a granted wait
  with a ninth waiting.

## What `8.17` and `8.15` inherit

- **A plain `parse` above four readers is no longer held to four slots**, so
  `8.17`'s cold counts and its re-take of the warm `INSERT` column past four
  read a pool that grows with the readers. `parallel-scan-throughput`'s
  renderer (`figures/parallel.py`, `_reader_note`) and `shapes.PARALLEL_JOBS`'
  comment now say so; the section published in `measurements.md` keeps its
  sitting's words until that re-take renders it again.
- **The replay seats its sub-streams too**: `hint_parallelism` is announced
  by every loop, so a provider scan over a plain file keeps a free list one
  chunk a sub-stream deep past four. It never waits (D5); what it keeps is
  bounded by the budget's slots, and `KD54`'s drop past the free list moves
  with the depth.
- **The bill is unchanged** (`KD25`): `PLAIN_PARTITION_CHUNKS` chunks a
  reader against the one now held, a park crediting nothing (`Terms`), left
  to `8.15`'s grilling.

## Negative results

- **No `--count-pair`**: no per-read code moved, and at one reader the depth
  is `POOL_DEPTH` as before, so the serial pass a count pair reads is the
  parent's.
- **A park racing an announcement can seat one reader stale**, the two counts
  read without a lock as `DecodeBudget`'s were: a stale depth costs a wait or
  a kept buffer, never a hang, every charged buffer coming back.
