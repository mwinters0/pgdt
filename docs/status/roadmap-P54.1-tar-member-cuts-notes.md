# P54.1 — A compressed tar's member cut at its own offsets: notes

What the next slices inherit. The decision is
[`../design/decisions.md`](../design/decisions.md), "D314"; `KD244` is struck.

## What is there to build on

- **`Partitioning::counted_from` moves a file's advice to a stretch of it**, the one place an arm
  over part of a file takes its file's cuts. P50's indexed entries answer their own units and need
  none of it.
- **A query's plan asks a member for its cuts before anything has read its header**, the plan being
  made on no read, and a parse's back-fill after `extent` has. `Found::data` answers both: where the
  hop found the data, or past the first header the hop would read.
- **`a_compressed_tar_s_tables_are_cut_at_its_units`** (`crates/pgdt-query/tests/wrapped.rs`) is the
  one test holding a member of several units: a fixture's tar, its rows repeated, under an `.xz` of
  small blocks and a small dictionary, so four readers fit in a member. It fails where either the
  back-fill's cuts or the plan's are off.

## Over koji's tar, through its cache

`public.rpminfo`, far further into the tar than it is long, at four stated readers, by the
instrumented build before the change and after (`runs/p54.1-koji-tar-20261216-0709/`, `probe.sh` and
its logs; the copy of the cache and the two builds are not kept). No figure, and nothing timed.

- **A back-fill read the table as one window of one piece, and reads it as 69 windows of four**,
  the same bytes of rows.
- **A query read it with four readers either way.** Asked ahead of the header, the cuts answered
  were the units' starts of as many bytes at the tar's start: inside the table, off its units, and
  as many as asked. Its ids in file order are the same bytes from both builds.
- **Cutting a query at units' starts saves it no decode.** The units decoded are the table's and one
  more a cut at two and three readers, either way: the reader before a cut reads on into the unit past
  it, or the two share the unit it falls in. At four, the block pool's depth, the cuts at units'
  starts take up to one more again a cut. That the unit read into puts out one another reader is on
  fits both, and no instrument here names the unit put out.

## What it leaves alone

- **A first pass reads a tar with one reader** until its index is whole, so a first parse of koji's
  gains nothing; a table read again over a whole index does, and so does a first parse of a tar
  under a multi-block `.xz`, whose index the open reads.
