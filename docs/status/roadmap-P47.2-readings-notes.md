# P47.2 — the readings: notes

What the fix's grilling inherits from the six readings
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"What is read first"). All six are read; reading 6, the gate's figures before
the fix, is two sittings.

## Where the readings are

Readings 1 to 5 and reading 6's first sitting are at `ffc0654f`, the commit
`47.1` landed. Its second sitting is at `e68f3db6`, whose only changes past
`ffc0654f` are under `docs/`, so it moves no declared path and its timed binary
is the first sitting's. Reading 6 is `ffc0654f`'s.

- **Readings 1, 2, 3 and 5** come from `measure.py --placement-recipe` as it
  prints, on the instrument build. The logs and their join (`joined.txt`) are
  in `runs/placement-ffc0654f/`.
- **Reading 4** is in `runs/p47.2-readings/fused/`. Its prototype is
  `runs/p47.2-readings/fused.patch`, built with `introspect` into
  `/mnt/ssd/fedora/scratch/pgdump_query/alloc-builds/image/p47.2-fused/`. That
  build is deletable: applying the patch to `ffc0654f` and building in the image
  remakes it.
- **The run** is `runs/p47.2-readings/run.sh`, readings 1 to 5 in one transient
  system unit, with its log beside it.
- **The verdicts** are in `runs/p47.2-readings/analysis.txt`, made by
  `analyze.py` beside it. That script fixed each falsifier's mechanical form
  before any log existed:
  - **slow** means a window under two-thirds of its run's median at its shape
    and width;
  - **alike** means the two arms' per-rep pass rates overlap in range;
  - a window closing its block counts as neither slow nor settled.
- **Reading 6, the gate's figures before the fix**, is two `--alone` sittings, each with
  its `tables.md` and `raw.json`, together every figure "The gate" holds:
  - `runs/measure-20261204T073807/`: `scan-throughput-cold`, `-warm`, `-nvme`,
    `chunk-size` and `parallel-scan-throughput`, the provider's columns
    included. Its launch and log are `runs/p47.2-baseline/`.
  - `runs/measure-20261204T173346/`: the six replay figures,
    `dynamic-filter-join` and `-topk`, `projection-widths`, `predicate-terms`,
    `statistics-pruning` and `nested-end-to-end`. Its launch, log and handoff
    are `runs/p47.2-replay-baseline-20261204-1735/`.

  `--alone` is what the gate's sitting must state too: the harness refuses the
  first five without it (`runs/p47.2-baseline/refused-without-alone.log`),
  `scan-throughput-warm` and `nested-end-to-end` each sharing a reading with
  the other and `allocator`. No figure in either sitting borrows a reading, so
  the flag changes nothing measured and marks the tables not publishable. Both
  sittings are clean, with no failure, no kill and no disagreeing digest or row
  count, under one `mimalloc` build and glibc. Their `raw.json`s record the same
  `llc_balancing` knobs, enabled, and the same cpufreq state, and the gate must
  match that `llc_balancing` state.

**Every pass rate below comes from an `introspect` build.** Each event takes a
process-wide lock, so a rate is an attribution and never a figure, and none
is set beside reading 6's walls. The prototype and the unpatched instrument
build are both built from `ffc0654f`, the prototype with its patch, so only
that patch differs between them. That makes them comparable
as attributions. The gate (`47.3`) is what prices the fix.

## What each reading says

- **Reading 1: the crossing stands.** The cells are the unconfined warm
  `control` at `--jobs 2` and unstated, and the cold-NVMe `control`. In each,
  a slow window's chunks are read and scanned in different L3s far more often
  than a settled window's chunks are. The warm `insert_run` and `control_xz`
  have no slow window at either count, so they neither refute nor support it.
  Their chunks still cross often unstated, but the parse or the decode there
  outweighs it.
  - **The settled windows carry crossing too**: a large share of their chunks
    unstated, and more with `llc_balancing` off. So crossing is not sufficient
    for a window to read slow against its run's median. A run whose every
    window crosses sets a median that already pays for it. The fair
    comparison is pass rate against the prototype (reading 4), not slow
    windows against settled ones.
  - **The serial loop's reader and its runtime thread share an L3 for nearly
    every chunk**, although they are never one thread. That answers the open
    question of why `--jobs 1` reads alike confined or not
    ([`../design/threading.md`](../design/threading.md), "Open questions").
    Why they share one is not read.
- **Reading 2: split by count.**
  - **At a stated `--jobs 2`, which holds the width, the two-core pair does
    not read alike.** `{0,1}` in one L3 is clearly faster than `{0,3}` across
    two, with no overlap. Its chunks never cross, and the two-L3 arm's
    cross for over a quarter of them. So the domain count stands as a cause,
    on the crossing counts: the pass-rate gap is no wider than the drift
    within a sitting below, so it adds nothing.
  - **Unstated, the pair's arms overlap**, and by the mechanical criterion that
    refutes it. But the climb kept width 1 in five of the six reps, and the
    one rep at width 2 is the one-L3 arm's fastest. So the unstated comparison
    is mostly between widths, not between domains.
  - **The six-CPU pair** also overlaps at `--jobs 2`, by one rep. Unstated, its
    one-L3 arm is faster, but the arms settled at different widths.
