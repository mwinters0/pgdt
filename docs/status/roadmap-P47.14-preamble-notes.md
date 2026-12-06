# P47.14 — the preamble scan on its kept thread, and the read on the runtime deleted: notes

What the gate and the rows after it inherit from the last reader moved onto a
thread of its own, and from `ChunkedScanner` losing its read on the runtime
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The fix"; [`../design/decisions.md`](../design/decisions.md), "D281").

## What landed

**`scan` holds a `ReaderThread`** (`pgdt-dump`'s `scan/chunked.rs`), and what
its scan holds — the scanner, the caller's state and what it hands each event
to — is one `EventScan`, carried to the thread with each job and back: a read
job (`ChunkedScanner::read_on`, drawing nothing), then one scan job, the loop
awaiting nowhere mid-chunk. A stop leaves its chunk in the job
(`ChunkEvents::run_out`), so the instrument hears its scan end on the thread.
Its chunks are tagged `preamble` (`Reader::Preamble`), no longer `serial`.

**`scan`'s caller hands it owned state**: `scan(source, options, state,
on_event)`, `on_event` taking `&mut S` and the event, both `Send + 'static`,
the state handed back beside `Scanned`. A borrowing callback cannot go to
another thread without `unsafe`, which the roots refuse (D27).
`scan_preamble`'s state is its builder and its stop.

**The eager fixture pass reads on a thread of its own** (`pgdt-fixtures`'
`eager.rs`), its builder, DDL and open block and run one `Eager` carried to
it, a read job and a scan job a chunk, as the back-fill's `COPY` re-read is.

**Gone**: `ChunkedScanner::next_chunk`, `next_chunk_folding` and `read_drawn`,
`draw_absorbing`, `ChunkedRunPiece::next_chunk` and `read_chunk`, and
`ReaderThread::declined`, whose last caller was a test whose source declines
the synchronous read anyway. A reader reads through `read_on` or
`read_chunk_on`, or not at all.

**The tests moved**: the drawing tests (`a_held_line_waits_…`,
`a_row_s_excess_…`, `a_run_s_reader_draws_…`, `a_reader_waiting_…`,
`a_parked_reader_…`) read through `read_on` and poll `draw_on` by hand, which
is where every wait, park and give-up happens, each source declining the
synchronous read so a re-read in the draw is answered at once; the run
piece's read through `read_chunk_on`, a synchronous test driving it on a
runtime of its thread's own (`on_runtime`). Two `pgdt-mapping` reference
reads that only wanted events feed the file in memory
(`ChunkedScanner::next_chunk_of`, now `test-support`), reading no source.

## What the gate inherits

- **No reader reads on the runtime**: the five reader rows' and this one's
  tests each pin one thread, and the deletion compiling is the proof that no
  production `ChunkedScanner` loop was left on the old path.
- **Two jobs a chunk where nothing awaits between read and scan** — the
  preamble scan, the eager pass, the back-fill's `COPY` re-read — where one
  job could do both; `backfill-reread` (`47.15`) prices the back-fill's, and
  the preamble is bounded at the first block, a chunk or two of a dump.
- **Reads off the ledger stay on the runtime**: the preamble's comment
  recount (`newlines_between`), `attach_text`, a segment's first-row search
  and a run's checkpoint head read no `ChunkedScanner` chunk.

## Negative results

- **Nothing was timed.** No figure times the preamble scan alone.

## Proof

**The test**: `the_preamble_scan_reads_and_scans_every_chunk_on_one_thread`
(`scan/chunked/tests.rs`) scans a preamble of sixty lines in 8-byte chunks to
its first block, with eight of the runtime's blocking threads idle, recording
the thread of every synchronous read and of every event handed to the caller,
and holds them to one thread, not the runtime's; a source declining the read is
scanned on one thread all the same.

**The placement run**, `runs/p47.14-placement/`: `run.sh` there runs a default
parse of warm `control` and `insert_run`, no cache, at `--jobs 1` and
unstated, two reps each, on the tree's `introspect` build made in the image
(`build-introspect.log`); `joined.txt` is the joiner's, `one_thread.txt` is
`one_thread.py`'s, whose falsifier was written before any log existed. An
attribution, never a figure.

- **Not refuted**: every `preamble` chunk read off the plain file was written
  and scanned by one thread, in every log.
- **A preamble is one chunk** on these inputs at the default chunk size, so a
  parse holds one such chunk; the test is where many are read.
- **One read `crossed` and one `moved`**: one thread, in another domain by its
  scan than by its read's end (`47.7`'s notes; not read).

The instrument build is deletable: `release.py build --features introspect`
in the image remakes it from the tree, as the recipe's first step says.
