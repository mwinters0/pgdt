# P50.1 — The archive figure: notes

The instrument has landed and no reading is taken: `archive-entries` waits in `register.UNTAKEN`. No code of the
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

## What remains

1. **Settle the allowance the resident leg states**, before any sitting. It states `PARALLEL_BUDGET`'s, which a trial
   left less than half full, so line 8 would pass there whatever an entry's reader kept. Under a stated 1 GiB the same
   query held more than its allowance, and at 512 MiB it was refused. `runs/p50.1-trial/trial.log` is the trial, one run
   a setting on a machine short of memory, so no reading; `t2.sh` beside it is the comparison it was cut off in: the
   same query over `split` plain, gzipped whole and as the archive, at four allowances and one and four partitions. That
   says whether what is held past the allowance is the archive's or any scan of 32 tables'. Its inputs are in `p50.1/`
   on the SSD scratch volume, deletable once this slice is ticked.
2. **The A/A**, from a clean tree and a quiet machine, then the sitting from the same commit:

   ```sh
   cd scripts && uv run measure.py --alone --baseline HEAD --figure archive-entries
   cd scripts && uv run measure.py --separation ../runs/measure-<the sitting>
   ```

   No sitting has been timed; the arc's cut is fifteen minutes (`docs/design/roadmap.md`, "P50"). One past it is
   settled by the figure's reps or inputs, not by the wraps.
3. **The figure's section in `measurements.md`**, its entry moved from `UNTAKEN` to `FIGURES`, and the box ticked.

**Build nothing for arm64 here.** `release.py build` makes x86-64 alone; arm64's fat link fills the machine (`M421`).
