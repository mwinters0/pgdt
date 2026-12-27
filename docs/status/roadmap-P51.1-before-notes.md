# P51.1 — The before: notes

The instrument has landed and no figure is taken: `first-parse-readers` waits in `register.UNTAKEN`, and the tables of
`gzip-resident` and `zstd-resident` are from before their new legs. No code of the library moved.

## What is there to build on

- **`first-parse-readers` is five compressed files and the plain dump at four counts**, a default parse's statistics
  gathered (`scripts/measurement/figures/first_parse.py`). What would falsify each claim it is read for is
  `run_first_parse`'s doc, written before any reading. The plain dump is staged apart, the tmpfs holding it beside no
  five, so no pair is read across the two.
- **"Twenty-four no worse a worker" is no cell of it.** The figure pairs 24 with 4 and with 1 in wall clock; a rate a
  worker against the tree before is read across builds, by `--baseline` at the phase's sitting.
- **`gzip-resident` reads both single members' first pass gathering statistics**, at its three counts, the limit
  leg's among them; **`zstd-resident` the default zstd frame's and the lz4 CLI's**, at 4 and 24. The `long` frame has no
  such leg: four of its passes are past the allowance while a pass is billed a worker (`KD235`), so 51.10 decides
  whether it gains one with the bill.
- **What the statistics hold is in no worker's bill**, so it stands in a gathering cell's remainder. Over the limit
  member it is most of what `MEMORY_UNPOOLED_BOUND` allows, half of it interned text: a cell past the bound
  there is read against the run's own `statistics held` line before it is called a finding.
- **At 4 and 24 jobs every one of those cells was an over-bill in the trial**, one reader running where the count is
  billed. That publishes as a refuted model and is `KD235`'s and a gzip task's charge's, not the leg's. What a shared
  parse must do is stay inside.
- **Each check was met by real runs**: `runs/51.1-instrument/trial.sh` ran every file's parse at 4 and 24, `trial.log`
  its output, which the stand-ins copy. An archive opens a first pass over its entry too, and the check holds it to one.
  `first-parse-readers` ran whole at one rep besides (`smoke.log`), no reading; `gzip-resident` was refused its gate's
  build there for memory.

## `KD22`'s probe, before

`runs/51.1-instrument/kd22.sh <pgdt>` writes the dump, 2,000 `COPY` blocks of about 29 KB, and reads what the process
read and its wall clock at 1, 4, 8 and 24 jobs, three reps, at both levels; `kd22.log` is today's. The bytes read are,
but for a few, the same at either level and in every rep, 175 times the file at four jobs and 862 at 24. 51.4 re-takes it by the
same script on its own build.

## What remains

1. **The sitting**, from the commit this lands in and a quiet machine, over half an hour, so handed off per
   `.claude/skills/gosub/handoff.md`:

   ```sh
   cd scripts && uv run measure.py --figure first-parse-readers,gzip-resident,zstd-resident
   ```

   Its inputs are all generated. **One regenerated under an agent session whose `/tmp` is private needs a `TMPDIR` the
   container runtime can see**, a directory under `runs/`: the gzip generator mounts its temporary directory.
   **It builds the gate's twin once its first files are staged**, and is refused there with less than 16 GiB
   available: check `free` first, an editor's `rust-analyzer` or two being what this machine is usually short by.
2. **The three tables folded into `measurements.md`**, `first-parse-readers`' section new and its entry moved from
   `UNTAKEN` to `FIGURES`, and the box ticked.
