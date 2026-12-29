# P51.8.3 — An archive's `INSERT` run offered to the fold as it is first read: notes

The first read of an `INSERT` run an archive lists is offered to the fold as a mapping pass offers one, so whichever
archive holds it, it is shared wherever that archive's `COPY` block is. The rules are "D199" and "D341"
([`decisions.md`](../design/decisions.md)); the code is `crates/pgdt-mapping/src/backfill/run.rs`, `read_run`.

## What it does not say elsewhere

- **The source is asked for its cuts before a byte is read, and the run handed over as its statement opens.** So a run its
  source does not cut is read as one never offered, with no more hand-overs between threads, and a short one costs the
  asking alone.
- **A run's reader keeps one whose source ends in the chunk in hand**, without reading ahead for its end. An entry holds
  one run and blank lines, so that is most small tables of an archive.
- **An archive's run is entered at the width**, its entry's length being its end, but only after a statement has kept its
  layout, as any run's. A compressed entry's length is unknown until its pass ends, so its run is widened a piece a fold.

## What did not move

- **An uncompressed custom entry's first read, and a directory's `.gz` file**, are one reader's, a run as a block: "D335",
  and 51.9.2.
- **A run already mapped and read again** is one reader's over any dump: `KD268`. `read_run` offers nothing then.

## Evidence

- `runs/51.8.3-archive-insert-run/README.txt`, by hand and no figure, its predictions written first, against 51.8.1's
  build. **Lz4 and gzip are over 1.7 times as fast at 3 jobs, and from 8 lz4 four times and gzip over two and a half**;
  zstd gains some 4%, its one decode the floor; **an uncompressed file or a bare tar is near six times as fast at 8 jobs
  and eleven at 24**, and five at 8 at the metadata level. One job is level at both levels, two over a compressed entry,
  and every cache is the one the build before writes.
- **An archive of 3,000 small tables read 1 to 2% slower at every count, one job among them, on level instructions.** So
  the slice adds no work there, and what the wall is has no name.
- `crates/pgdt-mapping/tests/first_pass_ahead.rs` holds each kind of entry of `INSERT`s to one reader's map, whole,
  damaged and cut short, and a directory's file short of its last newlines to condemning its own table alone at any
  count; `stated_end.rs` the entering at the width; `ledger.rs` and `parcels_alive.rs` the leader keeping no charge and no
  chunk past the hand-over; `crates/pgdt/tests/determinism.rs` the saved cache byte for byte. Each part taken out fails
  one of them (`mutations.py`, in the same directory), but the test that keeps a TimescaleDB catalog's run from being
  offered: a run whose rows are recorded has no piece to hand out either way (`OpenRun::piece`), so it saves the asking.

## What the next slices inherit

- **51.9.2**: `read_run` asks `arrange` as a block's read does, so a `.gz` entry's run is shared once its advice places
  pieces. `pgdt_fixtures::wide_archive` writes one of either kind of row.
- **A custom archive of 3,000 small tables is read over eight times**, by this build and by 51.8's, where the same tables in
  a tar are read once. Unattributed: a trace of the reads by offset would say. The bytes come from the page
  cache here and would not over HTTP.
