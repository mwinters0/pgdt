# P18.6.2 — the seekable format in `pgdt`: notes

What `18.6.3`, `18.7` and `18.8` inherit from holding `pgdt` to zstd's seekable
format as `zeekstd` writes it
([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "Every
shape, one layout", "Fixtures and oracle"). The open is D291, the index D290.

## What landed

- **`pgdt`'s tests, over `zeekstd` 0.6.2's files** (`common::zstd_seekable`,
  a dev-dependency pinned as `pgdt-zstd-seek` pins it, with `zstd-safe` 7 for
  a stated window): `tests/zstd_source.rs`'s
  `a_seekable_zstd_dump_is_indexed_from_its_table_and_reads_as_its_plaintext`
  (every major's `compress-zstd` plaintext in 1 KiB frames: cold `query`,
  `parse`'s status lines naming `zeekstd`'s own frame count, `info` parity,
  warm `query`), `tests/determinism.rs`'s
  `a_seekable_zstd_dump_writes_the_serial_cache_at_every_stated_parallelism`
  (serial, default, eight readers and the library's starved leg, one cache),
  and `tests/remote.rs`'s
  `a_remote_seekable_zstd_file_is_passed_and_answers_what_its_table_read_answers`.
- **D19's warning in a seek table's words**: an index read off a table
  (`ZstdIndex::is_from_seek_table`) warns `CompressedContainer::Zstd {
  seek_table: true }`, naming smaller frames under a smaller window, where it
  told a seekable file to become one. Held by
  `a_seekable_zstd_file_too_coarse_to_seek_by_is_warned_in_its_own_words`,
  over one 52 MiB frame and over 2 MiB frames declaring an 8 MiB window.

## What later slices inherit

- **A fetched seekable file's D19 warning still names the seekable format**:
  its index is a pass's (D291), carrying no `Start::Seekable`, so a wide unit
  reads as any streamed frame's. `18.6.3`, reading the table for its
  checksums, is where the pass could say it met one.
- **`zeekstd` at a level declaring more than a 2 MiB window coalesces its
  frames twelve windows apart** (D290's spacing), so such a file is one
  coarse unit per 96 MiB at an 8 MiB window and warned, its 2 MiB frames
  notwithstanding; under "Decisions worth another look". `18.7`'s readings
  and `18.8`'s manual section describe whichever the review settles.
