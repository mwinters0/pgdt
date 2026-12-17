# P54.5 — One process writes a cache at a time: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D317", and
what it relies on [`../design/runtime-invariants.md`](../design/runtime-invariants.md), "RT37".

## What is there to build on

- **Every save goes through the open's `CacheWriter`** (`Opened::writer`, in `CacheMode::save`'s place), and no other
  production code writes a cache. A run that has lost the cache saves nothing there, so a pass needs to know nothing of
  it.
- **54.6 ends the lock's move from file to file**: a save's new file is locked before its rename and takes the old
  one's place (`Saved`, `CacheWriter::keep`), which a file written in place needs none of.
- **54.6 must replace how a cache written since it was read is told**: the file read is no longer the one the path
  names. Written in place, the file stays the same one, so a query asking for the lock once a `parse` has finished
  would take it and write over a map it never read (`ask`'s `as_found`).
  `a_cache_written_since_it_was_read_is_kept` fails until it does.
- **An empty regular file is no cache yet**, in `read_cache`: a claim makes one where there is none, and a kill
  before the first save leaves it. A file beginning with an id takes its place at 54.6, and a kill there leaves that
  instead, which the spec's pair rule calls unusable unless it holds no window.

## What a network filesystem does with it

None was at hand, the running kernel's `cifs` module not being installed; this is `flock(2)`'s and the kernel's source,
RT37's scope limit.

- **On SMB a lock keeps every other open file from reading**, so a run reads its cache through the file it locks, and
  another run's read is refused (`KD248`). **54.6 reads windows back from the file it holds locked**: a provider on a
  descriptor of its own would fail there, one duplicated from the writer's would not.

## Negative results

- **An error is no reason to refuse at the open**: a cache that cannot be opened or made is asked for again before
  the pass reads, so a mistyped dump is named by the dump's own failure and not by its cache's.
- **No figure is owed**: a run asks once, and a save takes one more lock. `SPILLED`
  (`scripts/measurement/shapes.py`) can meet a replaced cache, held open from the rename until the lock moves, as a
  spill, if it polls in that moment; the resident figures' own checks refuse a pass stopped so early.
