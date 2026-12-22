# P56.3 — The owner, over the plain file and the archives: notes

What the next slices inherit. The spec is [`../design/roadmap-P56-one-owner.md`](../design/roadmap-P56-one-owner.md);
the decision the code cannot explain is "D327" ([`../design/decisions.md`](../design/decisions.md)), and "D324" now
counts a run once per owner too. The row was split at its callers: 56.3.1 is the remainder (STATUS, "Decisions worth
another look").

## What is there to build on

- **The owner is `pgdt_io::Holdings`, in `source/holdings.rs`**: the runs and parks (`Seats`), the read size, the wait
  policy, and one chunk pool, which 56.3.2 makes one per read unit, made by the first source built over it, sized then as the runs heard so far have it. A
  compressed or fetched root's owner holds no pool: nothing is built over it until 56.4.
- **`pgdt_io::open` answers `Recognized::Source(source, holdings)`**, a plain file and a directory archive built over
  the owner it answers. `LocalFileSource::open_in`, `DirectorySource::open_in`, and a holdings argument to
  `EntryFileSource::open`, `EntrySource::new` and `EntrySource::in_file`, build over a given owner;
  `LocalFileSource::open` and `DirectorySource::open` make one of their own. `LocalFileSource::holdings` answers it.
- **It travels as a field beside the source**, which 56.6 makes one value with it
  ([notes](roadmap-P56.6-source-owner-notes.md)): `Opened::holdings`, `MapRun::holdings`, `Dump`, `Table`,
  `ReadContext::holdings`, and a `(file, holdings)` pair into `TablePartitions::new`, `plan_replay`, `ReplayPlan::new`,
  `span_term` and `table_span_charge`; `block_source`, `entry_source` and `announce_entry_decode` take it after the
  file. 56.3.1 registers through what is already carried, threading nothing new but `open_source`'s argument.
- **The sources still hear the pool's hints and pass them on**: `LocalFileSource` and `EntrySource` forward
  `hint_run`, `hint_parked`, `hint_read_size` and `hint_wait_policy` to their owner, `DirectorySource`,
  `EntryFileSource` and `MemberSource` to the file they read through. A replay registering with the file and with an
  entry is one run at the owner, `Runs` counting each by its id. `KD203`'s marker stays on
  `LocalFileSource::hint_parked`, the forward 56.3.1 removes; its mechanism, the depth's floor, is `Seats::depth`.
- **An entry keeps a `Seats` of its own for its decode alone**, dropped as its last reader leaves or one parks; the
  pool's reservation while no reader reads it is gone with its pool.

## What the pins show

- **A custom and a directory archive's query held one pool**, where 56.1 pinned 1 + 7 and 1 + 14, and 56.3.2's two
  (`crates/pgdt-query/tests/bills.rs`); every run's bill is as pinned. The plain file, the tar, the first passes and
  `.xz` are unchanged: their pools are the file's, or the compressed source's own until 56.4.

## What 56.3.1 and 56.4 meet

- **`CacheMode::open_source` makes a fresh owner** for a source in hand, which only an archive's entries are built
  over: a test's `LocalFileSource` keeps its own, so its entries and its file read into two pools. 56.3.1 takes the
  owner as an argument, as the spec's rejected accessor implies; a test's wrapper over a source states the inner
  source's owner.
- **Wrappers in the suite watch the hints on a source** (`pgdt-query`'s `wait_policy.rs` and `reading_runs.rs`,
  `pgdt-mapping`'s `interior/tests.rs`' `Recording`): once callers register with the owner they watch nothing, and
  each is rewritten to read the owner.
- **An entry's decode is given back by the registrations the entry hears** (`EntrySource::hint_run`,
  `hint_parked`), per entry, not per dump. The spec has a run's registration and its parks leave the read contract in
  56.4 while "an archive's entry decode" stays a hint: no hint then tells an entry its last reader left, and a plan's
  entries read and left would keep their decodes until it drops. The spec now settles it: the guard registering a reader
  with the owner tells the entry it reads too.
