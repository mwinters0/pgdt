# P47.3 — the gate's sitting: notes

What P47's wrap inherits from the gate
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The gate"). The first sitting and its re-take stopped the fix on two cells
([`history/2026-12-06.md`](history/2026-12-06.md), "`47.3`: the gate stops the
fix"); `47.17` to `47.24` remedied them. This row's verdict is the second
sitting, on the remedied tree.

## The sitting

`cd scripts && uv run measure.py --alone --baseline db7f54c0 --figure
<every gate figure>`, `held-unit-join` added to the first sitting's list
(`47.20`'s notes). The tree is `4a3bb61e`, with only `docs/` uncommitted; the
baseline is `db7f54c0`, `47.5`'s parent. The tables and `raw.json` are in
`runs/measure-20261207T125453/`. Its launch, log and handoff are in
`runs/p47.3-gate-20261207-1300/`.

- **Clean**: exit 0, 2068 reps, no failure, no kill, and no answer digest or
  row count that disagreed. `--alone` marks it not publishable, so no table
  goes into `measurements.md`.
- **`builds.moved` names only P47's fix commits** for every figure: `47.5`,
  `47.6`, `47.7`, `47.8`, `47.9`, `47.10`, `47.11`, `47.13`, `47.14`, `47.18`,
  `47.22` and `47.24`. `nested-end-to-end` names seven of them.
- **`llc_balancing`'s knobs are `47.2`'s**: enabled, `aggr_tolerance=1`,
  `epoch_affinity_timeout=5`, `epoch_period=10`, `imb_pct=20`,
  `overaggr_pct=50`.

## The verdict

**`--separation` reads 169 cells, 0 slower, 0.70 expected by chance, and 84
faster.** No cell stops the fix, so no re-take, `--count-cells` or aligned
sitting is owed.

- **The first sitting's two stopped cells**:
  - `chunk-size`'s `control/parse-chunk-65536/warm` now separates faster:
    0.452–0.475 s against 0.673–0.726 s.
  - `backfill-reread`'s `insert_run/parse-backfill-1/warm-parallel` does not
    separate either way: 20.79–21.16 s against 21.03–21.57 s.
- **`KD207`'s clause holds, so `KD207` is struck.** The fix's warm unstated
  `COPY` cell in `parallel-scan-throughput` reads 0.203–0.207 s. Its column's
  serial row reads 0.423–0.428 s. Read as `held_to` reads a range, the cell is
  faster than that row's range.
  - The tree's reps settled at 4, 8, 8, 4 and 4. The baseline's settled at 4,
    2, 2, 1 and 2 and read 0.302–0.555 s.
  - The tree's walls hold within 0.004 s at both widths it settled at, so its
    width no longer spreads the cell.

## Every column read

- **Over all 169 cells the tree's median is 0.93× the baseline's**
  (geometric mean). The two highest ratios, `dynamic-filter-join`'s
  `clustered-rows` at 1.14× and `clustered-on` at 1.08×, are cells of 30 to
  37 ms, each inside the other leg's range; every other cell reads within
  1.03×, the cold HDD cells included.
- **The unstated cells against their best stated row**, which `held_to`
  holds one way, read as they did before P47.
  - The warm `COPY` cell reads 1.10× four workers' median, against the
    published figure's 1.65× two workers'.
  - The cold NVMe `COPY` cell settles at one in every rep and reads 1.13× four
    workers'.
  - The warm `INSERT` run settles at 16 in four reps and 24 in one, and reads
    1.60× 24's. Cold on the NVMe it reads 1.41×.
  - Each is the climb's rungs, or a step gaining under the margin, which
    D202 names as the margin's price. None is `KD207`'s.
- **`PROBE_MARGIN` stands**: every probed column's widest p90 at spans of
  four reads at or under 1.33×, the widest 1.21× on the HDD.
- **`held-unit-join`'s unstated tree leg settles at 2 in every rep**, against
  the baseline's 8 in four reps and 4 in one. Its wall is 0.15× the
  baseline's. Past width 2 the tree's join reads slower (`47.22`'s notes);
  `M357` attributes that, outside P47.
- **`chunk-size`, the neighbour the spec names (D10)**: the fix favours no
  other size.
  - Warm, 256 KiB to 8 MiB read within each other's ranges, the default
    1 MiB among them. Under the baseline 4 MiB read fastest.
  - Cold on the NVMe, 4 MiB reads under the default's range in 8 of 9 reps on
    both builds. The fix narrowed the gap, from 0.96× to 0.97× the default's
    median. 4 MiB reads at the `dd` floor on the tree's build and within 1% of
    it on the baseline's. So the gap is not the fix's, and no slice is asked
    for.

## The fix's build through `47.1`'s instrument

`--placement-recipe`, run as it prints, readings 1, 2, 3 and 5 as `47.2` read
them. The logs and their join are in `runs/placement-4a3bb61e/`. The run, its
log and what was read off it are in `runs/p47.3-placement-4a3bb61e/`:

- `analysis.txt` is `47.2`'s `analyze.py`, whose criteria were fixed before
  `47.2`'s logs existed.
- `widths.txt` (and `widths-ffc0654f.txt` for `47.2`'s logs) lists the widths
  each rep's climb read, from `widths.py`.
- `climb.txt` and `first_windows.txt` read each climbing window, from
  `climb.py` and `first_windows.py`.

The `introspect` build is the tree's, `4a3bb61e`, with the `KD207` marker's
comment removed and no code changed. It is an attribution and never a figure:
every event takes a process-wide lock.

- **Every reader's chunks off a local source are written and scanned by one
  thread.** That holds for the serial loop, a `COPY` piece, an `INSERT` run
  piece, the run read alone, the preamble and both replays: 100% of each,
  where `47.2` read none for the serial loop and a few percent for the pieces.
  - **The `.xz` input is the exception**: about half its `rows` chunks name
    another piece's decode, as `47.7`'s notes found (D15).
- **The crossing left is a thread moving between its read and its scan, not
  a hand-off.**
  - Warm `control` at two and at one width: none crossed.
  - Warm `control` stating no count: 0.3% crossed, under every
    `llc_balancing` state, against 31 to 41% at `47.2`.
  - `insert_run` stating no count: 2%, at 16 and 24 workers.
  - Cold on the NVMe: none.
  - `sql`'s replay: under 1% crossed and 14% moved, with half its buffers
    released in another L3. Neighbour (g), the pool's reuse, is still open
    and is the larger share now.
- **Slow windows are gone wherever the CPUs are not short.** Warm `COPY` at
  two reads one slow window a rep, its first. Stating no count, it reads 0 to
  4 at the primary threshold and none at the alternative one. Cold on the
  NVMe the few slow windows cross nothing, so they are the device's.
  - **Confined to two cores in one L3 at `--jobs 2`**, a third of the windows
    read slow with nothing crossing: two kept threads and the runtime share
    two CPUs.
- **The two-core pair still parts at `--jobs 2` without crossing.** `{0,1}`
  in one L3 reads faster than `{0,3}` across two in every rep, the gap
  narrower than at `47.2`. Chunks cross for 0.2% and buffers are released in
  the other L3 for 7.5%. Nothing here names the rest, and the pool's reuse
  is a candidate.
- **The climb, rep by rep.**
  - Warm `COPY` stating no count kept 8, 4 and 4, reaching 16 in eight of
    nine reps across the three `llc_balancing` arms. At `47.2` it kept 2, 2
    and 4, and 1 to 4 off and on.
  - With `llc_balancing` off and on, all six reps climbed the same path and
    kept 4, at pass rates whose ranges overlap. By `47.2`'s falsifier, the
    kernel's aggregation does not settle a pass on the fix's build.
  - Cold on the NVMe the climb kept 1 in every rep, as at `47.2`, the device
    bounding the read.
  - `insert_run` kept 2, 24 and 24, as at `47.2` (24, 2 and 24). The rep
    keeping 2 read eight 1.26× two, under the margin, and crossed nothing:
    D202's price on a run whose steps gain near the margin.
- **A climbing step's first `COPY` window still reads slow, though it
  hardly crosses.** On the fix's build it reads 0.47 to 0.93 of its width's
  later windows at 4, 8 and 16 workers, crossing nothing through eight and
  at most 7 of its 144 chunks at sixteen. A step back down to a kept width reads
  0.79 to 1.02. `insert_run`'s first windows read 0.76 to 1.01.
  - **Unattributed.** Candidates are the new readers' first reads, each a job
    of its own (`47.22`'s notes), and their buffers' first touch; nothing
    here separates them.
  - It lowers a climbing step's span. But the `COPY` block's stated rows from
    four to 24 workers read within 1.11× of each other in the gate, so the
    rung it moves is worth what the margin already concedes. No gate cell
    pays it beyond the unstated cell's 1.10× over four workers.

**D201 and D202's reopening does not fire** ([`../design/threading.md`](../design/threading.md),
"Open questions"). The climb's windows carry no crossing through eight
workers, and `llc_balancing` off and on climb alike, so the probe reads width
on the fix's build, not placement. What is left, the slow first window above,
is not placement, and no cell pays it. The climb still counts that window in
a step's span, which `M358` sets aside
([`history/2026-12-07.md`](history/2026-12-07.md), "Decisions reviewed:
`47.3`'s call").

## Negative results

- **No count and no aligned sitting was run**, because no cell separated
  slower. `47.23`'s `--count-cells` and `--aligned` have still not been used on
  a real gate sitting.
