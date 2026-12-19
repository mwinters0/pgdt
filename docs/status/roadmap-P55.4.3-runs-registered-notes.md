# P55.4.3 — A run registers its readers: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D324", "D322" and
"D162" reading by it; no cache format moved and no charge did.

## What is there to build on

- **`ReadingRun` is a run, and a copy of it the same run**: made where an arrangement becomes a pass or a plan
  (`map_file`, `Table::settle`, `preamble_only`, `ReplayPlan`), registered by each read loop
  (`announce_read_loop`, whose guard the loop holds) and by the leader's windows (`granting_wait`). A source tells runs
  apart by it, so a run registered by several readers, or through a tar's members and the tar both, is counted once.
- **`Seats` holds the runs registered with one source** (`source/runs.rs`): the readers still reading, the bytes of all
  and the largest of their budgets, settled into the pools under one lock, so no change to them is settled half past
  another. `DecodeBudget` keeps no budget of its own, and a first pass registers the runs it heard with the source it
  hands over to.
- **`ReadContext` carries the pass as `run`, its chunk as `options`**, in `ScanOptions`' place.
- **A source no run is registered with keeps no decoder standing**, so whoever reads a compressed source outside a pass or
  a plan registers a run first, or decodes a pallet of several parcels from its start at each read.
- **An archive's entry gives back its decode and chunks at its last run's end**, no longer at `complete_reads`
  ("D306").

## What holds it

`source/runs/tests.rs`, `parcels/tests.rs` and `standing/tests.rs` hold the sums, the arm, the trims and a decode
outliving its run; `pgdt-query`'s `tests/reading_runs.rs` that a pass and a scan are each one run however they end, every
read made under one, and that planning registers none.

## What was read

Both gates hold, and the figure is read:

- **One scan's instructions, the first gate** (`runs/p55.4.3-readings-20261219-1205/`, `2-pair-55.4.3.log` and
  `3-pair-55.4.2.log`): `--count-pair 319d5489..f95f5611` and 55.4.2's own, no hot path up by more than 0.002% over the
  two. Two rows resolve as rises, both this slice's and neither past that: `query --schema-mode typed`, and the same over
  `arrays`. Nothing here runs a row or a chunk but two atomic loads where a compressed read chooses its arm and takes a
  decode, and these read a plain file, so a rise is codegen's or a registration's; neither was placed.
- **Two scans at once, the second gate**, by hand, no figure (`runs/p55.4.3-two-20261219/`, `two.sh`, `two.txt`): over
  `control` twice in one zstd file within 2%, four partitions each, against `c0435c83` in ten alternating pairs, the
  median paired change of wall is 8% faster and no pair is slower. The parcels decoded again on the way to the one wanted
  are 1 in each of three runs against 10 to 14, and the decodes begun 66 against 69 to 74.
- **`zstd-resident`, at `f95f5611`** (`runs/measure-20261219T120944`): every cell is billed what it was and inside
  `MEMORY_UNPOOLED_BOUND`, and no leg's median wall is 3% past the last sitting's, which is no test of one. **The 2% cell at four readers did not fall**, as
  capping the decoders was to make it
  ([`roadmap-P55.4.1-decoders-counted-notes.md`](roadmap-P55.4.1-decoders-counted-notes.md), "What the figure says of
  it"); what 55.7 is held to given that is the spec's
  ([`../design/roadmap-P55-blocks-in-units.md`](../design/roadmap-P55-blocks-in-units.md), "What must pass").

## What is unread

- **Two runs at once are read for their time alone**, over a local zstd file: nothing reads their resident against their
  two bills, nor a run of a small budget reading by parcels beside a large one.
- **Two runs reading piecewise still leave each other's pallet**, the source keeping one live decode (`KD35`), and one's
  `complete_reads` leaves the pallet the other stands in, which begins it again.
- **A plan streamed twice at once is one run** (`ReplayPlan::run`), billed once as its ledger is, so its readers are more
  than the decoders kept for them. No front end does it.
