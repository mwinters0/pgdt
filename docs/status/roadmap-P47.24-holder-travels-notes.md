# P47.24 — each drawing reader's `Holder` travelling with its jobs: notes

What `47.22` inherits from each drawing reader's draws carried to its kept
thread with its scan, as a replay sub-stream's already were
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"Slices"; [`history/2026-12-07.md`](history/2026-12-07.md), "Grilling `47.22`:
a held unit's lines joined without a round each"). A restructure: nothing
draws anywhere it did not, and no test changed.

## What landed

**Each loop's `Holder` lives in what it carries to its thread**, and the draw
on the runtime between jobs borrows it from there:

- **the serial loop**: `Serial::holder` (`forward.rs`), released through it
  before a region or a run is offered, and kept to the end through the text
  and the save, as the local was;
- **a `COPY` piece**: `Piece` (`interior.rs`), its carry, its recorder and its
  holder, carried by its read job and its scan job alike;
- **a back-fill's re-reads**: `Rows::holder` (`backfill.rs`) and
  `Rereading::holder` (`backfill/run.rs`), the latter made by
  `Rereading::new`;
- **an `INSERT` run's piece**, worker or read alone by the leader
  (`record_piece`, `read_alone` in `interior/run.rs`): the holder goes with
  each scan job beside the piece and its recorder or `Alone`, and is borrowed
  on the runtime by `ChunkedRunPiece::read_chunk_on`'s draw, so the job
  `read_on` runs inside it, the piece's first read or one after an await,
  carries none.

## What `47.22` inherits

- **Every scan job that reads the next chunk holds its reader's holder**, so
  the job can poll that chunk's draw where it was read: in every drawing loop
  but the run piece's, every job does.
- **A pending draw cannot travel as it is**: `Holder::draw` borrows its holder,
  so a draw found pending in a job and handed to the runtime still registered
  needs a draw that owns what it waits under, or the holder handed back beside
  it. `pgdt-io`'s `ledger.rs` is where that changes.
- **A reader dropped mid-job returns its draw when that job ends**, its holder
  being on the kept thread, where before it went with the loop's future at
  once: one chunk's scan later at most, as `47.18` made a replay's
  ([its notes](roadmap-P47.18-one-job-a-chunk-notes.md), "What the next rows
  inherit"). A job that panics drops its holder on the kept thread as it
  unwinds, releasing it there.

## Negative results

- **Nothing was timed, counted or placed**: no read, draw or scan moved
  thread, so the proof is the suite unchanged; `47.22`'s pair counts the
  run-on on top of this tree.
