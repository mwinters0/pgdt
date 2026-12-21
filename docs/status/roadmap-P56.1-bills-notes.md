# P56.1 — The bills pinned: notes

What the next slices inherit. No decision moved; the spec is
[`../design/roadmap-P56-one-owner.md`](../design/roadmap-P56-one-owner.md).

## What is there to build on

- **`crates/pgdt-query/tests/bills.rs` pins each kind of read**: a plain file, a custom, a directory and a tar archive
  of `inheritance`'s v16 fixtures, `public.animal` read with its six descendants, so one query reads seven entries; the
  plain dump compressed whole under gzip, zstd and lz4, across the first pass's hand-over; and under xz. Each is opened,
  parsed and queried as `pgdt query` carves them, two readers stated under one stated allowance, and states the parse's
  and the query's `(jobs, budget)` and the pools alive at four moments: opened, parsed, a query's first reader at its
  first row (`TablePartitions::stream(0, 1)`), and every row read with the plan kept.
- **The bills are the arrangements' `Parallelism`**: what each later slice must leave as it is. The pools are what the
  code holds today; a slice moving one rewrites its line, falling, never rising.
- **The census is `pgdt_io::internal::pool_census`** (`test-support`): every `BufferPool` alive, by kind, slot, the slots
  its free list may take and a parcel pool's retained slots, a bound and never its free list, which a read in flight
  moves. Pools are counted as they are made, through `BufferPool::chunks` and `BufferPool::parcels`, the five sites
  that made one: a pool made otherwise is not counted, so the owner makes its own through them. It is the process's,
  so the file's tests take one lock; under nextest each is its own process.

## What the pins show

- **The spec's counts hold**: a custom archive's query holds 1 + 7 pools, a directory's of gzip files 1 + 14, a tar's
  and a plain file's one, a first pass's file three after its hand-over (the pass's chunk pool, the indexed source's
  chunk and parcel pools), an xz file's two from its open.
- **No run is registered with a directory entry's file under its decode**: a replay registers with the archive's
  source, `toc.dat`'s, and with the entry's decode, which passes nothing down, so each entry's file holds the default
  pool, `POOL_MAX_BYTES` slots, four of them, one an entry for as long as the plan lives
  (`a_directory_archive_holds_two_pools_a_compressed_entry`). No bill counts them now; 56.3's one pool replaces them.
- **An entry not yet read holds the default pool**, `POOL_MAX_BYTES` slots, until a run registers; one read and left
  holds none (`reserve`), the plan keeping it.
- **A first pass's chunk pool outlives its hand-over**, read at the indexed chunk pool's size while a query reads:
  two slots under gzip's and lz4's query budgets, four under zstd's, carved around its window.
