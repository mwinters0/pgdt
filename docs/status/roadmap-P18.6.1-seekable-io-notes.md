# P18.6.1 — the seekable format in `pgdt-io`: notes

What `18.6.2` and `18.6.3` inherit from opening a local seekable-format zstd
file from its seek table ([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md),
"Every shape, one layout", "What checks a unit"). The open is D291, the index
D290; this records what those cannot.

## What landed

- **`pgdt-io`'s `zstd/seekable.rs`**: `read_table` reads the footer, the
  table, then every frame's head, one read covering each head within
  `INPUT_CHUNK` of the first, and answers `Table::Read`, `Absent` or `Broken`.
  The index carries `TableWindows`, the `SeekTable` and the leaf's index, as
  its `WindowProvider`, so a save writes each unit's entries into D114's
  section and a reload reads them from there. It says `zstd seek table read
  started` and `… complete` as the BGZF walk does, and warns where it stops.
- **`open_local`** reads the table before building a zstd first pass
  (`CompressedFileSource::seekable_zstd`), as it walks BGZF;
  **`CompressedFileSource::open`** opens a seekable file and refuses any
  other zstd file, naming "not in the seekable format" or "its seek table
  does not hold".
- **Tests** (`zstd/seekable/tests.rs`): the index and its windows with and
  without checksums, read whole through the source; `open` and the direct
  opener; a damaged entry and a reserved footer bit each left to a first pass
  that reads the plaintext; a later frame naming a dictionary refused at open;
  a damaged table checksum refused by the decode (`Error::FrameCheck`); heads
  read over many small frames a read and over frames wider than a chunk.
  `pgdt-dump`'s `a_seekable_zstd_file_s_table_is_saved_as_its_windows` saves
  and reloads one. `test_support::zstd_seekable` writes the files by hand over
  libzstd's frames, a 1 KiB window each; `twox-hash` is a dev-dependency for
  the entries' checksums.

## What `18.6.2` inherits

- **`pgdt`'s D19 warning gives a seekable file the wrong advice**: a seekable
  file whose frames are wider than twice `CHECKPOINT_SPACING` is a unit that
  wide, so `ZstdIndex::is_seekable` is false and the diagnostic
  (`pgdt-model`'s `diagnostic.rs`, `CompressedContainer::Zstd`) tells its user
  to rewrite it in the seekable format. Nothing in the index says it was read
  from a table but its checkpoints' `Start::Seekable`.
- **`pgdt info --detail`'s unit and frame counts** are the table's: frames
  counted as the table lists zstd frames, skippable entries not.
- **The status lines are new**: `zstd seek table read started` and
  `… complete`, with `frames` and then `units` and `frames` fields.

## What `18.6.3` inherits

- **A fetched seekable file is read by its first pass** (D291), which skips
  the table as a skippable frame after every frame and checks no entry. The
  call 18.6.3 makes is where the pass gets the table: read at open from the
  file's tail, two ranged reads (footer, then table) before the pass, so each
  frame is checked as it ends; or met at the end, every frame's XXH64 kept
  until then, which checks nothing before the rows are out.
- **The leaf already holds a frame to its entry**: `engine/listed.rs`'s
  `Listed`, which a unit decode from a seek table uses. A pass resumed inside a
  frame cannot hash plaintext an earlier pass decoded, as it cannot compare a
  content checksum (`Forward::resume`).
- **A table that does not hold** is warned of and left to the pass locally
  (D291); a fetched pass sets one aside alike where an entry's lengths
  contradict its frame, and faults where a frame fails its listed checksum
  ([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "Every
  shape, one layout").

