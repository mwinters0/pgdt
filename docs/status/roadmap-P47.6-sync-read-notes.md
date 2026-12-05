# P47.6 — the optional synchronous read: notes

What the reader rows, `47.7` to `47.10`, inherit from the trait's synchronous
read ([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The fix"; [`../design/decisions.md`](../design/decisions.md), "D280").

## What landed

**`ByteRangeSource::blocking_read`**, defaulting to `None`, hands out an owned
`Arc<dyn BlockingRead>` whose `read_range` is the source's read made on the
calling thread. The plain file (`PlainRead`) and the local compressed file
(`FileRead`) give one, and each answers its async `read_range` by running that
same value on a `spawn_blocking`, so there is one body. A gzip first pass gives
none until it hands over, then the indexed source's. A fetched source and the
remote one decline by the default.

## What the reader rows inherit

- **Ask once, at the reader's start, and carry the answer into each job.**
  The handle is `'static`, so a `Kept` job owns a clone of it, as
  `47.5`'s notes require of a job. A reader that got `None` reads on the
  runtime for its life and hands the bytes to its thread, as the spec says a
  fetched reader does.
- **It is `read_range`'s contract alone**, exactly `len` bytes or an error.
  No synchronous `read_at_most` exists, because a source whose extent can be
  `Open` declines. A loop reading to an open end therefore never holds one.
- **A first pass asked before its hand-over declines for that reader's
  life.** A cold gzip scan's one reader keeps the async path, and each chunk
  still comes from the frontier's own thread. STATUS's "Decisions worth
  another look" holds that call.
- **It blocks**: on the file, on a decode's claim of a block another reader
  is decoding, and on a chunk slot under `WaitPolicy::MayWait`. That is right
  on a kept thread and wrong on a runtime thread.
- **An `introspect` build records the read on the calling thread**: the
  `Wrote::Read` and `Wrote::Decode` events move with the body. So a reader
  row's `--placement-recipe` run shows the read on its kept thread without
  any change to the instrument.

## Negative results

- **`pgdt-xz-seek` needed no change.** A local compressed decode was already
  synchronous inside the old `spawn_blocking` (the codec's `decode`, the
  block cache's condvar wait, `LiveBlock`), and nothing in it reaches for a
  runtime. The test making each read on a thread no runtime owns shows that.
- **Nothing was timed.** No reader calls the synchronous read yet. The async
  reads now pick their arm on the blocking thread rather than just before
  spawning it. The gate prices the rows together.
