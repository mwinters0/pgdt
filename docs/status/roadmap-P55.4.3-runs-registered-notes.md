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

By hand, no figure (`runs/p55.4.3-two-20261219/`, `two.sh`, `two.txt`): two scans at once, the second gate, over
`control` twice in one zstd file within 2%, four partitions each, against `c0435c83` in ten alternating pairs. **It
holds**: the median paired change of wall is 8% faster and no pair is slower. The parcels decoded again on the way to
the one wanted are 1 in each of three runs against 10 to 14, and the decodes begun 66 against 69 to 74.

## The readings that remain

The box waits on these alone:

- **The first gate, one scan's instructions**: `cd scripts && uv run measure.py --count-pair 319d5489..<this slice's
  commit>` and `--count-pair 61fe8c0e..319d5489`, 55.4.2's, some 40 minutes each, no hot path 3% or more up over the two.
  Failing it, the slice goes to the maintainer. Each read loop, region and sub-stream registers once, so nothing here
  runs a row or a chunk but two atomic loads where a compressed read chooses its arm and takes a decode.
- **`zstd-resident`**, once, from the commit: `cd scripts && uv run measure.py --figure zstd-resident`, about an hour.
  What it replaces in `measurements.md` and what it should show are
  [`roadmap-P55.4.1-decoders-counted-notes.md`](roadmap-P55.4.1-decoders-counted-notes.md)'s, "The reading that remains".

## What is unread

- **Two runs at once are read for their time alone**, over a local zstd file: nothing reads their resident against their
  two bills, nor a run of a small budget reading by parcels beside a large one.
- **Two runs reading piecewise still leave each other's pallet**, the source keeping one live decode (`KD35`), and one's
  `complete_reads` leaves the pallet the other stands in, which begins it again.
- **A plan streamed twice at once is one run** (`ReplayPlan::run`), billed once as its ledger is, so its readers are more
  than the decoders kept for them. No front end does it.
