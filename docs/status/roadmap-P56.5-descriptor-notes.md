# P56.5 — The hand-over reads through the pass's descriptor: notes

What the wrap inherits. The spec is [`../design/roadmap-P56-one-owner.md`](../design/roadmap-P56-one-owner.md),
"Settled"; `KD250` is struck.

## What is there to build on

- **A local file's first pass and its indexed source read one descriptor**: `CompressedFileSource::with_index_in`
  takes the pass's `Arc<DumpFile>` where it took a path, and `with_index` opens one for it. A file renamed over
  during the pass is read to the end, and behind it, as the file the pass opened, and the length and time the pass
  answers the watch are that file's (`first_pass/tests.rs`, `a_file_renamed_over_during_its_pass_is_read_as_opened`,
  which fails on the path's reopening). The manual's "a dump replaced by rename … goes on reading the file it opened"
  (`dump-inspection.md`) now holds of a first pass too, unedited.
- **The indexed source still `fstat`s for its length as it is built**, now on the shared descriptor: a file changed in
  place during the pass is refused there as an index not matching it, as before, and the watch is asked before that
  failure is reported (D21).
- **A fetched pass is untouched**: its indexed source already read through the pass's transport.

## Negative results

- **No bill or pool moved** (`crates/pgdt-query/tests/bills.rs`, unchanged): the hand-over shares the file, never a
  pool.
