# P51.4 — A block entered one piece wide and doubling: notes

A `COPY` block's fold cuts one piece, and each piece folded without the terminator doubles how many may be out, to the
width the pass reads at: "D341" ([`decisions.md`](../design/decisions.md)), `Laps`
(`crates/pgdt-mapping/src/interior/width.rs`), `run_region` (`crates/pgdt-mapping/src/interior.rs`).

## What was read

`runs/51.4-ramp/`: `README.txt` holds each prediction and what became of it, `kd22.log` 51.1's probe re-taken, `small.log`,
`mid.log` and `xz.log` the tree before against this one and a trial's two changes, `trial.py` putting those in and out.

- **`KD22`'s probe reads 70 times its file at 4, 8 and 24 jobs**, two chunks a block, where 51.3's fold read 146 at 4 and
  175 at 24. Wall at the metadata level is 0.52 to 0.55 s at each count, one job's 0.13.
- **A block shorter than a chunk is what is left**, 51.4.1's. `crates/pgdt-mapping/tests/short_blocks.rs` holds blocks of
  two chunks to half a piece to about twice the file at four readers, and any block ending in its first piece to the
  same bytes at 2, 4 and 24.
- **The ramp has a price.** One large `.xz` table of 24 MiB parcels, metadata level, is level at four jobs and takes
  1.98 s against 1.73 at 24, a seventh of the pass. Plain blocks of five and a half pieces take 0.34 s against 0.25 at
  four and 0.47 against 0.31 at 24. The spec accepts a few piece-times a block.

## What the next slices inherit

- **51.4.1 and how fast the width grows** each wait on an entry under STATUS's "Decisions worth another look".
- **51.5 and 51.6**: `Laps::width` is how many pieces may be out, `Laps::seated` how many readers the ledger's terms
  count, and it is the second a piece past the count is told by.
- **51.10**: no reader is parked while a block ramps, so its bill stays the count's.
- **51.13**: a block's opening lap holds the pieces it was entered by, so that column of the lap table reads slower than
  the tables on file by the ramp and not by the machine; the steady laps are as they were. The `.xz` cells at 24 jobs
  are where the ramp's price would show in `parallel-scan-throughput`.
