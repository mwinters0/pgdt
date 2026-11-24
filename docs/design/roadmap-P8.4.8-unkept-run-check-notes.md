# P8.4.8 — A run keeping nothing checks every row it wrote: notes

Slice 8.4.8 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "A refused
field in a run", earned by `8.4.3`'s split
([history](../status/history/2026-11-24.md), "`8.4.3` split, `8.4.7` and
`8.4.8` earned"). A cache-format bump (`CACHE_FORMAT_VERSION` 105): a run
a read could contradict now records the fields an ignoring parse went past.
The mechanism is D182.

## What the next slices inherit

- **`OpenRun` no longer stops at our shortfall.** An unwritten tuple is
  skipped and marks the run short; every written row after it is recorded as
  before. A statement whose end says `read: false` marks it short and is
  forgotten (`Recorder::forget_statement`, `RowObserver::forget_statement`):
  the refusal its rows met and each field they went past are dropped, and the
  rows after it are checked as before. So the shortfall's whole statement goes
  unchecked, its written tuples included, as D183's "a statement our
  shortfall raises nothing" says. A tuple left unwritten by a `\v` is one too,
  so the `\v` statement is forgotten and the statements around it are checked.
- **A run's observer is told it reads statements** before its first row
  (`Recorder::with_statements`, `RowObserver::reads_statements`). It then
  holds a refusal until its statement's end and does not free what it
  gathered (`Reader::refuse`). It also keeps each field it went past apart
  (`Reader::statement`) until the `;`, which folds them into the block's.
  A column's first is still the earliest the run kept. A `COPY` block's
  observer is never told this, so it reads as it did before.
- **A short run closes through `Recorder::finish_unkept`.** It keeps only
  `ignored_refusals`. `BlockObserver::discard` drops the observer, which
  releases its charge rather than crediting `Term::Retained`. It never
  reaches `finish`'s groups-hold-every-row assertion, which a short run's
  observer would fail because its unwritten tuples were never handed over.
- **Nothing reads a short run's `ignored_refusals` yet**: as for every run,
  `whole_file::refuse_recorded` walks `DumpIndex::blocks`, which holds no
  run (`8.4.4`, `8.5`).

## Negative results

- **The gatherer cannot be freed at a run's refusal.** Under `Default`, a
  column's gathering is what detects a value its type's `*_in` refuses, and
  a freed gatherer detects nothing. So a refusal in a forgotten statement
  would leave the rows after it unchecked. `run_rows.rs`'s `within` case
  fails if `refuse` frees here.
- **A short run gathers statistics it then drops.** Under `Default`, the
  gathering after the shortfall *is* the check, so it cannot be skipped.
  The account bills it while it runs, and it may decline, as any block's
  gathering may.
