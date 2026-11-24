# P8.4.1 — A run's checkpoints: notes

Slice 8.4.1 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "The row
unit, and the positions the map records", rewritten to the fixed spacing at
every level, which `8.4.5` replaces with the gatherer's windows
([history](../status/history/2026-11-24.md), "Decisions reviewed: a run's
checkpoints on the group windows, `8.4.5` earned"). A cache-format bump (`CACHE_FORMAT_VERSION`
100): a run's record keeps its checkpoints (D181).

## What the next slices inherit

- **`BlockRecord::checkpoints`**, a `Vec<RunCheckpoint>` in file order, empty
  for a `COPY` block: each tuple's `(`, the LFs from the run's data to it,
  its row index, its place in its statement, and its statement's start and
  head, all block-relative. The scanner places them (`Run::next_tuple`) and
  states them on `RunEnd::checkpoints`; `Builder::on_run_end` keeps them, so
  every pass building spans through it records the same.
- **`Scanner::resume_in_run(block, checkpoint, declared, head)`** is the
  resume `8.4.4`'s back-fill need not use and `8.5`'s replay will: the caller
  reads `head` — `statement..statement + head` from the run's data — states
  what the table declares as a pass's `open_run` does, and drives the scanner
  through a `ChunkedScanner` bounded by the run's `end_offset`, which it reads
  to as a resumed `COPY` reader reads to its block's. The first event is the
  checkpoint's `RunTuple`, at its row index; no `RunStart` is handed out.
- **The spacing is `RUN_CHECKPOINT_SPACING`**, a `ReadOptions` field only a
  test moves (`internal::with_checkpoint_spacing`), like the line bound. It
  drifts from the last checkpoint, so it misses group starts; `8.4.5` places
  them on the gatherer's windows instead
  ([history](../status/history/2026-11-24.md), "Decisions reviewed: a run's
  checkpoints on the group windows, `8.4.5` earned").
- **A resumed run founds its columns at its first tuple, then orders them as
  the block lists them** (`RunColumns::ordered`), so a hand-written run whose
  later statement names its columns in another order is laid out in the
  run's. With no DDL its positions are founded at that tuple, which agrees
  with the run's first wherever the run has no unread statement — the only
  run a read resumes in.
- **A resumed run's findings are its own from the checkpoint**: its
  `RunEnd::unread` and `vertical_tab` see none of what came before. The map's
  record is what a read refuses by.

## Negative results

- **A tuple on its statement's first line is a checkpoint like any other**:
  under `--inserts` its head and its `(` share a line, and the resume still
  reads the head apart and the `(` on, two reads of one line, rather than a
  special case starting at the statement.
- **`DEFAULT VALUES` places none**: its tuple is in its head, and a run of
  them is a zero-column table's, whose reads cost nothing to cut.
- **A resume's `continues` cannot take the shortcut on an empty prefix**: a
  head opening past a `;` holds no `INSERT INTO` at its first byte, and an
  empty prefix matched every line opening with a space; the check is now
  guarded, the name parsed instead.
