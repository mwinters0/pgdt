# P8.4.4 — The back-fill takes a run: notes

Slice 8.4.4 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "The row
unit, and the positions the map records". A cache-format bump
(`CACHE_FORMAT_VERSION` 106): a back-filled cache now holds what a run's
re-read recorded, which a back-fill of the build before left as its first pass
recorded it. The fixtures' persisted indexes did not move: they are a forward
pass's. The mechanism is D184.

## What the next slices inherit

- **`backfill::run::reread_run`** is the run's arm of `reread_rows`, which
  both `backfill_statistics` and `backfill_one` reach. It resumes the scanner
  at the run's `data_offset` under its tag and its address's line, and reads
  to the source's end. A gathering read calls `gather_run` with its plan's
  size. Rows go through `OpenRun` under `Policy::Rereads`, so a refused
  field fails at its statement's end, and a run keeping nothing checks its
  rows and keeps only what it went past, as in the forward pass. A run of no
  statement is recorded without reading anything. A run is never offered to
  the interior.
- **`BlockRecordExt::merge` keeps every checkpoint either read placed**, a
  union by row, and merges ignored refusals on a read that neither gathered
  nor declined: a short run's. `COPY` blocks hold no checkpoints and, in that
  case, no ignored refusals, so nothing changes for them.
- **Runs are walked beside blocks** wherever the back-fill or the account
  reads the map: the `loaded` set and `refuse_recorded` in `whole_file.rs`,
  the density and decline reports, and `DumpIndex::statistics_heap_bytes`,
  which every caller that bills loaded statistics reads. `copy_block`'s
  filter still holds runs out of `blocks`, `blocks_with_database`, `tables`
  and the rest. That is `8.5`'s, as is the calendar check in
  `pgdt-dump`'s `cache/file.rs`, which reads `blocks` for a census.
- **`crates/pgdt/tests/determinism.rs` compares every fixture again**; the
  `holds_a_run` carve-out is gone.
- **The re-read founds a run's columns over the whole file's DDL**, which the
  back-fill resolves blocks against. Where that differs from the DDL the
  forward pass held at the run's start, the founded columns differ and the
  run is refused as moved. No fixture does this.

## Negative results

- **Reading to the recorded end cannot see a run that grew**: a later tuple
  appended to the run's last statement reads as the old run cut at its end.
  The scanner closes that statement as the file's end closes one (D172), and
  its count and longest hold can still match. So the read goes on to the
  source's end, where the run ends at the first line not continuing it;
  `a_run_that_moved_is_refused` caught it.
- **A run keeping nothing is re-read on every back-fill** whose request
  tracks its table, and announced as lacking each time. It is also re-checked
  by every strict parse, including the one that just mapped it. Its record
  says nothing about having been read (`KD193`).
