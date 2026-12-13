# P41.7 — An archive's map: notes

What the next slices inherit. The map is built by `pgdt-dump`'s `archive/`, handed over as
`Opened::contents`, its reasons [`../design/decisions.md`](../design/decisions.md), "D303".
Every archive under `fixtures/` is held to `pg_restore --list --verbose` and to its plain
twin by `pgdt-mapping`'s `tests/archive.rs`; `pgdt_fixtures::all_archives` pairs the three.

## What reading an entry finds in place (41.8)

- **`block_source` is the one place that refuses**: a block whose address is in an entry
  answers `ArchiveRefusal::Entry`, so a `pgdt parse` over an archive's rows names the first
  entry holding any and saves nothing. The arm, the variant and their tests go as the source
  lands. It takes an address, whose entry gives a place in `DumpIndex::archive`'s entries,
  where the data's start is: the source needs that and the method handed to it.
- **A query never reaches it**: `Table::settle` finds the map whole and answers
  `Error::BlocksNotRead`, whose advice to map the dump again is wrong of an archive until a
  parse reads one. `Dump::opened` takes an archive's contents too, and the DataFusion
  provider refuses ahead of it where there is no cache (`datafusion-pgdump`'s `dump.rs`).
- **A block's start is 0, 0 and the file's first line**, its end the read's to find. Its line
  is 41.6's open question still.
- **A block's span is its data block on disk**, framing included, from the type byte to the
  next entry's, never the plaintext its offsets count in. Anything taking a span for a
  block's extent, as a plain dump's is, is wrong here; `address` is what to ask.
- **A run lists the columns the schema declares, less the generated ones**, which its first
  tuple replaces (D302).
- **The metadata is folded at the open and kept**: `map_file` leaves an archive's as it found
  it. `DumpIndex::archive` is how anything asks whether a map is one's.

## Where the places are missing (41.11)

- **One unplaced entry unplaces every block's span**, though a cut file's fields could state
  some: `pg_dump` writes either all or none (I110). Placing them is replacing the one
  `Unscanned` stretch with the walk's spans, each block's zero-byte span at the contents' end
  moving to where it is found, and its entry's `EntryData` with it; `check_tiling` admits a
  span of no bytes for an archive's unread block alone.
- **A large-object entry there has no data span**, only its entry's, until it is found.
- **A file cut inside data whose places are set** opens too, each block past the end a span of
  no bytes at it. No `pg_dump` leaves one; a copy that stopped does.

## What the user's record owes (41.12)

- **The manual says nothing of an archive yet.** What it says of `info` is a plain dump's:
  that it needs a cache, and the seven ways it cannot answer, beside which an archive adds
  its refusals. Its `Scan completion`, its own line and `--map`'s dump IDs are pinned in
  `crates/pgdt/tests/snapshots/`.
- **The creation time is the writer's clock with no zone**, which the line says, the header
  stating none.

## What a check found

- **`toc.dat` of a directory states a tar's format**, so that its files can be put in one:
  the byte 5 the directory format has is never written, and the refusal names both.
- **A plain dump writes each `ACL` after every other entry** and a run of large objects as one
  span, so a twin's objects are compared as counts and its `BLOBS` left out.

## What moved for a plain dump

- **`BlockAddress` and `BlockStart` hold their entry's name and are no longer `Copy`**: a
  clone is a null test on a plain dump's. Each is made a block or a piece, never a chunk or a
  row.
- **An open with no cache to load reads the file's first bytes once more**, of a local file
  under no compression alone.
- **No count pair was taken.** Past those two, what changed on a plain dump's path is one
  comparison a line of the prepass, which ends at the first block; no chunk or row of one
  runs anything new.
