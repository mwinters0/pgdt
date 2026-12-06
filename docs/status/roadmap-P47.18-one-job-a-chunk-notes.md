# P47.18 — one job a chunk: notes

What `47.19`, `47.22` and `47.3` sat again inherit from a chunk's scan to its
end and the next chunk's read made one job in every reader
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"Slices"; [`../design/decisions.md`](../design/decisions.md), "D281", whose
body this row amends). Why the row exists is
[`history/2026-12-06.md`](history/2026-12-06.md), "Decisions reviewed: the
gate stopping the fix".

## What landed

**A job is handed its source's read** (`pgdt-io`'s `ReaderThread::run_reading`),
so the job a chunk's events run out in reads the next chunk before it answers.
**`ChunkedScanner::read_here`** makes that read — the kept rest of the last
read, or the source's — and does with it what `read_on` does where it was
read, the bound and the draw's measure (`took_read`, one body for both), and
holds it in the scanner (`next`), which the next `read_on` hands back with no
job of its own, its failure as it failed. A source declining its read reads
nothing there, and `read_on` reads it on the runtime as before.

Every reader calls it where its loop would read again:

- **the serial loop** (`forward.rs`), after a scan job answering `Stop::Out`
  short of the end; **a back-fill's** `record_rows` and `read_run`; **the
  preamble scan** (`scan`) and **the eager fixture pass**, neither drawing;
- **an `INSERT` run's piece**, worker or read alone by the leader
  (`ChunkedRunPiece::read_here`, from `record_piece` and `read_alone`), where
  it is not done;
- **a `COPY` piece** (`scan_partition`), which owns no `ChunkedScanner`: its
  scan job reads the next chunk itself, the bound and measure in `took_piece`,
  once the piece goes on;
- **a replay's sub-stream**, whose between-chunk work moved into the job
  (`Replaying::after_chunk`): the segment's end, the dynamic filter's
  `at_chunk` and the reader standing where it reads, its batch's views
  re-owned where it is asked to park (`before_read`), then the read. **Its
  `Holder` now lives in `Replaying`** and travels with the scan, so the job
  can stand before it reads; the runtime side reaches it as `state.holder`.

## What the next rows inherit

- **What still costs a job of its own**: a reader's first read, and each read
  after an await that ends no chunk — the serial loop past a region or run it
  handed to workers (`skip_to`), a run piece's held bytes read back and its
  first chunk (each piece is a reader), a draw's re-read after a wait. Under
  a source declining its read, each chunk is still two jobs (a measure and a
  scan).
- **`insert_held`**: a held unit's next line is the read's kept rest
  (`NextRead::Kept`), which now reads in the scan's job, so each line past the
  chunk term costs one job and one draw where it cost two jobs — the half
  `47.17`'s notes said this row could take. The draw between stays; `47.22`
  owns it.
- **The back-fill cell's excess is gone on this tree**, though not by its
  second job a chunk, at equal instructions, layout its candidate (`47.19`'s
  notes).
- **A replay dropped mid-job returns its draw when that job ends**, the
  holder being on the kept thread with the scan, where before it went with the
  stream's future at once: one chunk's scan later at most.
- **A cancel during a scan job finds the next chunk read already**: each loop
  still checks its token before the draw and the scan, so what an interrupted
  pass banks is unchanged, one read wasted at most.
- **No readahead** (D10): the read is made after the chunk before is let go,
  one read alive at a time, as `read_on` makes it.

## Negative results

- **Nothing was timed or placed.** The row's remedy is judged by `47.3` sat
  again (`chunk-size`'s 64 KiB warm cell), whose notes read the fix's build
  through `47.1`'s instrument; no read moved off its thread here, so the row
  names its tests as its proof and no `--placement-recipe` run.

## Proof

**`counting_jobs`** (`pgdt-io`'s `kept.rs`, `test-support`) counts the jobs a
future sends to kept threads from its own task, a task-local, so concurrent
tests do not mix. Each reader's `…_on_one_thread` test now holds its kept arm
to it, over its synchronous reads: one job a read and the first read's for a
`COPY` piece, a run piece worker's and read alone, and both back-fills, with a
declining source two a read (`interior/tests.rs`, `one_job_a_chunk`); the
preamble scan one a read and the first's; a replay one a scan job and its
segment's first read; and the serial loop, in
`the_serial_loop_reads_a_chunk_in_one_job` over a block alone, one a read, the
first's and one past each of the block's two awaits. With `read_here` a no-op
every one but the `COPY` piece's fails, and that one with its scan job's read
turned off, at two jobs a read.
