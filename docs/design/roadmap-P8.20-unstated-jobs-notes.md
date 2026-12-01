# P8.20 — An unstated `--jobs` read on every device: notes

Slice 8.20 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 20,
after [`8.15.3`](roadmap-P8.15.3-probe-status-notes.md), whose status lines
it reads. The instrument, amended to row 20 as re-grilled
([2026-12-01](../status/history/2026-12-01.md), "Decisions reviewed: how an
unstated cell is held to its column"), and the sitting taken from it at
`90197d5b`, folded into [`measurements.md`](measurements.md), "What a second
scan worker buys, and where the plain path stops", which holds every number
below.

## What landed

- **`shapes.PARALLEL_UNSTATED`**: a `parse-jobs-<n>` row's argv less its
  `--jobs`, the allowance kept, exempt from stating a count by name
  (`_UNSTATED_JOBS`) and held to stating the allowance and no count
  (`unstated_jobs_problems`); `stated_threads` leaves it unpinned.
- **One unstated row in each `parse` column** of `parallel-scan-throughput`
  (`parallel._unstated_specs`), warm and cold on the NVMe, the SATA SSD and
  the HDD, `INSERT` and `COPY`, and the `.xz` column's warm one; each run
  under `PGDT_LOG=pgdt::probe=debug`.
- **What a probed pass said it chose, kept per rep**:
  `parsing.parse_probe_status` reads `scan arrangement ceiling=` and the last
  `scan complete`'s `copy_width=` and `insert_width=`; `Session.statuses`
  keeps one dict a rep beside `windows`, in `raw.json` and `--render`.
- **Each unstated run held to the default** (`parallel.unstated_problems`): a
  plain rep says its ceiling and its shape's settled width, no wider, its
  windows of its shape and none past the ceiling; a compressed rep says
  neither. A failure refuses the figure.
- **Each unstated cell held one way to its column's best stated row**
  (`parallel.held_to`), every column's alike, the HDD's included: within
  that row's range of reps, faster than it (said, unbolded, no verdict), or
  **slower** than it, bolded with by how much, the one verdict against the
  default; never refusing. Said in the cell beside the ceiling and each
  rep's settled width, or the `.xz`'s recommended count.
- **The NVMe's cold `INSERT` `parse` column read at every `PARALLEL_JOBS`
  count** (`parallel.PARALLEL_COLD_EVERY_COUNT`, `cold_jobs`), the other
  cold columns at `PARALLEL_COLD_JOBS`, so that column's best stated row is
  a width the probe can reach; its rows above eight carry the reader cap's
  annotation as a warm plain column's do, should `PARSE_READER_CAP` name
  `insert_run`.

## What the sitting read

- **Where the device bounds the read, the default reads within its column's
  best stated row**: the SATA SSD's run settles at four and both HDD
  columns at one, a run's twice at two; the `.xz` row reads its recommended
  count. The SATA SSD's `COPY` cell is bolded at the floor, its median a hair
  over one worker's slowest rep.
- **Where the parse bounds it, the default reads slower than its best
  stated row**, warm and cold on the NVMe, both shapes, `KD207`: a run's probe
  settles at sixteen, the climb's narrow rungs and the refused step to the
  ceiling accounting its cell; a `COPY` block's settles at one in most reps,
  two's first span reading no faster than one's.
- **`KD9` narrows to a run's cost a byte, `(c)`**: the NVMe's cold `INSERT`
  column's best stated row is the ceiling, short of the floor, so no count
  this machine affords reads a run cold as fast as the NVMe delivers it.
- **`PROBE_MARGIN` and `PROBE_SPAN` stand**, judged by this figure as row 15
  says: every column's widest p90 reads under the margin, which now says it
  is set over that p90; STATUS's "Decisions worth another look" holds the
  call, beside `KD207`'s being left unowned.

## What the wrap inherits

- **`8.20` was P8's last open row**: the wrap follows, unless the maintainer
  admits a slice owning `KD207` first.
- **The climb at one is priced**, which `8.15.2`'s notes left unpriced: a
  pass at one reads its windows slower than the serial row warm and about
  as fast cold, the device hiding the fold.
- **The SATA SSD's run may gain past four**: its probe read eight and
  sixteen gaining under the margin over four, and no stated cold row there
  reads past four.
- **The ceiling is the container's CPUs, cut to what the budget seats**: no
  measurement container states `--cpus`, so every plain unstated row probed
  up to this machine's 24 threads.
- **A dump of one shape climbs once**: `control` holds `COPY` blocks and
  `insert_run` one run, so no column prices the second climb a dump mixing
  both pays, nor a later block entered at the width carried
  (`8.15.5`'s notes, "What `8.15.4` inherits").
- **The sitting**: `runs/measure-20261201T062831/` (`tables.md`,
  `raw.json`, every rep's windows and statuses) and its launch,
  `runs/parallel-scan-throughput-p8.20-20261201-0618/`.

## Negative results

- **The `.xz` unstated row runs under `PGDT_LOG` where its stated rows do
  not**, so its run can be held to saying no ceiling; the filter adds a
  `debug` callsite a window and no line at `info`.
- **No `--count-pair` taken**: the code the slice changed is the harness's
  and a comment's, and the one figure taken is `parallel-scan-throughput`.
- **No `PARALLEL_COLD_JOBS` row reads the SATA SSD or the HDD past four**:
  the regime test admits none there, so those columns' best stated rows are
  the axis's, and the unstated cells are held to them.
