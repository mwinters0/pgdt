# P41.8 — An uncompressed archive's entries read: notes

What the next slices inherit. The source is `pgdt_io::EntrySource`, handed out by
`block_source`, its reasons [`../design/decisions.md`](../design/decisions.md), "D304". Every
gzip fixture written again uncompressed is the oracle: `pgdt_fixtures::recompressed_archive`
changes the method byte and each place and re-cuts the chunks, so `--inserts` entries a few
bytes a chunk, which no fixture holds, are read too (`tests/archive.rs` of `pgdt-mapping`
and `pgdt-query`).

## Each read's own source

- **What a compressed entry adds is [41.10's notes'](roadmap-P41.10-compressed-entries-notes.md)**.
- **Each ask of `block_source` is a source of its own**: a query's read for the map and its
  replay walk the entry once each, and so does each back-fill of a block.

## What the user's record owes (41.12)

- **A cold `query` over an archive leaves a cache of the tables it read**: `info` counts them,
  and `pgdt sql` lists the rest and refuses each until a `parse`.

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
