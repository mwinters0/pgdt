# P50.1 — The archive figure: notes

The instrument has landed and no sitting is published: `archive-entries` waits in `register.UNTAKEN`. No code of the
library moved.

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

## What remains

1. **The A/A, whose sitting is the figure's first**: `archive-entries` borrows nothing, so without `--alone` the tree's
   arm publishes. A separated cell is re-taken once.

   ```sh
   cd scripts && uv run measure.py --baseline HEAD --figure archive-entries
   cd scripts && uv run measure.py --separation ../runs/measure-<the sitting>
   ```

   The arc's cut is fifteen minutes (`docs/design/roadmap.md`, "P50"). A sitting past it is settled by the figure's
   reps or inputs, not by the wraps.
2. **The figure's section in `measurements.md`**, its entry moved from `UNTAKEN` to `FIGURES`, the box ticked, and
   `p50.1/` on the SSD scratch volume deleted.

**Build nothing for arm64 here.** `release.py build` makes x86-64 alone; arm64's fat link fills the machine (`M421`).
