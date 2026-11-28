# P8.17 — A run's pieces read cold on the SATA SSD and the HDD: notes

Slice 8.17 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 17. The
instrument is in the tree; the readings are owed, taken from the commit that
carries it, by

```sh
cd scripts && uv run measure.py --figure parallel-scan-throughput
```

one sitting that re-takes the whole figure: the warm `INSERT` column past four
on `8.18`'s pool among the rest, and the new cold columns beside their floors.
It runs past half an hour, `8.7.6`'s sitting plus the new columns, so it is
launched detached per `CLAUDE.md`, "Long-running processes".

## What the instrument is

- **Two cold columns of the `INSERT` `parse`**, `insert_run` at
  `PARALLEL_COLD_JOBS` (1, 2, 4): off the SATA SSD in the input cache in place
  (`cold-parallel`), and off a copy on the HDD (`cold-hdd-parallel`), kept and
  stamped as the NVMe copy is (`Stager.kept_copy`) under
  `PGDT_MEASURE_HDD_DIR` (`CONTRIBUTING.md`, "Measurement locations"). Both
  regimes gate on steal alone, as `cold-nvme-parallel` does, and drop the page
  cache before every rep (`scripts/measurement/machine_state.py`).
- **A floor per cold column, in the same sitting**: `dd` over the column's
  file on its device, rendered as a table under the axis (`parallel._floor_specs`).
  The NVMe columns get theirs too, so no cold cell is set against
  `scan-throughput-*`'s floor from another sitting. Rejected: a floor on the
  HDD alone, as the row names; the NVMe and SATA floors cost seconds a rep and
  remove the cross-sitting comparison `8.7.6`'s prose had to caveat.
- **One figure, not a second one**: the columns are `parallel-scan-throughput`'s,
  for the reason `8.7.6`'s instrument gave (the axis, budget, container and
  witness are its), and so the warm re-take and the cold columns are one
  sitting by construction.
- **`Figure.hdd_inputs`** beside `nvme_inputs`, and `Figure.read_inputs`, the
  union every caller of the three lists now reads, so a fourth device list
  cannot be missed at one of them.

## What would falsify what `8.15` expects

Written before the sitting (`.claude/skills/evidence/SKILL.md`, "Before
planning a slice whose deliverable is a reading"):

- **On the HDD a split loses** if the two- or four-worker cell's range sits
  wholly above the one-worker cell's. The one-worker cell is expected near its
  `dd` floor, a run's serial read off the NVMe being faster than koji's
  whole-dump read off the HDD (`measurements.md`), so a split can at best
  match the floor; one well under it at two or four is the seek cost the row
  asks about.
- **On the SATA SSD the regime test predicts** one worker at about half the
  floor's rate and four at the floor. Four reading well short of the floor,
  where the warm column at four reads past it, is scattered reads costing the
  device its sequential rate.
- **The warm column past four** is predicted to move off its flat rows now
  that the pool seats eight readers; flat again would put the stop on the
  unattributed half of `8.16`'s count, not the pool.

## For the sitting

- **The repository is on the HDD**: the harness writes its log and `runs/`
  there while the HDD column reads, and the first sitting copies
  `insert_run` to `PGDT_MEASURE_HDD_DIR` before its first rep.
  Neither is in a timed window, but a log write's writeback can be; the
  floor, read under the same harness, carries the same.
- **Nothing else reads or writes the HDD for the sitting**, a database whose
  data directory is there included.
- **A dry run** (`--dry-run --reps 1`) renders the figure whole: four cold
  columns at 1, 2 and 4, four floors, each HDD rep reading the copy under
  `PGDT_MEASURE_HDD_DIR` after a `drop_caches`.

## Negative results

- **The HDD column is not `KD112`'s promoting reading**: it splits a run in a
  `parse`, where `KD112` asks after the provider's sub-streams over a plain
  `COPY` file (`crates/datafusion-pgdump/src/table.rs`), which no column
  reads off the HDD.

- **No crate code moved**, so nothing here is timed or counted; the harness's
  own tests (`scripts/measurement/figures/test_parallel.py`,
  `ParallelScanThroughputColdInsert`) hold the legs, devices and floors.
