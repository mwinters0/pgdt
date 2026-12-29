# P51.7.1 — A first pass billed once: notes

The bill is `WorkerMemory`'s (`crates/pgdt-io/src/parallelism/worker_memory.rs`), asked for with what a run does with
its rows (`RowWork`). The rules are "D344", "D295" and "D4" ([`decisions.md`](../design/decisions.md)).

## The two chunks a read across parcels holds

- **The buffer it is put together in**, outside the chunk pool (`read_pulled`), one a reader: in each reader's term.
- **The pool's, which it decodes into itself** where no filed parcel holds the rest: behind the frontier, or at the
  hand-over. One read does so at a time, under the pass's lock: billed once, with the parcels ahead. For an archive's
  entry it is the read its pass was billed beside already, so a dump's bill is a chunk more and an entry's is not.

## What did not move

- **Gzip's file**: its bill, where it runs ahead and its advice, at every count. `runs_ahead` is one function, told a
  pass that runs tasks by `Sizing::runs_tasks`. A gzip entry held in a file of its own, a directory's, is one of those,
  so a directory of gzip is billed a task a worker as before; 51.10 moves both.
- **A fetched pass** files nothing, never runs ahead and is billed a pass and its download a worker: what is left of
  `KD235`, which 51.11 closes.
- **`KD157` stays, narrowed to a gzip file.** A zstd or lz4 dump's open advice now states the whole pass. **`KD24`
  stays**: the term held once is a first pass's, and the chunk pool's free list is any compressed source's.
- **The default count**: `default_workers` takes no `RowWork`, since no source answers it by one before 51.10's ceiling.


## What a back-fill after the pass loses

**Fewer readers where the window is wide** (`KD267`). By hand, with 4.375 GiB stated, resuming a map whose first block
lacks statistics: a dump of a 128 MiB window took a third longer at 4 and at 8 jobs, its back-fill read by two and not
three, and as long at 24; one of an 8 MiB window a fifth longer at 4 jobs, down to a sixteenth at 24. At `pg_dump`'s
own level the arithmetic seats more readers than before, which was not read. A block the pass itself maps lacks nothing,
so only a run finishing a cache's map meets it.

## Evidence

- `runs/51.7.1-one-pass/README.txt`, by hand and no figure, its predictions written first. Gathering statistics, zstd is
  1.5 times as fast at 2 jobs and at 4, lz4 1.4 and 1.2, a gzip custom archive 1.6 at both and at 24, for about 100 MiB
  more held. One job is level, and gzip's file at every count. Every bill is the formula's to the byte, every cache the
  one the build before writes.
- **An archive of 3,000 small tables is level**, though each entry's one short parcel is filed in a slot of 28 MiB.
- Two of its lessons: `seats.py` leaves out what `pgdt` holds back for its allocator ("D165"), so it seats the old bill
  too many over the widest window; and a seed stopped after its pass met the end reads one bill twice, which `walls.py`
  now refuses.
- The inputs, `/mnt/ssd/fedora/scratch/pgdump_query/51.7.1-one-pass/`, are rewritten by `many.sh` and `tailed.sh` and
  deletable, as `control_w23.zst` is now, but that `tailed.sh` reads it.

## What the next slices inherit

- **51.8**: a run at `N` jobs is billed `N - 1` readers, the pass's thread the other, and seats one until it lands. The
  open advice (`open_partitions`) states the same whole bill, so a width solved by it counts the pass's thread among its
  workers. **51.8.2**: `PARCELS_AHEAD` is the one number to change for how far ahead a pass goes: the bill, the slots and where it
  rests all read it.
- **51.8**: a parked reader gives back its parcel and read and never the parcels ahead (`WorkerMemory::past_parks`).
- **51.10**: gzip's file leaves `EntryCharge::tasking` and `Sizing::each` for the same shape, and `KD157` with it. The
  chunk pool's free list, `KD24`, could be a term held once beside it.
- **51.11**: filing a fetched pass's parcels takes `is_fetched` out of `open_memory` and `runs_ahead`, the download's
  pieces going in the term held once.
- **A library caller that parses and queries in one process** keeps the parcel pool at the pass's 28 MiB slot, so a query
  under a small budget keeps fewer parcels of an archive's small entries (`crates/pgdt-query/tests/bills.rs`; "D332").
- **The resident figure's gathering cells** are held to the new bill (`frame_charge.py`), and their published table reads
  the old one until the phase's sitting. The `long` frame gains no such cell: its decodes and the parcels ahead are each
  held to their bill by another.
