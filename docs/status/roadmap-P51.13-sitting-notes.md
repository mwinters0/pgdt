# P51.13 — The phase's sitting: notes

**No reading is taken yet.** What the sitting needed of the harness is in: `gzip-first-pass`'s reach leg files its
readings under a key that says "reach" (`leg_binaries.GZPASS_REACH_BINARY`), a stored sitting being read back by it.
The old key's sittings are no longer rendered, and this one's table replaces the last of them.

## Taking it

On `cid`, from a commit with nothing uncommitted under a figure's paths. It takes about eight and a quarter hours by
the logs of P56's and P50's sittings, just past the cutoff `gosub` ends its session at, the job going on:

```sh
bash runs/cid/51.13-sitting/launch.sh pgdt-51-13 run.sh
```

- **It is a system unit** because an agent's session has a `/var/tmp` of its own, in which the cold NVMe area does not
  exist. A unit's `/tmp` is the machine's, so no `TMPDIR` is owed for the generated inputs.
- **Three sittings, back to back**, each with its log beside the script: `aa.log`, `first-parse-readers` with this
  commit as both builds; `publish.log`, 22 figures against `4a9aa2d5`, whose tree's arm publishes; and `alone.log`, the
  six that share a reading, whose tables wait for a sweep. `exit_status` is their three codes.
- **The A/A is owed** because no two-build sitting has timed `first-parse-readers`
  ([`measurements.md`](../design/measurements.md), "The apparatus"). It says whether that figure's reps are
  exchangeable and prices nothing.
- **A smoke passed, on both builds, one rep a leg** (`smoke.sh`, `smoke.log`, beside the script): `gzip-resident`,
  `gzip-first-pass` with its renamed leg, `backfill-reread`, `held-unit-join`, `archive-entries` and
  `first-parse-readers`; and `parallel-scan-throughput` on the tree alone (`smoke-parallel.log`). `4a9aa2d5` runs every
  command it was asked, so none goes by `--tree-alone`. Its numbers were read by nobody. `zstd-resident`'s and
  `parallel-peak-rss`'s legs were not in it.

**The figures are the arc's rule's** ([`roadmap.md`](../design/roadmap.md), "The archive arc"): of the 33 a gate over
`4a9aa2d5..` takes, the 22 whose last two-build sitting ran fifteen minutes or less (`times.py`, beside the script,
sums each), and the six the spec names. Left to P53's: `long-line-resident`, past the cut; `reserve`, `xzseek-checks`
and `xzseek-decoder-reuse`, which no two-build sitting has timed; and `xz-decode-scaling`, none of whose legs runs
`pgdt`, so two builds of it differ in nothing.

## What the reading owes

The cells the arc's rule names, each beside what P50's sitting read there
(`runs/p50.13-sitting-20261225-1412/READING.md`, its `columns.py` printing every column by arm), and the spec's
must-pass lines ("What is checked"). The range holds P56, P50 and P51, so a slower cell is not P51's by being here. It
settles none.

- **"Twenty-four no worse a worker" is no cell**: it is the figure's 24-job rows across the two builds
  ([51.1](roadmap-P51.1-before-notes.md)).
- **The gzip archive at four jobs is level with its twin by a coincidence**, and a faster dump reads it slower
  ([51.12](roadmap-P51.12-trigger-notes.md)).
- **Over `control_xz` at 24 jobs the tree runs 23 readers and the baseline 24** ([2026-12-30](history/2026-12-30.md),
  "`M465` landed: the readers a parse of `control_xz` runs at 24 jobs").
- **The laps are cut otherwise than the tables on file**: a block's opening lap holds the pieces it was entered by, so
  that column reads slower by the ramp ([51.4](roadmap-P51.4-ramp-notes.md),
  [51.4.1](roadmap-P51.4.1-stated-end-notes.md)). `PROBE_MARGIN` is judged off this table ("D202").
- **A gathering cell past `MEMORY_UNPOOLED_BOUND`** is read against that run's own `statistics held` line, which the
  sitting keeps nowhere ([51.1](roadmap-P51.1-before-notes.md)); peaks of two builds differ by some 8 MiB of the
  binary's own pages ([51.10.4](roadmap-P51.10.4-short-stream-notes.md)).
- **With the tables**: `measurements.md`'s hand prose of a first pass's bill and of heaptrack's account of it
  ([2026-12-30](history/2026-12-30.md), "`measurements.md`'s prose"); the `.xz` column to P58's inbox, as the reading
  "D2"'s `Reopens` asks for; and P53's inbox, "Seven gated figures P50's sitting did not take".
