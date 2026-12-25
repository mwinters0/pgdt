# P50.11 — Both koji archives read by hand: notes

Koji's `pg_dump -Fc` with gzip and its `-Ft | zstd`, parsed again by the build at `3e4cd19c` and read by the indexes those
parses built, gave every answer they were held to, so nothing is left for this phase to mend. No code moved. The run is
`runs/p50.11-koji-archives-20261225-0345/`: `run.sh`'s results under `full/`, `split.sh`'s and `output.sh`'s under
`split/`. **None of it is a figure**: one run a leg, the parses beside each other and beside `pg_restore`.

## What was held to what

- **Every table's rows, columns and types are the plain dump's** (`full/<archive>/compare.txt`); `public.sessions`, whose
  data the plain dump leaves out, is empty in both and named. Every block's record, its statistics included, is the
  same in both archives but for its offsets.
- **Rows read by index are `pg_restore`'s, in order**: three columns whole by hash, one of them `task`'s, the
  `buildroot_listing` rows of its last `buildroot_id`, which enter at the entry's end with one row group of 2,651 read,
  and that table's row count.
- **So are rows read by many readers at once**, which `pgdt query` does not show, its merge being one reader's past the
  first round (`KD57`). `pgdt sql` summed a column over 24 partitions of each of four tables in both archives. Three of the sums are
  `pg_restore`'s; `buildroot_listing`'s has no such oracle but its row count, and is the same from both archives. The sum
  is of a remainder: a plain sum is answered off the cache's statistics, reading no row (`statistics-alone.txt`).
- **Neither parse warned, and a second parse of each read nothing.** Each query stating no `--jobs` took the CPUs' count,
  a first parse one ("D336").

## What the slices after inherit

- **For the wrap, an indexed entry splits as a file does**: `rpminfo`'s sum took about a quarter of one partition's time
  at four, in both archives.
- **For the wrap, what an index costs**: the custom archive's cache is 157 MB where 41.12's, holding none, was 13 MB. The
  parse's peak was 184 MB against 173, one run each, so the difference is unattributed; the tar's was 223 against 226 in
  55.8. The reads through `pgdt query` peaked under 1.5 GB, most of it the 24 readers' allowance. No resident set was read of
  `pgdt sql`'s: its cgroup's peak counts the page cache.
- **For P51 and P52, the two caches are kept**, and any change of the cache's format refuses them.

## What else it found

- **`pgdt query` writes a row at a time**, which is `KD256`: over a table of two integers, printing to `/dev/null` took
  longer than reading, on one thread. With `KD57` it is why `pgdt query` printing `buildroot_listing`'s rows took over
  an hour and a half where `pgdt sql` read them in under four minutes.
- **An oracle's rows are summed inside its container.** `nerdctl run` piping `rpminfo`'s rows out lost 13,710 of them, saying
  so only on stderr (`split/results-lossy-oracle.txt`, `output.sh`).
