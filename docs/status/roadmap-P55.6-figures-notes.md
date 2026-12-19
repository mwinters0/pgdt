# P55.6 — The figures: notes

What the next slice inherits. Both published figures are taken and folded in, and the tree is read against the phase's
parent in three sittings of two builds. No decision and no cache format moved.

## What is there to build on

- **`zstd-resident` reads `control_zst`'s parcel path again within 2%** (`shapes.ZRSS_SHARE`,
  `ZRSS_BINDING_SHARE`), at the default share's counts. The builder and the strict parse both state
  `--checkpoint-budget 2%`. The sitting refuses the figure where a placing parse of that file within that share leaves
  nothing out (`binding_problem`, through `cache_written.placement`, recorded once a sitting), and where any binding cell
  is billed other than the default cell at its count, byte for byte (`share_problems`).
- **The `long` frame's parcel path is held to parcels** (`FrameTerms.parcel` beside `.pallet`): its cells run under
  `GZPASS_BUDGET` in the figure's container, and `long_parcels_problem` checks their bills.
- **The `M404` renames are done for both published figures**, their sections replaced whole.
- **`cache-written` reads two more shares**, 8% and 2% (`shapes.REPEAT_SHARES`).
- **`binding_problem` refuses a share that leaves nothing out, not one whose pallets hold no middle parcel**: the
  placement records counts, not each pallet's width, so the middle is the probe's reading alone
  (`runs/p55.6-probe-2pct/`).

## What was read, against the spec's timed lines

The published figures' are in [`../design/measurements.md`](../design/measurements.md). The two-build sittings publish
nothing: the tree at `6d62e0dc` against `807b824b`, 55.1's parent, each read by `measure.py --separation`.

- **The binding leg holds**: every cell billed the default's to the byte, every remainder non-negative and inside
  `MEMORY_UNPOOLED_BOUND`. **It is not the default's resident**: four readers hold more there, part of it decoders past
  one a reader, which a `long` dump meets at today's default share too. 55.4.1 repairs it and takes this
  figure again, ahead of 55.7.
- **The `long` frame's parcel path falls from pallets to parcels**: one reader holds four parcels and a decode.
- **A repeat query at 5% is under the 1.9 times it read**, and its cost at every share is the parcels its reads decode,
  from a pallet's start to the row's parcel (`runs/p55.6-readings/places.txt`).
- **The default share's repeat query is no slower** (`runs/measure-20261219T043324`), nor 10%'s, which leaves nothing out
  either; 5%'s and 2%'s separate faster, about a quarter less wall. 8%'s is marked past small, its reps overlapping:
  counted, it runs 0.05% more instructions in no more cycles, so nothing the phase added explains the mark.
- **No compressed first pass is slower past small**, none of `gzip-first-pass`'s or `frame-first-pass`'s cells
  separating (`runs/measure-20261218T215344`), and no `.xz` cell of `parallel-scan-throughput` either, there or in its
  re-take (`runs/measure-20261219T022435`).
- **No cell separates the same way in both sittings**, the two that owed the re-take, the typed provider query over the
  plain file at four workers, among them: the verdict is met.

## The `INSERT` parse is slower in both sittings, and the verdict does not see it

**`insert_run`'s plain parse leans slower warm in both**, which a test of one cell at a time passes: none of its cells
separates in the first sitting, five do in the re-take, where chance gives 0.29 of its 73. No other input's walls lean so
in both.

| Over the five-rep pairs of every worker count | First sitting | Re-take |
|---|---|---|
| Warm wall, median paired change | +2.05%, 30 of 40 slower | +3.08%, 37 of 40 slower |
| Warm user CPU | +1.46%, 33 of 40 | +2.86%, 38 of 40 |
| Cold wall, NVMe | +0.26%, 28 of 40 | +1.29%, 34 of 40 |
| Cold wall, SSD | +0.10%, 12 of 20 | +1.03%, 20 of 20 |
| Cold wall, HDD | -1.88%, 7 of 20 | -0.80%, 6 of 20 |

- **It is no added work**: the sittings' own two binaries run the parse in the same `instructions:u` to about one in
  100,000, at one worker and at four (`runs/p55.6-insert-count-20261219/`, `count.sh`, `count.txt`, the binaries beside
  them). Over those four reps a build the tree's cycles are 1.1% more at one worker and 0.4% fewer at four.
- **So code layout is the likely cause, and it is not shown**: the test is a sitting with every function aligned
  ([`../design/measurements.md`](../design/measurements.md), "The apparatus"), not taken, the rule asking it of a cell
  separating twice. The re-take is no second opinion on this: both sittings time one pair of files, so a layout they
  share repeats. Whether to take it is under STATUS's "Decisions worth another look".

## What is unread

- **`parallel-scan-throughput`'s `M404` sites are not renamed**: a `--baseline` sitting is no figure, so its next
  published sitting still owes them (`M406`).
- **Nothing reads a binding share over gzip or lz4**, whose windows fall under every share a figure states, nor over the
  fetched arm, every sitting here being local.
- **A default share's readers wait where a narrower share's do not**: `zstd-resident`'s four-reader legs take about a
  quarter less wall within 2% than at the default, on either allocator. No figure times that arrangement and nothing here
  names why.

## Negative results

- **A redirection's target is no word `contained.mounts` reads**: a container writing a file only a redirection names
  wants its directory mounted by name.
- **Three reps do not read a peak that turns on which decoders meet**: the `long` frame's three-reader cell sat 234 MiB
  inside its bill in the sitting and 149 MiB past it in one hand run of three (`runs/p55.6-readings/long.txt`).
