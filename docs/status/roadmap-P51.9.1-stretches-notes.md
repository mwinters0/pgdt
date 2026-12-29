# P51.9.1 — A gzip task's text handed on uncopied: notes

**Read and refused: the text is copied, as 51.9 built it.** The decision and every form of it refused are "D347"
([`decisions.md`](../design/decisions.md)); this is the reading.

## Evidence

`runs/51.9.1-stretches/README.txt`, by hand and no figure, its rule and predictions written before the build. `trial.patch`
beside it is the change as read: one binary, the copy or the stretches by its environment.

**The readers**, by arithmetic (`seats.py`): workers seated at 24 jobs. 51.10's bill is unwritten, so two shapes bracket it:
one bills a thread the dearer of a task and a parcel, the other a reader and a task apart. Each cell is the first, then the
second.

| Container | Copied | Stretches, by their own text | Stretches, by the buffers as they are |
|---|---|---|---|
| 1 GiB | 3, 2 | 2, 2 | 2, 2 |
| 2 GiB | 10, 8 | 10, 8 | 9, 7 |
| 4 GiB | 24, 20 | 24, 21 | 24, 17 |

- **The middle column is the least that can be claimed and is not true today.** A buffer lent again keeps every page its
  longest text touched ("D124"), and a chunk's text is cut into a full one and a few hundred KiB, so the short ones pin as
  much as the long. The last column counts them over `c.sql.gz`, and bounds no other file.
- **A reader apart from the others pins two edges a parcel**, about 60 MiB for 28, and by that bound seats fewer at 1 and
  2 GiB in both shapes.
- **At 1 GiB the first shape's copy fits by less than 1 MiB**, so a term added to 51.10's bill can close that gap. The last
  column's at 2 GiB does not turn on it.

**The walls**, at the data level, the copy's median and then the stretches':

- **One wide block at 24 jobs: 0.71 s and 0.65**, 8%, the ranges apart over 15 reps. An earlier sitting of 11 had the same
  gap with stray slow runs in both, and by the rule was level.
- **The same block at 12 jobs: 0.83 s and 0.78**, faster by a permutation test of the 7 reps (p about 0.001), and level by
  the slice's rule, the ranges touching.
- **The wide table at 24 jobs is undecided: 0.93 s and 0.97**, 7 reps, p about 0.08, level by the rule.
- **Level in every other cell read**: the first file at 1, 2 and 4 jobs and at the metadata level, blocks a few pallets
  long, the wide table at 4, `INSERT` statements and zstd.
- **The peak is 256 MiB higher** at 24 jobs of the block that gains, and 61 at 4 jobs, where nothing is gained.
- **Every cache is the copy's.** A read of an indexed `.gz` and `.xz` was not timed.

## What whoever takes it up inherits

- **A bound comes first.** Buffers cut to their own text, or freed, would make the middle column true, and "D124" rejects
  the second; so would short texts copied and long ones lent, near enough. Any of them
  still seats a worker fewer at 1 GiB in the first shape. All are unread.
- **A piece's read of its own rows has to end where a stretch does.** `interior.rs` takes a short read of an open stream
  for its end, so the patch tells the two apart by the read's limit.
- **The patch builds the release binary alone**: the tests that make a `DecodedParcel` by its fields do not compile with it.

## What the next slices inherit

- **51.9.2 and 51.9.3** wait for nothing here.
- **51.10**: a parcel is one slot, so a reader is billed a parcel and a read. `seats.py` works out what gzip's bill seats in
  both shapes at any allowance: three parcels ahead, 1 GiB holds one or two readers beside the pass's thread, and one ahead
  adds one in the second shape alone.
- **51.10, the second shape seats fewer than today's bill does**, the text copied: at 24 jobs 8 for 9 in 2 GiB and 20 for
  24 in 4 GiB (`seats.txt`). The first seats as many or more in all three.
