# P8.23 — A probed pass no slower than the serial one: notes

Slice 8.23 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 23,
after [`8.20`](roadmap-P8.20-unstated-jobs-notes.md), whose sitting found
`KD207`. **Landed: the attribution, no code.** What it found refutes the
premise the rest of the row was written on, so the box stays open and the
rest waits on STATUS's "Decisions worth another look"
([2026-12-01](../status/history/2026-12-01.md), "`8.23`: the attribution,
and the row's premise refuted").

## The reading

**Taken at `ac82d522`**, a clean tree: the profiling build of
`measure.py --profile-recipe`'s step 1 (`runs/p8.23-profiling-build.log`),
and `pgdt parse` over the warm `control` input as `parallel-scan-throughput`'s
plain `parse` leg runs it — the same allowance and statistics level, under
`PGDT_LOG=pgdt::probe=debug` — at `--jobs 1`, `2`, `4` and stating none,
several reps each, each in `perf record -k mono --sample-cpu` of user cycles,
in `scripts/contained.py`'s container. `runs/p8.23-placement/` holds every
recording, log and the realtime offset that places each sample in its probe
window; `placement.py` there joins the two, and `summary.txt` holds every
number the bullets below read. A profile is read for proportions: none of
them is a figure.

**The intervention**: the same runs inside `taskset -c 0-2,12-14`, the CPUs
sharing one of the machine's four L3 caches, and `--jobs 1` with and without
it (`runs/p8.23-placement/*-c*.log`, `1-u*.log`).

## What it found

- **A slow window is the scan's first pass over its chunks**: its user
  cycles a byte, nearly all the line search (`memchr`), run about four times
  their settled cost while every other frame's stay put. Nothing in the
  dispatch, the fold or the probe changes between a slow window and a fast
  one.
- **It happens while the pass's threads are spread over several L3
  domains**: at a pass's opening, at every width — the `--jobs 2` rows of
  `8.20`'s sitting open the same way, a stretch of windows at one worker's
  rate before the rest at the width's — and after a width change, which
  moves the reads and scans onto blocking threads elsewhere. The climb reads
  one and two inside that stretch, so two loses to one there.
- **Confined to one L3's CPUs, none of it appears**: `--jobs 2` reads no slow
  opening, width-one windows read at the serial scanner's rate, and a parse
  stating no `--jobs` climbs to four and scans the file in under half its
  unconfined time. `--jobs 1` reads alike either way: the serial loop's two
  threads stay together.
- **What the reading does not see is the reading thread**: the copy into a
  chunk is kernel time, which `perf_event_paranoid` 2 leaves unsampled. That a
  chunk is scanned outside the L3 its read wrote it into is the account the
  intervention supports, not a placement observed read by read.

## What it refutes

- **`KD207`'s term**: a pass at one reading its windows slower than the
  serial scanner for the fold the serial scanner does not pay. Confined, the
  same windows, fold and all, read at the serial rate; the fold is not what
  the unstated `COPY` cell pays.
- **The width change as the cause of two's slow first span**: a stated two,
  which never changes width, opens slow too.
- **Skipping a width's first windows**, which the row's "which the climb
  counts as steady" invites: the slow stretch runs to dozens of windows,
  more than a span, and at a pass's opening it covers the width it is
  entered at too.

## What the rest of the row inherits

- **The row's remaining clauses wait on STATUS's "Decisions worth another
  look"**: "width one read as the serial scanner reads it" stood on the
  refuted term, and "what it finds is fixed" is a change to where a read's
  bytes are scanned, which reaches the source trait.
- **`measurements.md`'s "What holds it from two is unattributed"**, of the
  plain warm `COPY` `parse` column, now names this reading: the stop by two is
  the same placement, the confined runs reading past it.
- **The re-take is still the row's**, shared with `M327`'s reading of the
  plain provider on the HDD ([2026-12-01](../status/history/2026-12-01.md),
  "`M327`: the HDD provider column, its readings outstanding").

## Negative results

- **`perf`'s context-switch and migration events record nothing here**:
  without kernel sampling they carry no samples, so a thread's CPU is known
  only from its user samples.
- **No `--count-pair` and no figure**: the slice changed no code, and the
  reading is a profile.
