# P54.2 — The cache's figure: notes

What the next slices inherit. The figure is `cache-written`
([`../design/measurements.md`](../design/measurements.md), "What a cache holds, and what a parse
writes to make it"), taken before any reader it reads moved, and every later slice's before: a
sitting of minutes, borrowing nothing (`runs/measure-20261216T091055/`).

## What it says to the slices after

- **A total follows how many saves fell due**, which differs between traces of one build, so 54.4's
  and 54.6's gain is read off the per-trace lines, the saves' bytes over their count, not off the
  multiple over the cache.
- **What windows do not account for is 6 MB, one size under every codec**: the map and its
  statistics, which every save copies too. 54.4 and 54.6 leave that copying as it is and 54.7 ends
  it, so over gzip, whose windows are the smaller part, most of the copying stands until then.
- **54.8's default is likely not 10%.** The spec takes 10% where a default zstd dump's windows, each
  compressed alone at level 1, are at or under about 8% of the dump, and this file's come to 8.6% by
  hand (`runs/p54.2-window-sizes/`, the 2 MiB ahead of every 24 MiB of its plaintext, `zstd -1`; no
  figure, 54.4's windows not existing yet). Arithmetic says the same of any such dump: the windows
  are a twelfth of the plaintext (D286), 8.3%, so they come under that share of the dump only where
  2 MiB alone at level 1 packs tighter than the whole does at level 3. The reading after 54.4 settles
  it, and the maintainer the number.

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
  the same cache whose statistics rule out every group is a small part of it
  (`runs/p54.2-trial/query.log`). 54.8's shares want the parse's flag on
  `shapes.CACHE_PARSE`, which the trace and the query's builder both run.

## Negative results

- **A long trace on a container's stdout is cut short**, `nerdctl` saying only that its logging
  binary failed and the run exiting 0, so the trace is left in files on a mount.
