# P42.3 — A directory opened: notes

What the next slices inherit. The decisions are
[`../design/decisions.md`](../design/decisions.md), "D309" and "D310".

## What is there to build on

- **`DirectorySource` is the dump's source**: it reads `toc.dat` and recommends
  readers as a plain file does. `ByteRangeSource::directory` gives its
  `DirectoryFiles`, which finds names. 42.4 gives each entry a source over its own file,
  which `ArchiveEntry::file` names and which reads from zero, never from
  `EntryData::At`.
- **`rows_read` (`block_source.rs`) is the one refusal of a directory's rows**, asked by
  `block_source`, by a first read reaching an entry (`Places::reach`), by a parse
  answering for the large objects (`Places::finish`) and by `announce_entry_decode`,
  which charges a directory nothing. 42.4 removes it, with
  `ArchiveRefusal::DirectoryRows` and the manual's row.
- **A missing file is `EntryData::Cut` with `EntryFile::found` `None`**; one short will be
  `Cut` with a name. `EntryCut`'s sentence, `mark_cut` and `Places::finish`'s walk all
  speak of one file whose later entries are cut too, and no directory's are.
- **`info`'s `archive:` line counts missing files alone**: 42.4's short ones fall through to
  a custom archive's sentence.

## What is refused until a later slice

- **A compressed `toc.dat`** (`ArchiveRefusal::ContentsCompressed`), 42.5's to decode.
  `DirectoryFiles::contents` raises it, and the map's spans then count in its plaintext
  while its stored size is the file's, and `directory::place` takes one number for both.

## What the spec does not say

- **A cache says nothing of a directory with no `toc.dat`**: the open refuses it as no
  archive before any cache is compared.
- **A symbolic link leading nowhere is a name not there**, and the next suffix is tried, as
  `pg_restore` does (`InitDiscoverCompressFileHandle`); one leading anywhere is refused.
- **A listing's own change goes unseen**, the spec leaving it out of the identity, so a
  cached map can state a listing's old size. Nothing reads by it.
- **A file is found for the map, then again for the watch**: one that grows between the two
  leaves its block's stored size short. A reader takes its file's end from the file.

No plain dump's path changed past one `is_dir` an open, so no count pair was taken.
