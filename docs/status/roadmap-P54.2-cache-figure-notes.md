# P54.2 — The cache's figure: notes

What the next slices inherit. The instrument is landed as `cache-written`
(`scripts/measurement/figures/cache_written.py`) and **its readings remain**, taken from a
commit holding it:

```sh
cd scripts && uv run measure.py --figure cache-written
```

A sitting of minutes, its inputs generated and kept in the harness's cache, borrowing nothing. Taking
it moves the entry from `register.UNTAKEN` to `FIGURES`, with its section and marker in
[`../design/measurements.md`](../design/measurements.md) and `test_cache_written.py`'s
`test_it_is_built_and_borrows_nothing` following, and ticks the box.

## What is there to build on

- **The bytes are a trace's, not a counter's**: one parse under `strace`, every write to a file
  in the cache's directory summed, the spill apart from the saves. Untimed, three times a file,
  since a save falls due by the clock, so what the saves copy moves between runs.
- **The trace refuses what it cannot account for** (`parse_trace`): a write beside the cache to a
  file no save renamed, a `copy_file_range`, `sendfile` or `splice` that moved a byte, and a cache
  whose size no save wrote. So **54.4 needs nothing of it, its cache still written whole, and 54.6
  and 54.7 must teach it the store and the journal**, each a file no save renames; it fails until
  they do rather than publish a sum short of one.
- **The inputs are `split`, `control`'s rows in 32 tables**, the first holding half. A parse saves as
  a block closes, so over `control`'s one block no save falls before the last row and the copies a
  save makes partway never show.
- **The repeat query's cost is the units it decodes.** Eight rows about eight of a default zstd
  frame's units apart, so 54.8's wider units show in it until several times as wide; a query of
  the same cache whose statistics rule out every group is a small part of it. The trial
  (`runs/p54.2-trial/`: `trace.log`, `query.log`, and `measure-reps1/`, the whole figure at one rep; no
  figure, taken from an uncommitted tree) is where it was checked. 54.8's shares want the parse's flag on
  `shapes.CACHE_PARSE`, which the trace and the query's builder both run.

## Negative results

- **A long trace on a container's stdout is cut short**, `nerdctl` saying only that its logging
  binary failed and the run exiting 0, so the trace is left in files on a mount.
