# P51.8.2 — How many parcels a pass keeps ahead: notes

**Three, the number built** (`PARCELS_AHEAD`, `crates/pgdt-io/src/parallelism/worker_memory.rs`; "D295",
[`decisions.md`](../design/decisions.md)), so no code changed. The bar was the spec's, "What is checked": the least level
no more than 3% over three's in every cell.

## Evidence

`runs/51.8.2-parcels-ahead/README.txt`, by hand and no figure, its rule and predictions written first; one binary took the
number from its environment (`trial.patch`). The prediction, that one would do, was wrong.

| Ahead | Over three's median | Decided by |
|---|---|---|
| One | 5% at the archive's 24 jobs, steady; 10% at lz4's 4 and 13 to 15% over short blocks from 4, on noisier reps | the first |
| Two | 4% at 8 jobs and at 24 over lz4 blocks a few pallets long, 21 reps, both steady; inside 3% at 4 | either |

- **Two is less than 2% slower everywhere but over short blocks**, by the medians of the first sitting. Six of its
  cells there were too noisy for the bar and were not read again, two being out by then.
- **Zstd's dump is level at one, two and three**: its decode is the floor.
- **What three holds past one** is 40 to 50 MiB of peak at 2 jobs, and from 8 nothing but over short blocks.

## What it leaves

- **Four is unread**, the spec asking for up to three. Over short blocks the wall still falls from two to three.
- **Why short blocks want the depth is unattributed.** A block is entered one piece wide, so a queue filled then may feed
  the readers seated after it; a trace of the unread count would say.
- **At 2 jobs, one or two ahead decodes some text twice**, up to 3% of the archive's file, and three does not.
  Unattributed, and met again by whoever lowers the number.
- **A run the allowance holds to one worker could be over twice as fast one parcel ahead**, and stays as it is: "D295",
  [`decisions.md`](../design/decisions.md). The stretch, by the bills, at `pg_dump`'s own level: 836 to about 975 MiB
  allowed over lz4, 795 to about 900 over the archive, 817 to 887 over zstd; a zstd window of 128 MiB puts its at about
  2,077 to 2,147. By hand, one rep a cell at 4 jobs, two files (`runs/51.8.2-review/`): lz4 at 904 MiB 6.33 s and 2.74,
  the archive at 848 7.47 and 3.29; from 980 over lz4 and 904 over the archive one is the slower.
- **The form worth building if it reopens**: one ahead until three readers are seated, then the depth, then more readers.
  Over lz4 and the archive those same readings found no loss, and hold no file of short blocks. **Over a gzip dump at
  1 GiB it has one**: the third worker leaves statistics 3.9 MiB for 113.7, and neither table read kept its own, in two
  fifths less wall; and the compressed bytes are read 1.26 and 1.45 times over for once, unattributed
  (`runs/51.10-review/README.txt`). One ahead only where three does not fit
  makes more memory slower, and readers first at every count is slower at a high one,
  over the archive and short blocks.
- **The readings' inputs are deletable**: `/mnt/ssd/fedora/scratch/pgdump_query/51.7-ahead/` and `51.8.1-entry-fold/`
  beside it. 51.9's were read from the first of them, and 51.9.1 reads one build against another over the same files.
