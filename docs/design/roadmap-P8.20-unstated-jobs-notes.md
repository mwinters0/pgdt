# P8.20 — An unstated `--jobs` read on every device: notes

Slice 8.20 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 20,
after [`8.15.3`](roadmap-P8.15.3-probe-status-notes.md), whose status lines
it reads. This round landed the instrument; the sitting remains.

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
- **Each unstated cell held to its column** (`parallel.held_to`): its median
  within the range of the column's best stated row, the HDD's within its
  one-worker row's, said in the cell with the ceiling and each rep's settled
  width, or the `.xz`'s recommended count; outside its range the cell says so
  and by how much, never refusing.

## What the sitting inherits

- **The readings remain**: `cd scripts && uv run measure.py --figure
  parallel-scan-throughput`, on a commit carrying this round, on the
  maintainer's quiet machine as `8.17`'s were, long enough to hand off per
  `gosub`. `KD9`'s narrowing is read off the `unstated` row, and the box is
  ticked with it.
- **The ceiling is the container's CPUs, cut to what the budget seats**: no
  measurement container states `--cpus`, so a plain unstated row probes up
  to at most this machine's 24 threads, and each cell says the ceiling its
  run said rather than assuming it.
- **A dump of one shape climbs once**: `control` holds `COPY` blocks and
  `insert_run` one run, so no column prices the second climb a dump mixing
  both pays (`8.15.5`'s notes, "What `8.15.4` inherits").

## Negative results

- **The `.xz` unstated row runs under `PGDT_LOG` where its stated rows do
  not**, so its run can be held to saying no ceiling; the filter adds a
  `debug` callsite a window and no line at `info`.
- **No figure is re-taken and no `--count-pair` taken**: the change is the
  harness's.
