# P8.15.1 — The probe's readings: notes

Slice 8.15.1 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 15,
after [`8.15`](roadmap-P8.15-probe-instrument-notes.md). **The instrument has
landed; the readings remain**: one sitting of

```sh
cd scripts && uv run measure.py --figure parallel-scan-throughput
```

at the commit carrying the instrument, re-taking the whole figure, folded into
`measurements.md`, "What a second scan worker buys, and where the plain path
stops", then the probe's margin and window set from its window table. The
sitting runs past an hour (the last one's runs alone summed to 40 minutes,
before three cold columns were added), so it launches detached per `CLAUDE.md`,
"Long-running processes", handed off per `.claude/skills/gosub/handoff.md`.
Every reading of the figure is re-keyed (below), so nothing of the
`f1f2862c` sitting is reused.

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

Written before the sitting (`.claude/skills/evidence/SKILL.md`, "Before
planning a slice whose deliverable is a reading"):

- **The rate probe cannot decide a column** if, at every span the table reads,
  its later-over-earlier p90 at a fixed width is not below the smallest gain a
  doubling buys there in the same sitting — the warm `COPY` column's one to
  two, the `INSERT` columns' on each device. No margin then separates a
  width's noise from a step's gain at that span, and row 15's signal is
  refuted for that column rather than tuned.
- **A drift along a pass reads as a widening's gain** where a span's p10 and
  p90 sit unevenly about one; the margin must then clear the p90 as read, not
  as a symmetric band, or a probe narrows where the drift runs the other way.
- **The window is bounded by the windows a block holds**: at 24 workers a
  3 GiB block is a few dozen windows (the table's count per rep says how
  many). A span the noise demands longer than a block holds at the width it
  probes cannot settle inside one block, which "the settled width carries
  across the pass" must then answer.
- **A device-bound column should read wider noise cold than warm** at the same
  width. If the cold `COPY` columns read no wider than the warm one, what they
  read is the parse's own variation, and the margin is set by the warm
  columns.

## Negative results

- **No figure is re-taken here**: a figure is taken from a commit, never from
  a tree carrying its own uncommitted apparatus.
- **`measurements.md`'s "no plain `COPY` split has been read on" the HDD stays
  true until the sitting**, whose cold HDD `COPY` column reads one; the fold-in
  amends it.
