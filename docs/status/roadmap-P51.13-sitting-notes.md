# P51.13 — The phase's sitting: notes

**The reading is `runs/cid/51.13-sitting/READING.md`, which names each cell and settles none.** Three sittings of one
commit, `d388501e`, each run good: `first-parse-readers` against itself, no cell separating; 22 figures against
`4a9aa2d5`, whose tables are [`measurements.md`](../design/measurements.md)'s; and the six that share a reading, whose
tables wait for a sweep.

## What 51.14 has before it

- **Two must-pass lines are missed.** A plain dump's metadata-level `parse` is slower warm from eight jobs up; and a
  zstd archive's metadata-level first parse is slower than before P56 by what it was at P50, where it was accepted.
- **The plain cells are one cause, 51.3's fold**, by hand and no figure (`plain-ladder/` in that directory: the builds
  earlier slices left, in rotation). All of the rise is system time, the copy off tmpfs. The ramp is not in it, and why
  the copy costs more is unattributed: a kernel-side profile would say, which `perf_event_paranoid` refuses here. It
  does not show where rows are gathered, cold, or with no `--jobs`.
- **The arrays' typed query, the many-block parse and the unmatched query run no more instructions** than the baseline's
  (`instructions/`), so a rework of code would find nothing to take out of them.
- **`held-unit-join`'s unstated leg is just under the 5% line and in no earlier sitting**, all user time, unattributed.
- **The archive's two cells past four jobs at the data level read as they were accepted** at P51's grilling.

## What the next readers inherit

- **`READING.md`'s scripts take a run directory**: `beside.py` sets a sitting's cells beside earlier ones',
  `plain_laps.py` splits a plain `parse` into its opening lap, its steady ones and the rest, `stale_prose.py` lists the
  hand paragraphs quoting a number a fold took out of a table, and `fold.py` folds, keeping hand paragraphs by itself.
- **`PROBE_MARGIN` stands by 0.01×**, the HDD's `COPY` block at two workers nearest it ("D202"). A sitting reading that
  column over it owes the margin its re-read.
- **"D93"'s `Reopens` is read as not met**, though one slow rep of the default leg took its range past the rows leg's
  median: the rows leg is slower in every pair, and its highest rep is outside.
- **A sitting of this size is a system unit's** (`launch.sh`): an agent's session has a `/var/tmp` of its own, in which
  the cold NVMe area does not exist.
- **Left to P53's sitting**: [`roadmap-P53-archive-reach-inbox.md`](../design/roadmap-P53-archive-reach-inbox.md), "Four
  gated figures no sitting of the arc has taken since P56's"; and `xz-decode-scaling`, none of whose legs runs `pgdt`,
  so two builds of it differ in nothing. The `.xz` column is P58's inbox's.
