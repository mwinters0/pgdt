# P51.1 — The before: notes

The three figures are taken on one build, `2af4c542`, and no code of the library moved:
[`measurements.md`](../design/measurements.md), "What a gzip scan holds against its charge" and "What a zstd or lz4 scan
holds against its charge"; and `first-parse-readers`, whose tables are now [51.12's](roadmap-P51.12-trigger-notes.md),
the before's being `runs/measure-20261227T070842/tables.md`.

## What the before read

- **Each claim of `first-parse-readers` was unmet by one file**, which is what P51 is for: the gzip archive was slower
  than its twin at four workers, the lz4 dump gained nothing from one to four, and the gzip dump was slower at 24 than at
  4. The third is unattributed, and 51.9 and 51.10.2 meet it: the workers past four spent CPU and bought nothing.
- **Every gathering cell is inside `MEMORY_UNPOOLED_BOUND`.** The one that is no over-bill is the limit member's at one
  job, its statistics past a bill that leaves them out, so a shared parse there has the least room of any cell.
- **A gzip pass gathering at 24 jobs holds less than one gathering nothing**, unattributed: a drop in that cell after
  51.9 is not by itself the shared parse's.
- **A zstd pass's step in resident between 4 and 24 jobs is its budget's, by arithmetic and no recording**: past the
  hand-over a parcel is read whole where the budget affords one. 51.7.1 moves the bill, so it moves which cells do.

## What is there to build on

- **`first-parse-readers` is five compressed files and the plain dump at four counts**, a default parse's statistics
  gathered (`scripts/measurement/figures/first_parse.py`). What would falsify each claim it is read for is
  `run_first_parse`'s doc, written before any reading. The plain dump is staged apart, the tmpfs holding it beside no
  five, so no pair is read across the two.
- **"Twenty-four no worse a worker" is no cell of it.** The figure pairs 24 with 4 and with 1 in wall clock; a rate a
  worker against the tree before is read across builds, by `--baseline` at the phase's sitting.
- **`gzip-resident` reads both single members' first pass gathering statistics**, at its three counts, the limit
  leg's among them; **`zstd-resident` the default zstd frame's and the lz4 CLI's**, at 4 and 24. The `long` frame has no
  such leg: its pass's decodes are its own first pass's cell's, and the parcels ahead of a reader the default frame's.
- **What the statistics hold is in no worker's bill**, so it stands in a gathering cell's remainder. Over the limit
  member it is most of what `MEMORY_UNPOOLED_BOUND` allows, half of it interned text: a cell past the bound
  there is read against the run's own `statistics held` line before it is called a finding, a line the sitting keeps
  nowhere, so by a run beside it.
- **At 4 and 24 jobs every one of those cells is an over-bill**, one reader running where the count is
  billed. That publishes as a refuted model and is the bill's, not the leg's, as it stood before "D344". What a shared
  parse must do is stay inside.
- **Each check was met by real runs**: `runs/51.1-instrument/trial.sh` ran every file's parse at 4 and 24, `trial.log`
  its output, which the stand-ins copy. An archive opens a first pass over its entry too, and the check holds it to one.

## `KD22`'s probe, before

`runs/51.1-instrument/kd22.sh <pgdt>` writes the dump, 2,000 `COPY` blocks of about 29 KB, and reads what the process
read and its wall clock at 1, 4, 8 and 24 jobs, three reps, at both levels; `kd22.log` is today's. The bytes read are,
but for a few, the same at either level and in every rep, 175 times the file at four jobs and 862 at 24. [51.4's
notes](roadmap-P51.4-ramp-notes.md) have it re-taken by the same script.

## Re-taking them

**What a re-take meets on a machine short of memory**, 51.12's and 51.13's too: the harness asks for two builds with a
figure's files already staged, `gzip-resident`'s gate twin and `zstd-resident`'s `introspect` leg, and each is refused
with less than 16 GiB available then. Built ahead from the same commit (`ensure_allocator_binary` and
`ensure_instrument_binary`, `measurement/builds/leg_binaries.py`), they are found fresh, and `PGDT_RELEASE_MEMORY` below
its default lets the asking through: it limits builds and no reading. **An input
regenerated under an agent session whose `/tmp` is private needs a `TMPDIR` the container runtime can see**, a directory
under `runs/`: the gzip generator mounts its temporary directory.
