# P54.5 — One process writes a cache at a time: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D317", and
what it relies on [`../design/runtime-invariants.md`](../design/runtime-invariants.md), "RT37".

## What is there to build on

- **Every save goes through the open's `CacheWriter`** (`Opened::writer`, in `CacheMode::save`'s place), and no other
  production code writes a cache. A run that has lost the cache saves nothing there, so a pass needs to know nothing of
  it.
- **An empty regular file is no cache yet**, in `read_cache`: a claim makes one where there is none, and a kill
  before the run's first write leaves it.

## What a network filesystem does with it

None was at hand, the running kernel's `cifs` module not being installed; this is `flock(2)`'s and the kernel's source,
RT37's scope limit.

- **On SMB a lock keeps every other open file from reading**, so a run reads its cache through the file it locks, and
  another run's read is refused (`KD248`). A first pass's windows are read back through a descriptor duplicated from the
  locked one, since one of its own would fail there.

## Negative results

- **An error is no reason to refuse at the open**: a cache that cannot be opened or made is asked for again before
  the pass reads, so a mistyped dump is named by the dump's own failure and not by its cache's.
- **No figure is owed**: a run asks once.
