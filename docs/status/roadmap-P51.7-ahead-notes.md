# P51.7 — A first pass decodes ahead of its readers: notes

The driver is `first_pass/ahead.rs`, over the state in `filing.rs` and what a pass's reads share in `shared.rs`; its
parcels' names are `parcels/stream.rs`'s. The rules are "D295", "D126", "D332" and
"D342" ([`decisions.md`](../design/decisions.md)).

## What it does not do yet

**It runs ahead only where the run's bill already holds four parcels**, and the bill is still the old one. By hand, with
`--jobs` stated: a gzip dump from 2 jobs, lz4 from 5, zstd from 7, and a gzip custom archive at 40 and not at 32. Below
those the decode stays in its reader's read, as before, and at the default count zstd, lz4 and an archive still take one
worker. **51.7.1 moves the bill, so those three run ahead from 2 stated jobs; 51.10 moves the default count.**

## Evidence

- `runs/51.7-ahead/README.txt`, a reading by hand and no figure. Data level, 1.5 GiB of text: gzip at 2 jobs 1.42 times
  as fast, zstd at 8 1.47 times, lz4 at 8 1.32 times, each for about four parcels more held. Metadata level and one job
  are level. Every cache is the one the build before writes.
- **The archive at 8 jobs read slower on two reps and level on seven.** Both are in the README.
- gzip gains nothing past 2 jobs: its scan is the floor, which is 51.8's to share.
- `mutations.py` takes each part out in turn, and a test fails for each (`mutations.log`; the two whose test or
  mutation was mended after it, `mutations-again.log`).
- The inputs, `/mnt/ssd/fedora/scratch/pgdump_query/51.7-ahead/`, serve 51.8's reading too and are deletable after it.

## What changed besides

- **`KD261` is closed.** A pass can now meet the end while the scan is several parcels short of it, so an interrupt
  would have saved a map broken against a length often, where it was rare. A save states an open extent there
  (`stated_extent`).
- **An entry keeps its last bytes only from a read that reaches its end**, the pass now being over before one does.
- **A decode error loses up to a read's length of the text before it**, as it did in step with the reader, though not
  the same bytes.
- **`mise run check`'s tree stamp sees an edit of the same size made as git's index was written** (`check.py`,
  `tree_stamp`). It could miss one, which failed its own test now and then and could have reused another tree's pass.

## What the next slices inherit

- **51.8**: `partitions` over an open stream answers the parcels filed, and the pallets among them, but `arrange` still
  refuses an open extent, so nothing reads that advice and no test cuts by it. The driver rests at three parcels unread
  whatever the width, `AHEAD`, the parcel pool's depth and no reading's number: 51.8 reads it, and
  a smaller one rewords "D295", and the spec's "a few parcels" where it is one.
- **51.8**: a reader says it scans by `Holdings::scanning`, one guard a reader. The serial loop, a back-fill and an
  unread run hold it; an interior piece does not yet. Every guard held takes a thread off the pass's.
- **A read past the frontier marks every filed parcel gone by** (`gone_by`). A piece begun ahead of the leader makes
  such a read; it must wait for the parcel instead.
- **51.9**: a gzip frontier running ahead has one task fewer, the scan having a thread of its own. At 2 jobs it has none.
- **51.7.1**: what is held past the old bill is four slots, a parcel's spacing and up to 4 MiB each, and the two chunks a
  read across parcels is put together in, outside the pool. `runs_ahead` reads the bill for every codec, gzip's file
  among them, whose bill moves at 51.10. `open_partitions` prices an indexed source's pool, which grows with the readers,
  and leaves the pass's own decodes out. A term paid once a pass is also what `KD24` says `WorkerMemory` lacks.
- **51.11**: a fetched pass files nothing.
