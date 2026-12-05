# P47.8 — the `INSERT` run piece on its kept thread: notes

What the reader rows after it, `47.9` and `47.10`, and the gate inherit from the
second reader moved onto a thread of its own
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The fix"; [`../design/decisions.md`](../design/decisions.md), "D281").

## What landed

**`ChunkedRunPiece::read_chunk_on`** (`pgdt-dump`'s `scan/chunked/piece.rs`):
the piece goes to its `ReaderThread` with one job — the read, the line held to
the bound, and what the draw will charge (`ChunkCarry::absorbing`) — and comes
back with the chunk; the draw (`draw_absorbed`) is awaited on the runtime.
`record_piece` (`pgdt-mapping`'s `interior/run.rs`) then scans the chunk on the
same thread, and `read_asked` holds one thread for a piece's life, its
cut-line search's reads made on it too, so a guessed piece's first chunk, the
search's last read's rest, is written there.

**`ChunkedScanner`'s read is cut where a thread needs it**: `next_read` says
where the next chunk comes from (the last read's rest, an exact read or an
open one) and `took` holds what came back to the bound and says whether it
ends the scan. `read_drawn` is the two around a read on the runtime, as
before; `read_chunk_on` runs `took` on the thread. **`ReaderThread`** gains
the open read beside the exact one: `read_at_most` and `read_at_most_then`.

## What the rows after it inherit

- **`next_read` and `took` are the serial loop's cut too.** `47.9` reads the
  same `ChunkedScanner`, its fold beside it, so its read job is
  `read_chunk_on`'s with `fold` measured in the job, and a cold gzip's open
  read is `read_at_most_then`. Once it lands, `draw_absorbing`,
  `ChunkedRunPiece::read_chunk` and `ReaderThread::declined` serve the
  in-memory tests alone, which poll without a runtime.
- **A run's pieces the leader reads alone still scan on the runtime thread**,
  as the serial loop does (`read_alone`, D199): the first piece of each run,
  and every piece of a run whose statements keep no layout. Its events loop
  feeds the run's own recorder and its block opener, which borrows the pass's
  metadata, so no `'static` job can take it as written — the borrow the serial
  loop's `RunTuple` arm (`forward.rs`) makes too. `47.9` moves it onto the
  serial loop's kept thread ([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
  "Slices").
- **The cut-line search matches on the runtime thread** and a held entry's
  read-back restores there, both over bytes the piece's thread read: once per
  piece, as a give-up's restore is (`47.7`'s notes).
- **`scan/chunked.rs` stands at 98 functions of the hard limit's 100.** `47.9`
  adds its read job beside `read_chunk_on`'s, so the draw's cut `47.7`'s notes
  name is due by then.

## Proof

**The test**: `a_run_piece_reads_and_scans_every_chunk_on_one_thread`
(`interior/tests.rs`) records a run entered at its start into a census on one
column, with the runtime's blocking threads idle, and holds every synchronous
read and every field the census tests to one thread, not the runtime's; a
source declining the read is scanned on one thread all the same. On the tree
before this row its scan ran on four threads.

**The placement run**, `runs/p47.8-placement/`: `run.sh` there runs
`--placement-recipe`'s reading-1 lines for warm `insert_run`, at `--jobs 2`
and unstated, two reps each, on the tree's `introspect` build made in the
image (`build-introspect.log`); `joined.txt` is the joiner's, `one_thread.txt`
is `one_thread.py`'s, whose falsifier was written before any log existed. An
attribution, never a figure.

- **Not refuted**: every `run` chunk a probe window holds was written and
  scanned by one thread, at both counts.
- **As with the `COPY` piece, a minority of those still read `moved`, and a
  few `crossed`**, more unstated than at two: one thread, in another domain by
  its scan than by its read's end (`47.7`'s notes; not read).
- **The `run` chunks outside every window all cross**: the leader's pieces
  read alone, above, a handful a pass on this input. The `serial` chunks
  are `47.9`'s.

The instrument build is deletable: `release.py build --features introspect`
in the image remakes it from the tree, as the recipe's first step says.
