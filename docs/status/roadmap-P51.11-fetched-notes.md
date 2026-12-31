# P51.11 — a fetched compressed dump shared under a stated count: notes

A gzip, zstd or lz4 dump read over HTTP under a stated `--jobs` has its first parse shared as a local one's is: its pass
runs ahead of its readers, a leader's pieces are cut as it files them, and the pass is billed once with the pieces its one
download holds. An `INSERT` run's piece over an indexed one holds the parcel it is in from one chunk to the next. The
decisions are "D295", "D343" and "D344" ([`decisions.md`](../design/decisions.md)); the code is
`first_pass/{stretch,fetching}.rs` in `pgdt-io`, and `ByteRangeSource::read_holding`. `KD235` and `KD270` are closed.

## What it does not say elsewhere

- **The two feeds share what is decoded and part on who waits.** A read answered, a parcel filed and the decode behind the
  frontier left are each a `Stretch`, stepped under the pass's lock until it wants bytes: a pulled feed reads them on that
  thread, a fetched one goes back to the runtime for them. The pass holds how its feed's driver is started, so neither
  module names the other.
- **A cancelled fetch is not kept as the frontier's failure**: the driver rests, and the read that comes there decodes for
  itself and meets it. Any other failure is told to each read in its own words, `Remote` and `SourceChangedWhileRead`
  among them, which `Repeated` told as an I/O error before.
- **A fetched pass's end can be known a moment before its last parcel is filed**, its lock being free between two steps:
  its extent is then exact while a read past what is filed still waits. A pulled one's lock covers both.
- **The spec's example of a stream held by both, "a fetched one under a small allowance", no longer is one**: its rule
  stands, and by it that run names the budget, some allowance now seating a second reader.

## What did not move

- **A fetched dump recommends one worker** ("D2"), so none of this is reached without `--jobs`.
- **The statements read back after the scan download their pallets again** (`KD136`), at every count and before this too.
- **The room narrowed at a run's end** (`KD138`) and the frontier's own copy of its piece (`KD152`) stand as they did.
- An archive is refused over HTTP, so its sources answer that they hold nothing; P53's inbox has it.

## Evidence

- `first_pass/tests/ahead.rs` runs each test of a pass going ahead over a pulled and a fetched stream; `parcels_alive.rs`
  holds a fetched run to a local one's decodes; `determinism.rs`'s
  `a_remote_dump_writes_one_cache_however_its_first_pass_was_shared` compares caches and bytes fetched at four counts, and
  `remote.rs`'s `a_remote_first_pass_says_what_a_local_one_does_of_its_readers` the line.
- `runs/cid/51.11-fetched/`: `mutations.py` takes each part out in turn, and a test fails for each. `walls.py` reads, by
  hand and as no figure, a parse over a loopback server before and after: shorter from two jobs over every codec, level at
  one. No network slower than the work was read. `README.txt` says what each file is, and which predictions missed.
- **A gzip run's peak at eight jobs stands above a local one's by more than its download's pieces**, well inside its bill;
  the rest is unattributed (`bill.log`).
- `introspect.log`: the unit tests of the instrumented build, by hand, the decodes begun behind the frontier among them,
  `M478` not having landed.

## What the next slices inherit

- **51.12 and 51.13**: no figure reads a fetched file, and none is owed ([the spec](../design/roadmap-P51-first-parse.md),
  "Which streams"). A local pass's code moved into `stretch.rs` with nothing it does changed.
