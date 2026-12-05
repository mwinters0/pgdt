# P47.9 — the serial loop on its kept thread: notes

What the reader row after it, `47.10`, and the gate inherit from the mapping
pass's serial loop moved onto a thread of its own
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The fix"; [`../design/decisions.md`](../design/decisions.md), "D281").

## What landed

**`map_forward` holds a `ReaderThread` for the pass** (`pgdt-mapping`'s
`forward.rs`), and what its scan holds — the scanner, the map's builder, the
open block's and run's recorders, the metadata last restated, and what opens a
block — is one `Serial`, carried to the thread with each job and back. A chunk
is a read job (`ChunkedScanner::read_on`: the read, held to the bound and
measured for the draw, a streamed row's fold beside it), the draw awaited on
the runtime (`draw_on`), then scan jobs (`Serial::scan`), each to the next
event the loop awaits on: a block's or a run's start, which the runtime opens
and offers, and a close, finished on the thread and spliced and saved on the
runtime. The job after takes the chunk's events up where the last left them.

**A chunk's events resume across jobs** (`pgdt-dump`'s `scan/chunked.rs`):
the carry keeps where its two passes stand (`PassState`), the scanner which
pass is open, the chunk's offset and line start, and the placement guard, so
`ChunkedScanner::events` hands out what `feed` began. The guard is heard as the
events run out, or dropped before its chunk goes.

**The pieces of a run the leader reads alone are jobs on that thread**
(`interior/run.rs`'s `read_alone`): `RunRegion` carries the serial loop's
`ReaderThread`, each chunk read by `read_chunk_on` and scanned in a job into
`Alone`, the run's recorder, its fold and what opens its block.

**A block opens on any thread**: `open.rs`'s `Opener` is `open` under
`Policy::Maps`, its pass's request and account owned, since a run's first
tuple opens its block inside a job that borrows nothing; `Opener::within` is
the run's opening against its metadata and database.

**The streamed row left `scan/chunked.rs`** for `scan/chunked/streamed.rs`
(`FieldFold`, `StreamedLine`), the file being due a cut before it passed the
hard function limit.

## What the row after it inherits

- **`read_on`, `draw_on`, `feed` and `events` are a replay's shape too.** A
  replay awaits mid-chunk to yield a batch or draw again, as the serial loop
  awaits to offer a block: its state moves into a `ReadsChunks` value, its
  scan into jobs ending at each yield.
- **A job ends at every block's start and close**, not only where the loop
  awaits: a close awaits only where a save is due or a target settles, and
  ending there always costs one job's hand-off a block, where a close whose
  thread depended on whether it saves would be two paths.
- **`next_chunk_folding`, `read_drawn` and `draw_absorbing` still read on the
  runtime**, for the readers no row moves: the preamble scan (`scan`), a
  back-fill's re-read, the eager fixture pass and the in-memory tests. A
  replay's is `47.10`'s.
- **`scan/chunked.rs` stands at 91 functions of the hard limit's 100** after
  the cut, past its soft limit as before.

## Negative results

- **The draw is not the cut `47.7`'s and `47.8`'s notes named**: in a module
  of its own it reads the carry (`give_up`, `restore`, `opened_table`) and
  the scanner's reads read it, a cycle `module_graph.py` refuses. The
  streamed row reads nothing of the carry.
- **Nothing was timed.** The gate prices the rows together.

## Proof

**The test**: `the_serial_loop_reads_and_scans_every_chunk_on_one_thread`
(`forward/tests.rs`) maps a `COPY` block and an `INSERT` run read in 8-byte
chunks at `--jobs 2`, every row held so the run is offered to the leader and
read alone throughout, with the runtime's blocking threads idle, and holds
every synchronous read and every field the census tests to one thread, not the
runtime's; a source declining the read is scanned on one thread all the same.
With the scan job run on the runtime instead, it fails, scanned on two.

**The placement run**, `runs/p47.9-placement/`: `run.sh` there runs warm
`control` and `insert_run`, and a cold gzip (`control_gz`, no cache, so a first
pass reads it), at `--jobs 2` and unstated, two reps each, on the tree's
`introspect` build made in the image (`build-introspect.log`), before the
streamed row's cut, which moves code and changes none; `joined.txt` is
the joiner's, `one_thread.txt` is `one_thread.py`'s, whose falsifier was
written before any log existed. An attribution, never a figure.

- **Not refuted**: every chunk the serial loop read off the plain file, and
  every one a cold gzip's frontier decoded for it, was written and scanned
  by one thread, at both counts; so was every `run` chunk outside a window,
  the pieces the leader reads alone, which crossed at `47.8`.
- **On a cold gzip the serial loop is every chunk of the pass**, the first
  pass reading with one reader to the end, so this is where the frontier
  shows on the loop's thread: a few `crossed` and a few dozen `moved` a pass,
  one thread in another domain by its scan than its decode's end (`47.7`'s
  notes; not read).
- **The preamble scan's chunk still crosses**, its read on a blocking thread
  and its scan on the runtime's, held to nothing by the falsifier; STATUS's
  "Decisions worth another look" holds whether it, and a back-fill's re-read,
  should move.
- **A plain file's serial loop reads one chunk a pass** at these counts, the
  rest of the one block the leader's.

The instrument build is deletable: `release.py build --features introspect`
in the image remakes it from the tree, as the recipe's first step says.
