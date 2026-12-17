# P54.6 — The cache's file is the store: notes

What the next slices inherit. The decisions are [`../design/decisions.md`](../design/decisions.md), "D114" and
"D115"; the bytes are `crates/pgdt-dump/src/cache/file/layout.rs`.

## What is there to build on

- **`CacheStore` (`cache/file/write.rs`) is the one owner of both files**, each call having it alone under the writer's
  lock in memory: 54.7's journal is appended by it, in `write_beside`'s place, and P52's readers reach it through the
  same lock (`Shared`), as a first pass's windows already do (`WindowKeeper`).
- **`open_end` is where a finished cache stops being one**, copying the head inside out beside it and syncing that before
  it is cut off. 54.7 writes there what a later run's first frame rests on: the journal of a finished cache needs the
  head inside for as long as it holds frames alone, so a window appended then goes past that head or takes it out.
- **A save and a run's last are two calls** (`CacheWriter::save`, `finish`), the last going inside only over a map
  `is_finished`: every block listed and read. Every mapping pass's ends call the right one already, an interrupted
  back-fill's among them.
- **The header's last byte says where the last save put the head**, read only where neither file holds one: it tells a
  file no save finished into, which is no cache yet whatever windows it holds, from one that has lost its head. A
  journal made with the file, before any window, would leave it nothing to say.
- **A run is told of another's save by the head's version**, the cache's id and its count of saves (`Sight`); a frame
  appended moves no such count, so 54.7 must say what stands for it.
- **A read takes no lock, so it looks again** until two looks at the files agree (`read_cache`); it looks for the head
  beside before the one inside, the order a finish moves it in. A journal appended under a reader is one more thing to
  look again for.
- **A power cut can lose an unfinished compressed cache whole**: a save renames the head with the windows it names
  synced by nothing, and a load refuses one naming bytes past the file's end (`windows::fits`). 54.7's replay stops
  there instead ([P54's spec](../design/roadmap-P54-cache-written-once.md), "Settled"), and puts the header on the disk
  before its first frame; the manual's sentence on a power cut goes back then to the last banking for every dump.
- **`a_kill_at_any_step_leaves_a_cache_that_loads` reads the files at every `step`** between two writes and halfway
  through each write to the cache's file: a new write owes a `step`.
- **The table of indexes is `CacheFile::streams`**, a stream keyed by its entry's name, the file's own by none. A load
  and a save take every stream in it; what hands a save an entry's index, and a source its own back, is P50's.

## What the apparatus was taught

- **`cache-written` reads the new files and is not taken**: its trace sums what the cache's file took apart from what
  saves wrote beside it, and refuses a cache any byte of which was written twice but a save's mark in the header. Its
  published table and prose are 54.4's layout until 54.8 takes it again; 54.7 must teach it the journal.
- **`zstd-resident`'s stopped builders wait for the cache's file to grow** (`shapes.PLACED`), and `per-block-quadratic`'s
  save count is the files saves write beside the cache.
- **Two caches of one dump no longer compare byte for byte**, each opening with an id of its own, so the koji wrap
  recipe compares what `info --json --detail` says of each.

- **Both read the shipped build by hand, no figure** (`runs/p54.6-trial/`): over `split_zst` and `split_gz` the cache's
  file takes each of its bytes once, what saves write beside it being the map alone, and `zstd-resident`'s third run
  resumes at checkpoint 2, as it must.

## What it costs, unread

- **A parse's end waits for the cache to reach the disk**, a cold zstd cache's windows being most of it, inside every
  timed `parse` that writes a cache. No figure prices it: 54.8 and 54.9 meet it first, and a re-take of a first pass's
  figure set beside an earlier one holds it.