- **Reading 3: not read.** Whether aggregation settles a pass is unanswered.
  - **Two arms of one configuration do not overlap.** Reading 1's unstated
    `control` and reading 3's "on" arm are the same build, input, knobs and
    sitting, an hour apart in `run.sh`, and their pass rates are disjoint
    (`analysis.txt`). So within one sitting a configuration's spread is wider
    than its three reps' range, and "alike" by overlapping ranges cannot
    separate a configuration from drift. The "off" arm overlaps both.
  - Nothing in the fix rests on it: the kernel's aggregation is an
    experiment's arm, never a remedy
    ([`../design/threading.md`](../design/threading.md), "Controlling
    placement", (d)).
  - With it on, fewer chunks cross. The width the climb kept varies from rep
    to rep in both states, and across readings 1 and 3, so one rep's climb
    says little.
  - Every run left the knob as it found it, on.
- **Reading 4: the direction stands warm.** In the prototype a piece's
  positioned read and its scan run on one kept blocking thread, with the draw
  between them on the runtime thread as before.
  - **Every windowed chunk is read and scanned on one thread**, and nearly
    none crosses. Warm, slow windows are gone at both counts.
  - **Unstated, the climb keeps a width at least as wide as the baseline's in
    every rep**, and the pass beats every unconfined baseline `control` run.
  - **On the cold NVMe**, the climb keeps width 1 in both builds. A few slow
    windows remain in both builds, and none of the prototype's crosses, so
    those are the device's.
  - **The buffer's releasing CPU still crosses an L3 for a fifth of its
    chunks unstated**: the pool's reuse, neighbour (g) of "Controlling
    placement". A minority of chunks are moved, their thread changing domain
    between its read and its scan, most likely while parked on the draw.
- **Reading 5: `sql`'s replay crosses and `pgdt query`'s barely does.** Under
  `sql`'s multi-thread runtime most replay chunks cross. Under `pgdt query`'s
  `current_thread` runtime most stay in one L3, and its typed decode runs far
  below the scan's rate. So the fix reaches the provider's replay, and the
  provider's columns in `parallel-scan-throughput` belong to the gate (the
  baseline already takes them). Whether `pgdt query`'s replay is worth
  changing is the grilling's call. It costs nothing to leave, and it is the
  same code path.
- **Reading 6: `KD207` stands before the fix.** The warm unstated `COPY`
  cell reads slower than its column's serial row, settling at a different
  width from rep to rep, and its reps spread wider than any other warm
  cell's. So for that cell the gate's `KD207` clause, within the serial row's
  range, binds where "not slower than before" barely does. Every other
  unstated plain-file cell also reads slower than its column's best stated
  row, the device-bound ones by a hair. Every probed column reads at or under `PROBE_MARGIN`. In
  the replay figures every column reads as its figure says it should: each
  filter and each statistic skips what its row says, and the rows that can
  narrow nothing read alike in both legs. One slow rep widens two cells'
  ranges, `nested-end-to-end`'s composite `strings` leg and `predicate-terms`'
  five terms on the first column.

## What the fix's grilling inherits

- **The mapping pass's `COPY` piece is the shape reading 4 settles.** The
  prototype fused only that piece (`interior.rs`, `scan_partition`), over the
  local source, through a synchronous read the source hands out
  (`blocking_reader` in the patch).
  - **Not fused**: the `INSERT` run piece, whose read is inside
    `pgdt-dump`'s `ChunkedRunPiece::read_chunk` with its draw; the serial
    loop; the compressed sources; and the replay. A draw that parks and
    re-reads goes through the async path.
  - **One blocking thread a piece, kept for the piece's life**, is how the
    prototype holds read and scan together with the draw between them. That
    thread blocks between jobs while the draw runs.
- **`insert_run` and `control_xz` show no slow window at either count**, so
  reading 1 gives no evidence that their pieces need fusing. Their crossing is
  real, and their rate is the parse's or the decode's.
- **The pool's reuse crosses domains even fused.** Neighbour (g) stays open,
  and it is secondary.
- **The climb chooses differently from rep to rep in every unconfined cell**,
  with or without `llc_balancing`, which bears on D201 and D202's reopening
  ("Does the probe measure placement rather than width?"). The prototype's
  wider climb suggests that the crossing is what held the width down, but no
  reading separates the two.
- **The two sittings are the record the fix's grilling read**: every figure
  "The gate" names
  ([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md)),
  at `ffc0654f`'s declared paths. They are not what the gate compares against:
  the gate's sitting times its own baseline leg beside the fix
  ([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
  "The gate").
- **A gate held to another sitting's range fails a fix that changes
  nothing.** Read as `held_to` reads a range, a median at or under the other
  sitting's slowest rep, an unchanged build's cell fails when half its reps
  land above every old one, even with reps exchangeable across sittings: one
  chance in five at three reps, one in twelve at five, one in thirty-three to
  one in eleven at six, about ten of the baseline's 157 cells, which hold 3,
  5, 6 or 9 reps. Reading 3's two same-configuration arms show reps are not
  exchangeable even within a sitting, which only raises it. Arithmetic on the
  rep counts, nothing measured.
