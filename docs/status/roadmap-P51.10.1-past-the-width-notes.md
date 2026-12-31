# P51.10.1 — A piece out past the width billed what it holds: notes

A piece whose own rows are read, its reader another's by then, is billed its last line once a pass, and draws on the
run's ledger for a decode it makes itself. The rules are "D340", "D344" and "D348"
([`decisions.md`](../design/decisions.md)); the code is `WorkerMemory::carrying`,
`Partitioning::{mapping_memory,decoded}`, `Holder::hold_beside` and `pgdt-dump`'s `PastOwn` and `draw_past_own`. `KD262`
and `KD263` are closed.

## What it does not say elsewhere

- **A piece asks what is in memory, and keeps what it finds.** Asking alone would leave a parcel to be dropped between
  the answer and the read, a decode undrawn. A parcel another reader is decoding counts as found: waiting for it holds
  nothing.
- **No draw makes the fold wait on itself**, the condition the split of 51.10 set on it. The earliest line on a ledger
  is always admitted or fails, a later one is told to give up, and a piece waiting holds no parcel and no chunk. A
  reader with no line yet stands on the ledger before its first read, so one asked to park has decoded nothing.
- **A line given up is read again under the draw**, whatever is in memory then: it may run through more parcels than
  could be kept there.
- **A tar within a compressed file is recommended the line too**, its members read a chunk at a time and none past the
  width: a read chunk over-billed, once, for one rule over every source of a stream's parcels.

## What moved besides

- **Every indexed parse of two readers or more, and every gathering first pass of three workers, is billed one read
  chunk more**, so an allowance within 1 MiB of a count's edge seats one fewer. `gzip-resident`'s and `zstd-resident`'s
  tables are of the old bill until 51.13's sitting, and `reserve`'s until P53's, which takes it.
- **`scan/chunked/options.rs` is cut from `scan/chunked.rs`**, which the new functions took past the size limit: what a
  read loop is told before its first read.

## Left

- **A run's last piece out may decode past the room where a refuted guess is read again**, one decode at most: `KD269`,
  by the code and no run. Everywhere else the latest piece past its own rows has a reader's term spare, no other being
  cut behind it.
- **`last_lines_longer_than_a_parcel_wait_for_no_one_for_good` has no count of the draws it makes.** By a count since
  removed it makes some two thousand, 72 of them for a line read again and ten after a give-up. It holds that they end;
  `interior/tests/past_own.rs` holds that each is made, a leader's own among them.

## Evidence

- `runs/51.10.1-piece-past-the-width/README.txt`, by hand and no figure, its predictions written first: every bill a
  shipped build states over the harness's inputs is the one before plus one read chunk where a piece can be past the
  width, and unmoved elsewhere. No time and no resident was read, and nothing says what a drawn decode costs a run.
- `runs/51.10.1-piece-past-the-width/mutations.py` takes each part out in turn, and a test fails for every one
  (`mutations.txt`).

## What the next slices inherit

- **51.10.2's ceiling is cut to `affords` over a bill with the line in it**, from the third worker.
- **51.10.3's `would_hold_bytes` is `Partitioning::mapping_memory`'s, `at` the count asked**: `worker_memory` alone, a
  replay's, is a read chunk short of it.
- **51.11**: a fetched dump under an index draws as a local one does, its advice being the same `StreamCharge`'s. Over
  an open fetched stream the advice names no decode to draw for, and "D344"'s bill for the one behind the frontier is
  what has to hold there once its pass is shared.
