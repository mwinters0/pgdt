# P47.13 — a back-fill's re-read on its kept thread: notes

What the reader row after it, `47.14`, and the gate inherit from a back-fill's
serial re-read moved onto a thread of its own
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The fix"; [`../design/decisions.md`](../design/decisions.md), "D281").

## What landed

**`record_rows` holds a `ReaderThread` for a `COPY` block's serial re-read**
(`pgdt-mapping`'s `backfill.rs`), the one a back-fill and a query's census take
where the interior split declines, and what its scan holds — the scanner, the
block's recorder and whether it streams — is one `Rows`, carried to the thread
with each job and back. A chunk is a read job (`ChunkedScanner::read_on`), the
draw awaited on the runtime (`draw_on`), then one scan job: the loop awaits
nowhere mid-chunk, so no scan is cut. The recorder goes in by value and comes
back with the `CopyEnd`.

**`reread_run` does the same for every `INSERT` run's re-read**
(`backfill/run.rs`), its state one `Rereading`: the scanner, the run as the
map records it (cloned once a run, so the job checks `reads_as_recorded`
itself), its `OpenRun`, what opens its block, what its table declares and the
size it gathers at. A run's start, its tuples, its statement ends and its end,
the recorder finished and the checkpoints placed, all run in the scan job;
`moved` is answered on the runtime from the job's `Scanned::Moved`.

**What opens a run's block on its thread is owned**: `Opener::rereads`
(`open.rs`) holds the plan and the gathering's request and account, as
`Opener::maps` holds a pass's, both through `HeldGathering`; `within` binds it
to the metadata and database. So **the back-fill's entry points take the
metadata as `Option<&Arc<DumpMetadata>>`** — `reread_rows`, `backfill_one`,
`pgdt-fixtures`' `backfill_block`, `Rereads` and `pgdt-query`'s census — every
caller already holding the map's `Arc`; a deep copy a run was the other way.
What the run's table declares (`open_run`) is read on the runtime before the
first job, off the block's header, which its start is refused unless it names.

## What the row after it inherits

- **`next_chunk_folding`, `read_drawn` and `draw_absorbing` now serve the
  preamble scan (`scan`), the eager fixture pass and the in-memory tests
  alone**: `47.14` moves the first two and deletes them.
- **A back-fill's thread is one a block**: each re-read is one reader, so each
  starts and retires its own, as each replay sub-stream does.
- **A strict parse over a complete cache scans neither the preamble nor
  forward**: its logs hold no `serial` chunk, so `47.14`'s placement run needs
  a parse that maps.

## Negative results

- **Nothing was timed.** `backfill-reread` (`47.15`) is the figure that will
  price the two jobs a chunk against the one task before.

## Proof

**The test**: `a_back_fill_reads_and_scans_every_chunk_on_one_thread`
(`backfill/tests.rs`) re-reads a `COPY` block serially and an `INSERT` run, each
in 8-byte chunks, with eight of the runtime's blocking threads idle, each
recorder censusing a column into a recorder of the threads it is asked on, and
holds every synchronous read and every tested field of each reader to one
thread, not the runtime's; a source declining the read is scanned on one
thread all the same. With either scan job run on the runtime instead, it
fails, scanned on the runtime's thread.

**The placement run**, `runs/p47.13-placement/`: `run.sh` there runs a strict
parse over a copy of a cache an untimed default parse built, warm `control`
and `insert_run`, at `--jobs 1` and unstated, two reps each, on the tree's
`introspect` build made in the image (`build-introspect.log`), before a
comment's rewording; `joined.txt` is the joiner's, `one_thread.txt` is
`one_thread.py`'s, whose falsifier was written before any log existed. An
attribution, never a figure.

- **Not refuted**: every `backfill` chunk read off the plain file was written
  and scanned by one thread: the `COPY` block's serial check at one job, and
  the `INSERT` run's at both counts.
- **Unstated, `control`'s check is the split's**, `47.7`'s windowed `rows`
  chunks, so its logs hold no back-fill chunk, as the row expected.
- **A few dozen a pass read `moved` or `crossed`**: one thread, in another
  domain by its scan than by its read's end (`47.7`'s notes; not read).

The instrument build is deletable: `release.py build --features introspect`
in the image remakes it from the tree, as the recipe's first step says.
