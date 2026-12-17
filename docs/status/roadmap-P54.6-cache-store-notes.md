# P54.6 — The cache's file is the store: notes

What the next slices inherit. The decisions are [`../design/decisions.md`](../design/decisions.md), "D114" and
"D115"; the bytes are `crates/pgdt-dump/src/cache/file/layout.rs`.

## What is there to build on

- **`CacheStore` (`cache/file/write.rs`) is the one owner of both files**, each call having it alone under the writer's
  lock in memory: P52's readers reach it through the same lock (`Shared`), as a first pass's windows already do
  (`WindowKeeper`).
- **A save and a run's last are two calls** (`CacheWriter::save`, `finish`), the last going inside only over a map
  `is_finished`: every block listed and read. Every mapping pass's ends call the right one already, an interrupted
  back-fill's among them.
- **A read takes no lock, so it looks again** until two looks at the files agree (`read_cache`); it looks for the map
  beside before the one inside, the order a finish moves it in.
- **`a_kill_at_any_step_leaves_a_cache_that_loads` reads the files at every `step`** between two writes and halfway
  through each write to either: a new write owes a `step`.
- **The table of indexes is `CacheFile::streams`**, a stream keyed by its entry's name, the file's own by none. A load
  and a save take every stream in it; what hands a save an entry's index, and a source its own back, is P50's.

## What the apparatus was taught

- **`zstd-resident`'s stopped builders wait for the cache's file to grow** (`shapes.PLACED`).
- **Two caches of one dump no longer compare byte for byte**, each opening with an id of its own, so the koji wrap
  recipe compares what `info --json --detail` says of each.

- **`zstd-resident`'s third run resumes at checkpoint 2, as it must**, read by hand over the shipped build, no figure
  (`runs/p54.6-trial/`).

## What it costs

- **A parse's end waits for the cache to reach the disk**, a cold zstd cache's windows being most of it, inside every
  timed `parse` that writes a cache. No figure prices it: over koji's tar it is under half a second
  ([54.9's notes](roadmap-P54.9-koji-tar-notes.md)), and a re-take of a first pass's figure set beside an earlier one
  holds it.
