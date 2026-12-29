# P51.9.2 — A directory's `.gz` entry shared as a gzip dump is: notes

A gathering or checking parse reads a directory archive's `.gz` file by several readers as its first pass decodes it, a
`COPY` block's or an `INSERT` run's, the pass's tasks and those readers dividing the count. The rules are "D333", "D345"
and "D346" ([`decisions.md`](../design/decisions.md)); the code is `EntryCharge`
(`crates/pgdt-io/src/source/holdings/dump/charge.rs`), `CompressedEntry::partitions` and `WorkerMemory::lending_pass`.

## What it does not say elsewhere

- **What a park gives back is said by the bill, not read off its shape.** An archive's bill is the most of several
  (`WorkerMemory::most`), so whether some term is billed once says nothing of the term a park is credited. A bill crediting
  a pass is tagged so where it is made, and the tag outlives the `most`.
- **In an archive of `.gz` and other files together, a park at the metadata level ends a zstd or lz4 entry's pass too**,
  though that one is billed once. No run meets it: rows only passed are one reader's, and a ledger parks no lone reader.
- **An entry's bill has two forms**, apart from its tasks and with them (`OpenedDump::entry_filing`). The first is what
  the budget must hold for the pass to go ahead, as `runs_ahead` asks it of the pass itself; the second is what a count
  costs, which the advice states.

## What did not move

- **One job, two jobs, the metadata level, and a directory whose every file is one reach** (4 MiB of compressed bytes).
  Its bill is a pass a worker and holds no parcel ahead: 51.10's.
- **A fetched archive** (51.11).

## Evidence

- `runs/51.9.2-gzip-entry/README.txt`, by hand and no figure, its predictions written first, against what 51.9 landed. **A
  file of one wide block is half as fast again at 3 and 4 jobs, and three times and more at 12 and 24**; the same rows as
  `INSERT`s near twice at 3 and six times at 24. Three thousand short files are level at 1, 4 and 24 jobs, and beside that
  one long file cost what they cost alone. Every cache is the one the build before writes, no file is read more times,
  and no peak passes its bill.
- **The wide block gains nothing from 3 jobs to 4.** Unattributed: how the threads were divided at each moment would say.
- `crates/pgdt-mapping/tests/first_pass_ahead.rs` holds a `.gz` entry to one reader's map at several counts, whole,
  damaged and cut short, a file short of its end to condemning its own table alone, and its busy threads to the count;
  `crates/pgdt/tests/determinism.rs` the saved cache byte for byte.
- `runs/51.9.2-gzip-entry/mutations.py` takes each part out in turn, and a test fails for every one.

## What the next slices inherit

- **51.10**: `EntryCharge` holds what gzip's pass holds besides its tasks (`beside_tasks`) apart from what each worker is
  billed (`each`), which is the split its bill needs. `filing_beside_tasks` and `filing_with_tasks` become one then, and
  `lending` goes with them. The inputs are in `51.9.2-gzip-entry/` on the SSD, made by `archives.sh`: `many.fd_gz.dir` is
  its directory of short files, and `mixed.fd_gz.dir` those beside a long one.
