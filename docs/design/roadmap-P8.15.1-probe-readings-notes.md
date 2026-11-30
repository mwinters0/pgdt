# P8.15.1 — The probe's readings: notes

Slice 8.15.1 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 15,
after [`8.15`](roadmap-P8.15-probe-instrument-notes.md). The instrument
landed at `8fec6d01`; the readings are one sitting of

```sh
cd scripts && uv run measure.py --figure parallel-scan-throughput
```

at that commit, re-taking the whole figure, folded into `measurements.md`,
"What a second scan worker buys, and where the plain path stops", which holds
every number below and what each is not attributed to; the probe's margin and
window are set from its window table (below).

## What the instrument is

- **Every plain `parse` leg runs under `PGDT_LOG=pgdt::probe=debug`**
  (`parsing.PROBE_ENV`, `parallel.PROBED_INPUTS`): `control` and
  `insert_run`, warm at every `PARALLEL_JOBS` count and cold at
  `PARALLEL_COLD_JOBS`. The `.xz` and provider legs run without it. The
  environment is part of each reading's key (`RunSpec.env`), so every
  probed leg is a new reading.
- **Each rep's windows are kept** (`Session.windows`, `raw.json`'s
  `windows`): one list per accepted rep, a serial rep's empty, read off
  stderr by `parsing.parse_windows`, which refuses a `scan window` line
  missing a field. `--render` reads them back.
- **Every run is held to its probe** (`parallel.probe_problems`): a rep above
  one worker must say windows, each at its `--jobs` and of its input's shape,
  and a serial rep none, or the figure refuses.
- **Three cold `COPY` `parse` columns**, `control` on the NVMe, the SATA SSD
  (the input cache in place) and the HDD, each beside its own `dd` floor: past
  every floor at one worker, read for their windows on a device-bound read,
  not for a gain (`measurements.md`, "Scan throughput by input shape"). The
  HDD and NVMe copies of `control` are staged by the sitting.
- **The window table** (`parallel.window_table`), under the floors: per
  probed column and width above one, the windows counted with each block's
  opening and closing ones set apart, a rep's sequence cut at each closing
  window (`parallel._blocks`); over the rest, a block's steady windows, the
  median window and rate and each window's rate against its rep's median at
  p10–p90; each opening window's rate against that median, p10–p90, in a
  column of its own; and for spans of 1, 2 and 4 consecutive steady windows
  (`PROBE_SPANS`) each span's rate over the one before it in its block, later
  over earlier, at p10 and p90, no span pairing two blocks.

Checked against `pgdt`'s own status output: a contained debug build's `parse
--jobs 2` of a fixture under `PROBE_ENV` printed six `scan window` lines, all
six read by `parse_windows`. A dry run renders every table.

## What would falsify what `8.15.2` expects

Each criterion was written before the sitting
(`.claude/skills/evidence/SKILL.md`, "Before planning a slice whose
deliverable is a reading"); what the sitting read against it:

- **The rate probe cannot decide a column** if, at every span the table reads,
  its later-over-earlier p90 at a fixed width is not below the smallest gain
  a doubling buys there in the same sitting. **No column is refuted on its
  own noise**: every column that gains — warm `COPY` from one to two, warm
  `INSERT`, and the run cold on the NVMe and the SATA SSD — reads its widest
  p90, at any width and span, below its smallest doubling gain. On the HDD no
  doubling gains, so the question there is a margin clearing its noise.
- **A drift along a pass reads as a widening's gain** where a span's p10 and
  p90 sit unevenly about one. **The upper tail is the wider** where the noise
  is widest, on the HDD and warm `COPY` at four workers, so the margin clears
  the p90 as read, not a band symmetric about one.
- **The window is bounded by the windows a block holds**: at twenty-four
  workers a 3 GiB block holds enough steady windows for three spans of four,
  so a step narrower inside one block fits there and a step either way at
  every narrower width.
- **A device-bound column should read wider noise cold than warm.** It does
  on the HDD and on the NVMe at two workers, not on the SATA SSD, whose
  `COPY` column is the steadiest of any; and the widest of every column is
  warm `COPY` at four workers, whose windows wander in level within a pass,
  unattributed. So neither the warm nor the cold columns alone set the
  margin: the widest as read does.

## The margin and the window

- **The window is four windows**, the widest span the table reads: every cold
  column's p90 is at or near its narrowest there, the HDD's narrowing with
  each span, and a block at the widest width holds three.
- **The margin is the widest later-over-earlier p90 the window table reads at
  spans of four, over every probed column and width** (`measurements.md`,
  "What a second scan worker buys, and where the plain path stops", "What
  the probe's windows read"): warm `COPY` at four workers. A wider span is
  kept only where its rate over the narrower span's passes it.
- **The climb sets each step against the width it kept, and passes once
  through a step under the margin that is no loss past it.** The SATA SSD's
  run gains under the margin at two and past it at four, the shape
  2026-11-29 refused to probe `.xz` for, so a climb stopping at its first
  step short of the margin holds it at one, and no margin clearing the noise
  as read takes it at two. Read against the cells, that climb settles every
  probed column where its wall clock does: the SATA SSD's run at four, the
  HDD's columns and the NVMe's cold `COPY` block at one, warm `COPY` at two,
  the `INSERT` runs widest. A false widening must beat the step's own loss
  as well as the noise, the HDD's at two and warm `COPY`'s from two to four
  among them, so the margin stands as read
  ([2026-11-30](../status/history/2026-11-30.md), "Decisions reviewed: the
  probe's climb").

## What `8.15.2` inherits

- **A window's rate ranks the widths as the pass's wall clock does** in every
  probed column, so the probe measures what it decides.
- **A block's opening window reads slow on a warm `COPY` block**, and on it at
  two workers the windows after it read below their rep's median for several
  more (read off `raw.json`'s windows; no table renders it). A run's opening
  window reads at its rep's level. Whether the probe discounts more than the
  opening window is `8.15.2`'s.
- **No window has been read at one worker**: a serial rep says none, so the
  probe's first step, two against one, is set against noise read at two.
- **Warm, a run read at twenty-four workers is faster than the NVMe's floor**,
  and at four, the optimization baseline, well under it: `KD9`'s residual, a
  run's cost a byte, is a property of the count an allocation affords.
- **Four readers draw a `COPY` block off the NVMe faster than one `dd`**, a
  step to two losing before four gains under the margin, so the probe holds a
  plain `COPY` block at one there, and that meets the target: the floor is
  one sequential reader's, which one worker reads at.

## The sitting

`runs/parallel-scan-throughput-p8.15.1-20261130-1649/` (its log, wrapper and
`HANDOFF.md`), its tables and `raw.json`, every rep's windows among them, in
`runs/measure-20261130T164938/`. Exit 0: 310 reps, every one passed the
contention gate, none discarded, censored or killed, every probed rep's
windows held to its `--jobs`, every `parse` row running the readers it
asked for, and every provider cell answering one digest.

## Negative results

- **No crate code moved**: the `KD9` marker's text alone, to what the sitting
  read.
- **No span longer than four is rendered** (`PROBE_SPANS`), so whether a
  longer window narrows the HDD's noise under the SATA SSD's gain is unread
  by any table.
