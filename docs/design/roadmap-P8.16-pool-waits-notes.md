# P8.16 — The four-worker ceiling attributed: notes

Slice 8.16 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 16. The
instrument landed at `f210427d` and its count was read on that commit by
`cd scripts && uv run measure.py --slot-recipe`, run as printed: every report
and log in `runs/p8.16-slots-20261128/` (`recipe.sh` the sequence, `run.log`
its trace, `commit` the commit, `table.txt` every report's `slots_chunk_*`
lines and `scan arrangement` line as `tabulate.py` reads them). The round stops on the count; whether a
chunk pool seats what its arrangement bills is the maintainer's, under
STATUS's "Decisions worth another look".

## What `8.17` and `8.15` inherit

- **The warm `INSERT` column's flat rows past four are the chunk pool's**
  (`KD202`): at eight readers the mean of acquisitions standing waiting is
  near the readers past the pool's slots, and at two and four nothing
  waits. The numbers and what is left unattributed are `measurements.md`,
  "What a second scan worker buys, and where the plain path stops", beside
  the figure they attribute.
- **What keeps four workers short of 4× is not the pool**, nothing waiting
  there; the window barrier (`interior/run.rs`, `read_run`) is the candidate
  the code names, and no reading separates it.
- **A count `8.17` admits on a device moves with the ceiling**: a plain
  `parse` above four readers is held to four slots as the pool stands, so a
  decision to seat the readers billed lands before `8.17`. Its HDD legs at
  one, two and four are at or under the slots either way.

## What the count found off P8

Filed beside the figure, in `measurements.md`'s same section:

- **The plain provider never waits on the pool**: every acquisition at four
  and eight partitions uncharged, as `granting_wait` being a mapping pass's
  alone predicts, so the provider's stop at seven sub-streams is not the slot.
- **The plain `COPY` `parse`'s stop by two is not the pool**: nothing waits at
  four. At eight readers the pool binds as over the run, past a stop it does
  not explain.

## Negative results

- **A wait is the pool's, not a reader's.** A plain source takes its slot on
  a blocking-pool thread no reader owns (`LocalFileSource::read_range`), so
  the row's "each reader's waits" is read as the pool's count over the readers
  the run reported.
- **No reader holds a second slot**: the most charged at once at two workers
  is two. The recipe's `parse` legs are metadata-level, writing no tuple's row
  (D193), so whether a written row keeps its chunk's slot is not read here.
- **The introspection build does not scale as the shipped build does** from
  two workers to four; it moves no wait, the waits arising only past four, and
  is unattributed (`measurements.md`, same section).
- **The recipe writes its reports flat into `runs/`**; this sitting's were
  moved into its directory after the run, the recipe itself unchanged.
