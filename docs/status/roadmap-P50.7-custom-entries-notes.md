# P50.7 — A custom archive's compressed entries by index: notes

A table's compressed entry in a custom archive is read by the first pass and the compressed source a directory's file
is, over its chunks put back together by position, its index and the places it is entered at saved with the cache; the
decision is [`decisions.md`](../design/decisions.md), "D334", and "D333" now covers both. The entry's own decode is
gone, and the cache's format is bumped.

## What the slices after inherit

- **For 50.8, `ArchiveEntry::places` is empty for an uncompressed entry**, and its last place is where the chunks end:
  the offset the plaintext's length, `at` the length of 0. `Walk::or_from` begins a walk at a `ChunkPlace`, and
  `Walk::take_telling` says each chunk met. What an uncompressed entry lacks is who picks a place, no parcel telling it,
  and a way to hand its source the map's, `block_source` passing none: a compressed entry's come from the dump, filed
  beside its index (`OpenedDump::file_places`), and an uncompressed one has no index to be filed beside.
- **For 50.8, `StreamIndex::of_dump` leaves out an index whose entry has no places**, and a load refuses one
  (`EntryStored::Chunks`, empty). A place on an uncompressed entry meets neither, no index naming it.
- **For 50.9, a custom archive is where a directory is**: one reader recommended, its indexed entries' pallets split
  only under a stated `--jobs`.
- **For 50.11, koji's caches are of an older format and refused**, so each archive is parsed again before a query of it
  reads by index.
- **For the wrap, `archive-entries` is of the build before**: `measurements.md`'s prose under it describes an entry
  decoded by one reader on a repeat query, which no longer happens at a stated `--jobs`. Neither a first parse nor a
  repeat query of a custom archive has been timed since.

## What else moved

- **Two kinds of parcel start reach a stream**: a kept checkpoint's and, zstd's alone, one the parcel spacing owes
  between two (`pgdt_zstd_seek::ForwardStep::parcel_start`). gzip's and lz4's are all checkpoints, kept or withdrawn.
- **gzip's parallel pass tells no parcel**: it reads a file, whose bytes are where they say.
- **A small compressed entry's check is met by its first read**, a parcel being decoded whole: a `LIMIT` over a damaged
  one-parcel entry is refused where it answered.
- **A save rewrites the archive's record whenever an entry's places are told**, the journal writing it whole each time
  its `Arc` changes. A throttled save over an archive of many entries so writes it once a save, as it does one stating
  no places ("D307").
- **zstd's parcels can be long**: a run of blocks sharing one entropy table is one parcel, so a read of it reads as much
  of the archive, whatever the spacing.
