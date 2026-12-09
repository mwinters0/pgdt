# P18.6.3 — a fetched seekable file's pass held to its table: notes

What `18.6.4`, `18.7` and `18.8` inherit from holding a fetched seekable-format
zstd file's first pass to the checksums its seek table lists
([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "Every
shape, one layout", "What checks a unit"). The decision is D292; this records
what it cannot.

## What landed

- **`pgdt_zstd_seek::Forward::check_against(&SeekTable)`** and
  **`Forward::set_aside()`**: the pass holds each frame from its position on
  to its entry through `engine/listed.rs`'s `Listed`, the unit decode's, in a
  mode where an `Error::IndexMismatch` (a frame's place or lengths) drops the
  listing and is kept as the reason, and `Error::FrameCheck` still fails. A
  frame a resumed pass begins inside is not held; the next frame's place
  catches its end disagreeing. `SeekTable::entries_from` hands a pass the
  entries from its compressed position.
- **`pgdt-io`'s `zstd/seekable.rs` `fetch_table`**: the footer, then the table
  where the footer flags checksums, through any `ByteRangeSource`; a table
  that does not hold is warned (`zstd seek table set aside: …`) and dropped.
  `open_remote` calls it before a fresh or resumed zstd pass and hands the
  table to `ZstdFirstPass::fresh`/`resumed`/`spaced`, each taking
  `Option<&SeekTable>`; `open_local` hands none. The pass warns once where its
  frontier sets the table aside.
- **Status lines**: `zstd seek table read: its first pass holds each frame to
  its listed checksum` (with `frames`) at open, and the two set-aside warnings.
- **Tests**: `pgdt-zstd-seek`'s `tests/seekable.rs` (checksums held, a flipped
  one refused at its frame's end, a table set aside three ways, a resumed pass
  inside a frame and at a frame's start); `pgdt-io`'s
  `a_fetched_file_s_table_is_read_where_it_lists_checksums`,
  `a_pass_held_to_its_seek_table_checks_each_frame_s_checksum` and
  `a_resumed_pass_held_to_its_seek_table_checks_the_frames_after_it`; `pgdt`'s
  `a_remote_seekable_zstd_file_s_pass_is_held_to_the_checksums_its_table_lists`
  over `common::zstd_seekable_listing`, which rewrites `zeekstd`'s table with
  checksums (`twox-hash` a dev-dependency, as `pgdt-io`'s).

## What later slices inherit

- **Every uncached fetched zstd file pays one more ranged read**, its last nine
  bytes, before the pass: `a_remote_zstd_frame_reads_by_its_first_pass_and_then_by_its_index`
  asserts it. 18.7 prices nothing over HTTP, so no figure carries it.
- **A fetched seekable file's D19 warning still names the seekable format**
  (18.6.2's notes): the pass now holds the table, but its index is still a
  pass's, so nothing told `ZstdIndex::is_from_seek_table`. A pass places
  checkpoints inside frames, so such a file warns only where its first frame's
  window spaces its units past twice gzip's spacing, as a streamed frame does.
- **18.8's manual section** describes a fetched file's frames checked against
  the table's checksums, and the set-aside warning.

## Negative results

- **Behind the frontier nothing is held to the table**: a closed unit's decode
  is compared against the CRC-32 the pass recorded, and a forward decode
  resumed in the open unit hands out bytes the frontier checks as it reaches
  them, as it already does for a frame's content checksum.
