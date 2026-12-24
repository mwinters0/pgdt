# P50.1 — The archive figure: notes

The figure is `archive-entries` ([`../design/measurements.md`](../design/measurements.md), "What a custom archive costs
beside its plain dump"), taken before anything it reads moved. No code of the library moved.

## What it says to the slices after

- **The A/A is clean, so the figure may gate two builds**: 0 of its 9 cells separate, in the published sitting
  (`runs/measure-20261224T174858/`) and in the one its check refused (`runs/measure-20261224T145929/`), which publishes
  nothing.
- **For 50.7, the repeat query's gap to its twin is its readers, not its work**: an archive's spends no more CPU than
  its twin's, so an indexed entry split among as many readers has the twin's wall clock to reach, line 5 of the spec.
- **For 50.7, zstd's first parse is where line 6 is likely to be past small.** The archive's is faster than its twin's
  today, by what the twin's first pass does beside its decode. The entry read by that same pass takes the twin's time
  if nothing else moves, about 14% over its own today. The spec sends that to the maintainer and P58; no call is owed
  before it is read.
- **For 50.6, gzip's row does not say what the serial adapter will cost**: its twin is read by the parallel pass, so
  line 6 there is read between builds alone.
- **For the wrap, the resident leg's reps range by 189 MiB in one arm and 63 in the other, over one program**, so a rise
  between builds inside the wider is not told from spread.
- **The sitting is inside the arc's fifteen-minute cut**, 10.5 minutes with a baseline beside it, the builds left out.

## What is there to build on

- **`scripts/generate_archive_input.py` writes the archives**: a plain dump loaded into a throwaway server and dumped by
  `pg_dump -Fc`, the rows compared with the source's and the creation time pinned, so two runs make one file. Each of
  the three takes one to three minutes; no timed leg waits on it.
- **The load is one transaction.** Outside one the server fills earlier pages' free space, and `pg_dump` writes the
  rows in another order.
- **Floats are compared by length alone**, the server and `generate_perf_data.float_text` rounding a tie apart. pgdt's
  own renderer does as the generator does, which is `KD255`.
- **`archive-entries` has nine legs**: a first parse and a repeat typed query, over gzip and zstd, each archive beside
  its plain twin, at four workers; and one query over every table of `split`'s archive, for its resident set. What
  would falsify each is `run_archive_entries`' doc (`scripts/measurement/figures/archive_entries.py`), written before
  any reading. It dry-runs whole, against a baseline too.
- **Its check, `leg_problems`, asks what every leg can answer.** Query legs are held to one digest of their rows, the
  header left out (`shapes.DFCLI_ANSWER`, every shape's that ends in it): the resident leg selects from a subquery, so
  its columns are named otherwise over the same row. *Rejected:* its columns aliased to the others' header, DataFusion's
  column naming copied into our SQL; that leg held to its row count and first value, one column of sixteen. A parse is
  held to the CLI's `resolved the arrangement`, an archive's printing no `scan started`.
- **Its stand-ins are what runs of it reported** (`stand_ins.archive_entries`), so a dry run refuses a check the program
  cannot meet.

## The resident leg states `PARALLEL_BUDGET`'s allowance

`runs/p50.1-allowance/` read the leg's query over `split` plain, gzipped whole and as the archive, on one build.

- **What is held past an allowance is any scan of 32 tables', not the archive's.** The plain file holds the same under
  every allowance from 768 MiB up but for one run, about the archive's, and past the three smallest (`grid.log`).
- **It is held unbilled.** The first scans planned draw the allowance; each after them runs at one reader's floor and
  keeps its whole batch span (`KD38`, `KD220`). At this allowance 26 of the 32 do (`verbose-split_gz.dump-2432.txt`). A
  smaller `batch_size` takes off over half of what the archive holds (`batch.log`); what is left at 512 rows is
  unattributed, and an `introspect` build's columns over this query would name it.
- **So the allowance is the smallest of those read that the compressed source, how this phase reads entries, is under**:
  the gzipped file held less in all five reps, and was past 2 GiB in three (`reps.log`). A reading past it is not the
  archive's until the other two files are read beside it.
- **For 50.9**: an entry's scan draws for `target_partitions` readers and plans one, so five scans take nearly the whole
  allowance. Capped by its stream, each would draw one reader's, and more of them be billed.

**Build nothing for arm64 here.** `release.py build` makes x86-64 alone; arm64's fat link fills the machine (`M421`).
