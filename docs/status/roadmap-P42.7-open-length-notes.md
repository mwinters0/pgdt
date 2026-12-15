# P42.7 — An archive's map over a file whose length is not known: notes

What the next slices inherit. The decision is
[`../design/decisions.md`](../design/decisions.md), "D315".

## What is there to build on

- **`archive::open` maps an archive over a source whose extent is open**, asking the extent
  after its table of contents is read, which may have met the end. `custom::place` and
  `tar::place` take the length as an `Option`; where it is `None` nothing is cut and the map
  ends at the table of contents, or at a custom archive's last stated place.
- **`reach` (`pgdt_dump::internal`) moves a map's end**, stretching the span ending it and
  moving the blocks of unplaced and cut entries with it; a no-op where the map already reaches
  that far, as every map of a file of known length does. `Frontier::of` finds the stretch by
  its body, an empty one included, and `Frontier::place` is told the file's length where it is
  known.
- **`DumpIndex::is_whole`** is what a cache, `Dump::mapped`, `map_forward`'s early return and
  `pgdt parse`'s interrupt message ask: an archive's map lists every block whatever its extent.
- **`Places` tells the map what the source knows** before it places, cuts or takes the rest of
  a tar (`known_end`); a block it reads moves the map's end to its data's end; and a parse's
  `finish` reads on from the source's `at_least` to the end first (`read_on`), so a parse's
  map is the plain file's and its cache's extent exact.
- **`pgdt-fixtures`' `OpenUntilEnd`** is the open-extent source `pgdt-query`'s
  `tests/open_extent.rs` had, moved behind `mapping`; a read asking no bytes no longer reports
  the end, which `MemberSource` asks at a member's end.

## For 42.8

- **`open` still answers `None` for a source with a compression index**, the line 42.8 lifts
  for a local whole-file compression. Its first read is `FIRST_READ`, the read 42.8 measures.
- **`.xz` states its length from its seek table at open**, so none of this applies to it; a
  gzip member's, an lz4 or a zstd file's first pass is where the map's end is open, and there
  `read_on` decodes only what lies past the last read.
- **`tar_ends_whole` answers `false` over an open extent**, so a query's walk hops a tar's large
  objects to their listing; a parse's `read_on` has made the length known before its walk.

## What the spec does not say

- **A cold query leaves the map's end open where nothing read to it**, saving a cache with an
  open extent that a dump reads through, and over which `pgdt info` counts no stored bytes, the
  last entry's end being the file's.
- **A custom archive stating its places is not cut at the open where its length is not known**:
  a place past the file's end is met by the read of that entry, refused as a cut.
- **No `CACHE_FORMAT_VERSION` bump**: a map of a file of known length is saved as it was, and no
  earlier build could save an archive's map over an open extent.

## Held against the build before it

Every custom, directory and tar archive test unchanged; `tests/open_extent.rs` parses each
`edge_cases` archive at three majors, the large objects' at two, and the `statistics` schema's
tar and uncompressed archive, whole, piped and cut past the open's first read, over an open
extent and a plain file, holding the results and the saved caches equal. A plain dump's open
now asks no extent; no reader's path changed, so no count pair was taken.
