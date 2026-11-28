# P8.16 — The four-worker ceiling attributed: notes

Slice 8.16 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 16. The
instrument has landed; the count has not been read. A reading is taken from a
commit, never from a tree carrying its own apparatus, so the round that
reads it runs `cd scripts && uv run measure.py --slot-recipe` on the commit
carrying this, keeps every report and log the recipe writes under `runs/`,
and stops there with the entry the row names under "Decisions worth another
look".

## What the instrument is

- **A count in `BufferPool::obtain`, per kind of pool**
  (`crates/pgdt-core/src/instrument/slots.rs`, `crates/pgdt-io/src/source/pool.rs`):
  each acquisition granted no wait, each charged a slot, each that found every
  slot charged and how long it waited, the most waiting and the most charged
  at once, the most slots seated, and the span from the first charge to the
  last. A block-decoding source's block pool counts apart from every chunk
  pool (`BufferPool::of_blocks`). Only an `introspect` build reads a clock or
  keeps a count.
- **The report's `slots_<pool>_*` lines** (`crates/pgdt/src/introspect.rs`),
  absent for a pool that handed out nothing.
- **`measure.py --slot-recipe`** (`scripts/measurement/recipes/slots.py`):
  the harness's instrument build, then `parallel-scan-throughput`'s rows run
  on it warm, in the figure's container, three runs a count — the `INSERT`
  shape's `parse` along the whole axis, the plain `COPY` `parse` and provider
  legs at four and eight — each writing its report and keeping its stderr,
  whose `scan arrangement` line says how many readers the run had.
  `test_slots.py` holds every run to the row `_script` times.

## How the count is read

`waited_ns / span_ns` is how many acquisitions stood waiting on average while
the pool was charged. `KD202` predicts, at eight readers and above, a mean near
the readers past the slots (`readers − slots_chunk_slots_peak`); a mean well
under it is a ceiling the pool does not account for, leaving the window
barrier (`8.7.6`'s notes). At two the pool seats every reader, so a wait there
is a reader holding more than one slot, which `slots_chunk_charged_peak`
says. The recipe's docstring states the same before any run.

## Negative results

- **A wait is the pool's, not a reader's.** A plain source takes its slot on
  a blocking-pool thread no reader owns (`LocalFileSource::read_range`), so
  the row's "each reader's waits" is read as the pool's count over the readers
  the run reported.
- **The provider legs' half is answered by the code**: only a mapping pass
  grants the wait (`interior::granting_wait`), so a provider scan's
  acquisitions are all uncharged and never wait; the count is the check of
  that, and a charged acquisition there is a path this account has not named.
- **No run of the instrument was made** in this round, a hand probe included:
  the pool's own tests and the report's line test are its whole evidence so far.
