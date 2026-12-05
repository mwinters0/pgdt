# P47.7 — the `COPY` piece on its kept thread: notes

What the reader rows after it, `47.8` to `47.10`, and the gate inherit from the
first reader moved onto a thread of its own
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The fix"; [`../design/decisions.md`](../design/decisions.md), "D281").

## What landed

**`pgdt_io::internal::ReaderThread`** (`kept/reader.rs`): a reader's `Kept`
thread and its source's synchronous read, asked once as the reader starts. Its
`read_then` is the read job — the read and what the reader does with the bytes
before it next awaits, on the kept thread, or the read on the runtime and the
rest on the kept thread where the source declines. `read_range` is a plain read
again; `run` any other job.

**The draw is cut in two** (`pgdt-dump`'s `scan/chunked.rs`):
`ChunkCarry::absorbing` measures what absorbing a chunk will hold past it,
where that starts and a run's rows (`Absorbing`), reading the chunk and the
carry; `draw_absorbed` draws it on the runtime and reads again whatever a wait
dropped through the reader's `ReaderThread`. `draw_absorbing` is the two in
turn over `ReaderThread::declined`, every read on the runtime, so the run
piece and the serial loop draw as before. A park reads the chunk again and
nothing is measured again: the bytes read again are the ones measured.

**`scan_partition`** holds a `ReaderThread` for the piece's life: one job reads
a chunk, holds its line to the bound and measures the draw; the draw awaits on
the runtime; one job scans. The carry and the recorder move into each job and
back out with its answer.

## What the reader rows inherit

- **`ReaderThread` and `draw_absorbed` are the shape.** The run piece's read is
  inside `ChunkedRunPiece::read_chunk` beside its draw, so `47.8` moves that
  read and its measure into a `read_then` job and calls `draw_absorbed`; once
  every reader holds a thread, `draw_absorbing` and `ReaderThread::declined`
  have no caller left.
- **A give-up's restore copies on the runtime.** `carry.restore` runs where
  the draw does, between jobs, over bytes read on the kept thread: the rare
  path a ledger short of room takes, left so the draw stays one function.
- **`scan/chunked.rs` stands at 96 functions of the hard limit's 100**, past
  its soft limit as before. The draw (`Drawing`, `draw_absorbing`,
  `draw_absorbed`, `Absorbing`, `admitted`, `absorbing_charge`) is the cut a
  seams round would take; a row adding functions here past the hard limit is
  where it is due.

## Proof

**The test**: `a_piece_reads_and_scans_every_chunk_on_one_thread`
(`interior/tests.rs`) runs a piece over a block read in many chunks with the
runtime's blocking threads idle, and holds every synchronous read and every
field its census tests to one thread, not the runtime's; a source declining
the read is scanned on one thread all the same. It fails on the tree before
this row, the scan's thread rotating. `no_read_a_worker_makes_exceeds_the_chunk_size`
and `a_worker_holds_a_line_to_the_bound_exactly` run on both arms.

**The placement run**, `runs/p47.7-placement/`: `run.sh` there runs
`--placement-recipe`'s reading-1 lines for warm `control` and `control_xz`, at
`--jobs 2` and unstated, two reps each, on the tree's `introspect` build made
in the image (`build-introspect.log`); `joined.txt` is the joiner's,
`one_thread.txt` is `one_thread.py`'s, whose falsifier was written before any
log existed. An attribution, never a figure.

- **Not refuted**: every `rows` chunk read off the plain file was written and
  scanned by one thread, at both counts.
- **A minority of those chunks still read `crossed` or `moved`**, more of them
  unstated than at two: one thread, in another domain by its scan than by
  the end of its read. Most likely the scheduler moved it as it woke for the
  scan job, having waited on its channel across the draw; that is not read.
  Nothing here pins a thread (the spec's "Placement is structural"), and the
  gate prices what is left.
- **About half the `.xz` input's `rows` chunks name another thread's decode**,
  every such writer another piece's kept thread: a piece's read past its limit
  slicing the next piece's block, or its own first read slicing a block its
  neighbour's tail read decoded first, the block retained between them
  (`docs/design/decisions.md`, "D15"). The cut puts two pieces on one block's
  edge; no reader row changes that, and `one_thread.py` holds `decode` chunks
  to nothing for it.
- **The `serial` chunks still cross threads**, the serial loop's (`47.9`).

The instrument build is deletable: `release.py build --features introspect`
in the image remakes it from the tree, as the recipe's first step says.
