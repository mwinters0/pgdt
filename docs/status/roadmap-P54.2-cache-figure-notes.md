# P54.2 — The cache's figure: notes

What the next slices inherit. The figure is `cache-written`
([`../design/measurements.md`](../design/measurements.md), "What a cache holds, and what a parse
writes to make it"), a sitting of minutes, borrowing nothing, its table 54.8's. Every later slice's before, taken
before any reader it reads moved, is `runs/measure-20261216T091055/`.

## What it says to the slices after

- **Up to 54.6 a total follows how many saves fell due**, which differs between traces of one build, so
  54.4's gain is read off the per-trace lines, the saves' bytes over their count, not off the
  multiple over the cache.
- **What windows do not account for is 6 MB, one size under every codec**: the map and its
  statistics, which every save of that build copied too, and none copies since 54.7.
- **No default zstd dump's windows come under about 8% of it**, where the spec would take 10% as the
  budget's default ("D319"), but one packed tighter 2 MiB alone at level 1 than whole at level 3: the
  windows are a twelfth of the plaintext (D286), 8.3%.

## What is there to build on

- **The bytes are a trace's, not a counter's**: one parse under `strace`, every write to a file
  in the cache's directory summed, the cache's own apart from what saves write beside it. Untimed, three times a file,
  since a save falls due by the clock, so how many there are moves between runs.
- **The trace refuses what it cannot account for** (`parse_trace`): a write beside the cache to a
  file that is not its journal, a `copy_file_range`, `sendfile` or `splice` that moved a byte, and a cache
  a byte of which was written twice.
- **The inputs are `split`, `control`'s rows in 32 tables**, the first holding half. A parse saves as
  a block closes, so over `control`'s one block no save falls before the last row and the copies a
  save makes partway never show.
- **The repeat query's cost is the units it decodes.** Eight rows about eight of a default zstd
  frame's units apart, so a binding budget's wider units show in it until several times as wide; a
  query of the same cache whose statistics rule out every group is a small part of it
  (`runs/p54.2-trial/query.log`).

## Negative results

- **A long trace on a container's stdout is cut short**, `nerdctl` saying only that its logging
  binary failed and the run exiting 0, so the trace is left in files on a mount.
