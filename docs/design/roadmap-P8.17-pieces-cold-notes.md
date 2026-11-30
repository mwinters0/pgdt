# P8.17 — A run's pieces read cold on the SATA SSD and the HDD: notes

Slice 8.17 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 17. The
instrument landed at `f1f2862c`; the readings are one sitting of

```sh
cd scripts && uv run measure.py --figure parallel-scan-throughput
```

at that commit, re-taking the whole figure — the warm `INSERT` column past
four on `8.18`'s pool among the rest, and the new cold columns beside their
floors — folded into `measurements.md`, "What a second scan worker buys, and
where the plain path stops", which publishes `8.15.1`'s re-take since; this
sitting's numbers are its tables in `runs/measure-20261128T214153/`.

## What would falsify what `8.15` expects

Each criterion was written before the sitting
(`.claude/skills/evidence/SKILL.md`, "Before planning a slice whose
deliverable is a reading"); what the sitting read against it:

- **On the HDD a split loses** if the two- or four-worker cell's range sits
  wholly above the one-worker cell's, the one-worker cell expected near its
  `dd` floor. One worker reads at the floor, two overlap it, and four's range
  sits wholly above it: **a split at four loses on the HDD, and one at two
  buys nothing.**
- **On the SATA SSD the regime test predicts** one worker at about half the
  floor's rate and four at the floor, four well short of it, where the warm
  column at four reads past it, being scattered reads costing the device its
  sequential rate. One worker reads at half; four read short of the floor,
  their range wholly above it, and two keep far less of the overlap one
  worker gets. Whether the device or the readers lose it is not separated:
  the floor is one sequential reader's.
- **The warm column past four** was predicted to move off its flat rows now
  that the pool seats eight readers, flat again putting the stop on the
  unattributed half of `8.16`'s count. **It moved**: eight workers' range sits
  wholly below four's, so the stop at four was the pool's.

## What `8.15` inherits

- **Where a split of a run gains depends on the device, which the plain
  source cannot name**: four workers gain on the NVMe, reading well under its
  floor's rate, and on the SATA SSD, reading short of its floor, and on the
  HDD they lose to one. A default that splits a run unasked reaches all three.
- **Warm, the column stops at the eight readers the plain source's bill
  affords against the default budget** (`KD25`, D83): the rows above eight run
  the eight-reader arrangement, so what a ninth reader buys is unread, and the
  ceiling is set by a charge describing nothing held. `KD25`'s promoting
  reading, a parallel plain scan on a real device, is in hand; its stance is
  `8.15`'s grilling's, as row 18 left it.
- **The regime test admits a cold `INSERT` cell at eight on the NVMe** at this
  sitting's warm row, past what `PARALLEL_COLD_JOBS` takes
  (`measurements.md`, "Scan throughput by input shape"). No cell reads it.
- **Each cold column now has its floor in its own sitting**, so no cold cell
  is set against `scan-throughput-*`'s `dd` from another sitting.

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
  The NVMe columns get theirs too. Rejected: a floor on the HDD alone, as the
  row names; the NVMe and SATA floors cost seconds a rep and remove the
  cross-sitting comparison `8.7.6`'s prose had to caveat.
- **One figure, not a second one**: the columns are `parallel-scan-throughput`'s,
  for the reason `8.7.6`'s instrument gave (the axis, budget, container and
  witness are its), and so the warm re-take and the cold columns are one
  sitting by construction.
- **`Figure.hdd_inputs`** beside `nvme_inputs`, and `Figure.read_inputs`, the
  union every caller of the three lists now reads, so a fourth device list
  cannot be missed at one of them.

## The sitting

- **`runs/parallel-scan-throughput-p8.17-20261128-2131/`** (its log and
  `HANDOFF.md`), its tables and `raw.json` in `runs/measure-20261128T214153/`,
  on the maintainer's quiet-machine confirmation relayed by the orchestrator.
  Exit 0: every row passed the contention gate, no rep was discarded,
  censored or killed, every `parse` row above eight reported eight readers
  and none a shortfall, and every provider cell answered one digest.
- **The repository is on the HDD**, so the harness wrote its log and `runs/`
  there while the HDD column read. Neither is in a timed window, but a log
  write's writeback can be; the floor, read under the same harness, carries
  the same. Nothing else read or wrote the HDD: `koji-pg` was stopped.
- **The renderer's reader note was re-rendered** from the sitting's
  `raw.json` (`measure.py --render`), a capital mid-sentence fixed in
  `parallel._reader_note`; nothing was measured again.

## Negative results

- **The HDD column is not `KD112`'s promoting reading**: it splits a run in a
  `parse`, where `KD112` asks after the provider's sub-streams over a plain
  `COPY` file (`crates/datafusion-pgdump/src/table.rs`), which no column
  reads off the HDD.
- **No crate code moved**, so nothing here is counted; the harness's own
  tests (`scripts/measurement/figures/test_parallel.py`,
  `ParallelScanThroughputColdInsert`) hold the legs, devices and floors.
