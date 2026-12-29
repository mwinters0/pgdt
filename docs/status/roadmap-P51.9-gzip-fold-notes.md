# P51.9 — The fold over a gzip dump still being indexed: notes

A gathering or checking parse of a local gzip dump reads each `COPY` block and `INSERT` run by several readers as the
first pass decodes it, and so each `COPY` block of a tar's member inside one. The pass's tasks and those readers divide
the count between them. The rule is "D346" ([`decisions.md`](../design/decisions.md)), beside "D345" and "D295"; the
code is `crates/pgdt-io/src/source/holdings/division.rs`, `first_pass/ahead.rs` and `interior.rs`'s `run_region`.

## What it does not say elsewhere

- **The readers counted and the readers scanning are two numbers.** The first is the fold's width for as long as it
  lasts, and sizes the parcels kept and what a pass of one decode asks for; the second is what the tasks are held to.
- **A piece waiting for its last line holds no thread from the next cut on.** Giving it back at once, and waking the
  tasks, was built and read against this: level at 4 and 24 jobs over a block bound by its scan, one by its decode, and
  short blocks, where it was predicted to gain, so it is not here.
- **A task that a read in step hands out is counted and refused nothing**, so those a preamble's read began are waited
  for by the first pieces. Until they end, the busy threads can come to the count and one more.
- **Two workers are the pass's thread and one reader**, with no task, as at 51.7.
- **`first pass started` no longer says its scan is one reader**, the pass not knowing that it is.

## What did not move

- **One job, two jobs and the metadata level**, a directory's `.gz` file (51.9.2), and a fetched one (51.11).
- **A gzip dump of 4 MiB or less is one reader's at every count.** It is one chunk, billed a pass a worker, and that
  bill holds no parcel ahead: 51.10's, with the bill. One of 4 MiB has a second parcel to
  share only where it inflates more than six times.
- **A task's text is still copied into the parcel** by the frontier, on the pass's thread: 51.9.1's.

## Evidence

- `runs/51.9-gzip-fold/README.txt`, by hand and no figure, its predictions written first, against 51.8.3's build. **A
  dump of one wide block is 1.7 times as fast at 4 jobs and over three times at 12 and 24**, and 24 jobs are twice as
  fast as 4, where `first-parse-readers` had them slower: the scan was the floor. **`INSERT` statements are read three
  times as fast at 4 jobs and nine at 24**, and blocks a few pallets long half as fast again. Every cache is the one the
  build before writes, the file is read no more times, and no peak passes its bill.
- **Blocks a few pallets long gain nothing from 4 jobs to 24**, consistent with the ramp's cost and not traced: each is
  entered one piece wide, and the three or four piece-times a block the spec accepts come, at the one reader's rate over
  the same file, to about what both counts read.
- `crates/pgdt-mapping/tests/first_pass_ahead.rs` holds every fixture's first parse through gzip to one reader's at
  several counts, read a kibibyte and less at a time, and a block, a run and a tar's member whole, cut short and
  damaged; and the busy threads to the count. `crates/pgdt/tests/determinism.rs` holds the saved cache byte for byte,
  from a resumed pass too.
- `runs/51.9-gzip-fold/mutations.py` takes each part out in turn, and a test fails for every one.

## What the next slices inherit

- **51.9.1**: the copy is `Decode::step`'s into the parcel's slot (`decode_parcel`). A task's buffer is
  `pgdt-gzip-seek`'s, kept by the pass for the next decode ("D124"), and `task_bytes` charges it there. What a parcel
  becomes, and what the slice is held to, is [2026-12-29](history/2026-12-29.md)'s.
- **51.9.2**: an entry's bill (`EntryCharge::tasking`) says nothing of what a park gives back, where a dump's does by
  `WorkerMemory::lending`, and prices the pass itself at nothing (`once`), so `entry_filing`, which `partitions` asks
  `decodes_ahead` of, holds none of it.
  - **`Reading::park` ends a `.gz` pass at any park**, which over several readers begins the entry again. A park ends it
    where what it lends is the pass's memory ("D333"): not where rows are recorded, and still at the metadata level and
    in a replay.
  - **`runs_tasks` cannot simply go from that condition.** In an archive of `.gz` and `.zst` files together the metadata
    level's bill is one pass's and a task a worker's (`EntryCharge::memory`, `most`), so `Terms::passes` is false while a
    park is credited the tasks' term.
  - **A file of one chunk beside a long one needs no change of the bill**, by the code and no run: the run is carved by
    the long one's, which holds the short one's pass and its parcels ahead (`runs_ahead`, no task). Where every file is
    short it is 51.10's.
  - `first_pass_ahead.rs` holds a `.gz` entry to one reader (`one_s`) until it joins `ENTRIES`, and the manual says so in
    three places (`docs/manual/dump-inspection.md`).
- **51.10**: `lending` and `Sizing::each` go together once gzip's pass is billed what it holds, the tasks apart from its
  readers. A reader is billed there a parcel and a read, as over any pass, only while a parcel is one slot: once 51.9.1
  has landed, what a reader's parcel and the fold's together keep in memory is that slice's statement.
- **By hand**, `walls.py`, `compare.py` and `rss.py` in the same directory, over `51.7-ahead/`'s inputs,
  `i.sql.gz`, `mid.sql.gz` and `wide.sql.gz` among them (`prep.sh`, `README.txt`).
