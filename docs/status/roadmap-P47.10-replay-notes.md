# P47.10 — a replay's sub-stream on its kept thread: notes

What the reader rows after it, `47.13` and `47.14`, and the gate inherit from a
query's replay moved onto a thread of its own
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The fix"; [`../design/decisions.md`](../design/decisions.md), "D281").

## What landed

**`replay` holds a `ReaderThread` for the sub-stream** (`pgdt-query`'s
`stream/replay.rs`), and what its scan holds — the plan, the row split, the
dynamic filter, the block it reads rows of and the segment it is reading — is
one `Replaying`, carried to the thread with each job and back, as `forward.rs`'s
`Serial` is. A chunk is a read job (`ChunkedScanner::read_on`), the draw
awaited on the runtime (`draw_on`), then scan jobs (`Replaying::scan`), each
to the next batch it emits: the batch is flushed on the thread, published and
yielded on the runtime (`Emits::publish`), which then draws again what the
batch's rows still hold (`hold_again`) and hands the next job where the last
stopped (`Pending`). The segment's own steps between chunks — the dynamic
filter's read at each chunk, the park and its views re-owned, the segment's
entry and its last batch's bookkeeping — run on the runtime between jobs, the
last batch's flush a job of its own.

**A batch cut before a row resumes inside that row's event**: a long nested
value's row (`RowBatcher::cuts_before`) is pushed only after the batch before
it is emitted and its line drawn again (D159), so the job after the yield
pushes it, the row's bytes taken again from the span it was scanned out of, or
a run's tuple's from the scanner, which still holds it.

**A job validates UTF-8 from the first row it decodes**, not from its span's
start: a job taken up past a batch would otherwise validate again what the job
before it did, once a batch. `RawRow`'s two arms answer alike (D27), so only
which rows take the bulk path moves.

**A stream polled by hand is pending while a job runs**, which says nothing
of the ledger: `pgdt-query`'s `tests/ledger.rs` read every `Pending` as a
draw, a park or the source waiting, and now polls through `settled_poll`,
which polls again whenever a job answers, every job waited out by
`pgdt_io::internal::jobs_in_flight`, a `test-support` count of the jobs any
kept thread has not yet answered, and polls outside tokio's cooperative
budget: a test polling by hand never yields to restore it, and spent, it
answers each job pending and defers the wake, a hang under load.

## What the rows after it inherit

- **Every reader `read_on`, `draw_on`, `feed` and `events` serve now holds a
  thread**: the preamble scan, a back-fill's re-read (`47.13`), the eager
  fixture pass and the in-memory tests still read through
  `next_chunk_folding`, `read_drawn` and `draw_absorbing`, which `47.14`
  deletes.
- **A segment's first-row search and an `INSERT` run's checkpoint head read on
  the runtime** (`first_row_start`, `read_exactly`), through the source's
  async read: once a segment each, and no chunk's events are scanned out of
  either. A test watching the source's synchronous reads sees neither.
- **A test polling a back-fill or the preamble scan by hand** meets the same
  `Pending` once `47.13` or `47.14` gives it a thread, and waits it out the
  same way.
- **`replay.rs` stands three code lines past its soft limit** (`file_limits.py`):
  the scan job and the block state it reads (`Active`, `activate`) are the
  cut a seams round would weigh, the stream's loop staying where it is; no
  module graph was projected for it.
- **The test's observation is `ReplayPlan::scanned_on`**, a `cfg(test)` field
  each scan job records its thread into: the replay has no hook a caller
  supplies that runs per row, as the mapping pass's census does.

## Negative results

- **A job a batch is the shape's cost**: a sub-stream whose batches are short
  hands off to its thread once a batch beside once a chunk. Nothing was timed;
  the gate's replay figures price it with the rows before it.

## Proof

**The test**: `a_replay_reads_and_scans_every_chunk_on_one_thread`
(`stream/replay/tests.rs`) replays a `COPY` block and an `INSERT` run, each
read in 8-byte chunks and cut into batches of seven rows, under a
`current_thread` runtime and a multi-thread one, with eight of the runtime's
blocking threads idle, and holds every synchronous read and every scan job to
one thread, none the stream was polled on; a source declining the read is
scanned on one thread all the same. With the scan job run where the stream is
polled instead, it fails, scanned where polled.

**The placement run**, `runs/p47.10-placement/`: `run.sh` there runs
`--placement-recipe`'s reading-5 lines for warm `control`, and the same over
warm `insert_run`, each over a data-level cache built beside it, under `pgdt
query` and `sql`, stating no count, two reps each, on the tree's `introspect`
build made in the image (`build-introspect.log`), before the hand-polling
tests' seam, which `test-support` alone compiles; `joined.txt` is the
joiner's, `one_thread.txt` is `one_thread.py`'s, whose falsifier was written
before any log existed. An attribution, never a figure.

- **Not refuted**: every `replay` chunk read off the plain file was written
  and scanned by one thread, under either runtime, a `COPY` block's and an
  `INSERT` run's.
- **Under `sql` a larger minority still reads `crossed` or `moved`**, most
  over `control`: one thread, in another domain by its scan than by its
  read's end, among DataFusion's busy workers (`47.7`'s notes; not read).
  `pgdt query`'s barely does.

The instrument build is deletable: `release.py build --features introspect`
in the image remakes it from the tree, as the recipe's first step says.
