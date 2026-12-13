# P41.8 — An uncompressed archive's entries read: notes

What the next slices inherit. The source is `pgdt_io::EntrySource`, handed out by
`block_source`, its reasons [`../design/decisions.md`](../design/decisions.md), "D304". Every
gzip fixture written again uncompressed is the oracle: `pgdt_fixtures::uncompressed_archive`
changes the method byte and each place and re-cuts the chunks, so `--inserts` entries a few
bytes a chunk, which no fixture holds, are read too, and 41.10 can hold its entries to the
same sweeps (`tests/archive.rs` of `pgdt-mapping` and `pgdt-query`).

## Under another method (41.9, 41.10)

- **`block_source` has the arm to change**, and `ArchiveRefusal::EntryCompressed` and its tests
  go with it. The de-framing is `Walk`, which is handed the file's bytes and fills a buffer:
  what it fills is what a codec reads, its own offsets the compressed stream's.
- **A cold query saves what it read with the watch unfinished** (`ColdPass::settle`), right
  while no entry's bytes carry a check: one read to a trailer not yet compared must be
  compared before that save, as a parse's last one is (`SourceWatch::finish`), and that
  watch asks the file's source alone ([41.3](roadmap-P41.3-block-source-notes.md)).
- **Each ask of `block_source` is a source of its own**: a query's read for the map and its
  replay walk the entry once each, and so does each back-fill of a block.

## Where the places are missing or the data is cut (41.11)

- **`ArchiveRefusal::EntryUnplaced` is the refusal to replace.** The place is read off
  `Archive::entries`, which `DumpIndex::archive` holds behind an `Arc` and a pass takes once
  (`PassContext::within`): one found as the pass runs has to reach the block after it, and
  the map for the save.
- **A file ending inside an entry is `ArchiveRefusal::EntryDamaged`**, naming the dump ID and
  the byte, as a block that is not the entry's is. It is raised as the read reaches the
  cut, the blocks since the throttle's last save lost with it
  ([41.6](roadmap-P41.6-unread-blocks-notes.md), "What a failure keeps (41.11)").

## What the user's record owes (41.12)

- **A cold `query` over an archive leaves a cache of the tables it read**: `info` counts them,
  and `pgdt sql` lists the rest and refuses each until a `parse`.
- **What is read is `pg_dump -Fc --compress=0`'s alone** as this lands, which the refusal says.

## What it holds

- **A reader holds up to 64 KiB of framed bytes beside its chunk**, billed by no term and
  priced by no reading. An archive's speed is unmeasured, as the spec has it.

## What moved for a plain dump

- **A block whose data starts at byte 0 is pruned by its statistics** as any other, where it
  was read whole: only an entry's, or a run opening a hand-written file.
- **A read a compressed chunk refuses is refused for that**, ahead of the blocks it needs
  unread, which no plain dump's map holds.
- **No count pair was taken.** What changed runs a block, a segment or a plan: a replay's row
  loop, the scanner and the file's source are as they were.
