# P51.10.4 — An open stream's ceiling capped by its length: notes

With no `--jobs`, a first pass whose rows are gathered or checked asks for a reader for each MiB its stream is stored in,
rounded up, and one worker for the pass, up to the CPU quota; one worker where that is one MiB or less. An archive goes
by its longest entry not read yet, and never under what its indexed ones allow. The rules are "D2" and "D336"
([`decisions.md`](../design/decisions.md)); the code is `cores::{PARCEL_STORED,sharing}` and `Recommendation::sharing`,
which `FirstPass` and `OpenedDump::entry_workers` both answer by.

## What it does not say elsewhere

- **The candidate the row named is what landed**: no cell read moved it.
- **An entry stored in exactly 1 MiB is one parcel now**, where 51.10.2 shared it.
- **A gzip file's tasks need no term of their own.** A reach is 4 MiB of stored bytes, so the cap is past its reaches at
  every length; `Recommendation::sharing` takes the most of the two all the same, which a test's finer reaches meet.

## Evidence

`runs/cid/51.10.4-cap/README.txt`, by hand and no figure, its predictions written first, on 24 CPUs against 51.10.2's
build, no `--jobs` stated:

| File | Asked before | Asked now | Before | Now |
|---|---|---|---|---|
| gzip dump packed 85 times, stored in 2.9 MiB | 24 | 4 | 0.15 s | 0.17 s, `--jobs 4`'s |
| gzip dumps of one ordinary table, two parcels and one | 24 | 16, 8 | 0.44, 0.32 s | 0.44, 0.32 s |
| 3,000 short tables and one just past 1 MiB, at 1 GiB | 24 | 3 | 1.24 s, statistics declined | 1.29 s, every one kept |
| `INSERT` archives, one, two and three parcels an entry | 24 | 6, 10, 15 | 11.6, 12.1, 10.1 s | 11.7, 12.1, 10.1 s |
| `COPY` archives, one and two parcels, gzip, zstd, lz4 | 24 | 7 to 24 | 2.8 to 6.6 s | level in all six |

- **The table's third row is what the cap is for**; its walls' ranges overlap, and the build before gathers less.
- **An `INSERT` entry of one parcel gains nothing from readers**, which would have stopped the slice, **and one of two
  gains nothing either**, in both builds and under gzip and zstd, where a `COPY` entry of two takes little over half the
  time. Unattributed, and no part of the cap: a run's first piece being its leader's alone ("D199") is the candidate,
  and a trace of the pieces out by offset would say.
- **A binary just written reads some 8 MiB more of peak resident than one read back from disk**, its own mapped pages
  and nothing pgdt holds: gone once they are dropped from the page cache (`maps.py`, in the same directory).
- `mutations.py` takes each part out in turn, and a test fails for every one (`mutations.txt`).

## What the next slices inherit

- **51.10.3**: `asked=` counts from the cap, so `would_hold_bytes` is what the capped count holds; a stream of one parcel
  asks for one worker, which no budget is to be named for.
- **51.13**: legs of builds written at different times differ in peak by the pages above, a baseline leg's among them.
