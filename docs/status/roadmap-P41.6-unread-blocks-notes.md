# P41.6 — A block listed and not read: notes

What the next slices inherit. The type is `pgdt_model::UnreadBlock`, the body of a span
that is `DataBlock::Unread`, read by `pgdt-mapping`'s `backfill/unread.rs`, its reasons
[`../design/decisions.md`](../design/decisions.md), "D302". An archive's open
lists one for each entry holding rows ([41.7's notes](roadmap-P41.7-archive-map-notes.md)),
and a plain dump holds none.

## What a first read over an entry changes (41.8)

- **`record_rows` numbers a `COPY` block's lines from the one after its header's**, which is
  a plain dump's: an archive states the `COPY` line in its table of contents, and what its
  data's first line is numbered is to be settled there.
- **A run of no rows is read by what follows it**, blank lines to a `--` comment or the
  source's end. An entry's own source ends, so only the second is an archive's.
- **A query refuses rather than reads**: `Table::settle` maps forward and takes no unread
  block, so a cold query, whose map an archive's open completes, meets
  `Error::BlocksNotRead`. Which blocks it reads, and whether it saves them, is that
  slice's; a database creating TimescaleDB needs its catalog's blocks read before any
  table's, as nothing else says which rows are compressed.
- **Blocks are read in file order, one at a time, and a run by one reader**, where a pass
  over a plain dump cuts a run into pieces (D199). `COPY` blocks go to the leader as they
  do there.
- **The read blocks of a strict parse's map are checked before its unread ones are read**,
  which names the first refused field in file order only while the read ones come first. A
  query saving a later block alone would break that.

## What a failure keeps (41.11)

- **A read that fails keeps what the throttle last saved**, as the mapping pass does, not
  every block before it; an interrupt saves all of them.

## What moved for a plain dump

- **`DumpIndex::blocks` and its kin yield read blocks alone; `listed` yields both**, and is
  what anything naming tables walks. A new reader choosing the first answers for a map
  with unread blocks as though they were absent, so it must say how many it left.
- **The manual says nothing of it**: only an archive's map holds one, which 41.12 writes up.
- **A run's re-read tells its scanner whether its recorder reads rows**, as the mapping
  pass does (D193), a first read needing it: a query's census of a run whose columns hold
  no array now has each tuple checked and no row written.
- **No count pair was taken.** Past that, a first read and a re-read share their functions,
  and what changed in them runs a block or a run, never a chunk.
