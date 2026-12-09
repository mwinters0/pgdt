# P18.6 — the seekable format in `pgdt-zstd-seek`: notes

What `18.6.1` and `18.6.2` inherit from reading a seekable-format file's index
out of its seek table ([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md),
"Every shape, one layout", "What checks a unit", "Units of many frames, and what
is refused"). The index's shape is D290, the format RT35; this records what
those cannot.

## What landed

- **`pgdt_zstd_seek::Footer` and `SeekTable`** (`seekable.rs`), sans-IO as the
  rest of the crate: `Footer::read` over the file's last `FOOTER_LEN` bytes
  (`None` for a file not ending in the magic), `SeekTable::read` over
  `Footer::table_range`'s bytes, then `SeekTable::index(base, heads)` over each
  entry's `SeekTable::head` — at most `HEADER_MAX` bytes at its offset — and
  `SeekTable::window(checkpoint)` for a unit's window.
- **`Start::Seekable { entries, checksums }`**: a unit of the table's entries,
  its window those entries as the file holds them (`entries.rs`), no CRC-32;
  `Index::from_parts` refuses one beside another kind of checkpoint, spanning no
  entry, carrying a CRC-32 or in an incomplete index.
- **Each frame held to its entry by the decode** (`engine/listed.rs`): where it
  begins, its compressed and plaintext lengths (`Error::IndexMismatch`) and,
  where listed, the low half of its plaintext's XXH64 (`Error::FrameCheck`), a
  skippable entry alike; a skippable frame past the unit's entries is the table
  itself, which the last unit reads through, its range ending at the file's end
  as a pass's index does.
- **`pgdt-io`'s persisted `ZstdIndex`** carries the new start
  (`a_seek_table_s_index_reads_back_as_its_checkpoints`); `CACHE_FORMAT_VERSION`
  114. Nothing in `pgdt-io` builds one yet.
- **Tests**: `tests/seekable.rs` over `zeekstd` 0.6.2's files, with and without
  each frame's own checksum, and the same frames under a hand-written table
  carrying checksums or listing skippable frames; `src/seekable/tests.rs` for
  the footer's and table's refusals and the placement.

## What `18.6.1` inherits

- **Reading a table costs two reads and one per entry**: the footer, the table,
  then each entry's head, which a unit decode's charge needs (D290). A local
  opener reads them as `walk_file` reads BGZF members' headers
  (`file.rs`, `walked_bgzf`); `SeekTable::index` takes the heads as any
  iterator of byte slices, in entry order.
- **The spacing is `index`'s to derive**, `frame::spacing` over the first
  frame's window as a pass's caller derives it, so the caller hands
  `CHECKPOINT_SPACING` as `base`.
- **A unit's window is read back from the `SeekTable`**: an opener with no cache
  holds the table — its entries, plus 16 bytes an entry of offsets — as the
  `WindowProvider`, and a save writes each window into D114's section like a
  pass's. A complete index with windows is what `ZstdCodec::over` takes.
- **A fetched file**: its first pass reads the frames and skips the table, so
  its index is a pass's — block checkpoints where a multiple of the spacing
  falls inside a frame — and checks no table checksum. The spec's "What checks
  a unit" asks a first pass to verify the table's; nothing here does it, and a
  pass meets the table only after every frame.

## Negative results

- **`zeekstd` writes no entry checksum**, its descriptor byte always zero, so
  the spec's "seekable files with and without checksums" from it alone is
  untestable; the tests rewrite its table over its frames.
- **`zeekstd` 0.6.3 cannot be taken**: it asks for `zstd-safe` 8.2, past the
  `=8.0.0` pin RT31 is read against; 0.6.2 builds on the `zstd-safe` 7.3.0
  DataFusion already locks. Its frames declare the level's window, 2 MiB at
  level 3, so the tests hand it a context declaring 1 KiB through a
  `zstd-safe` 7 dev-dependency, renamed `zstd-safe-7`.
- **A table's index and a pass's agree only where each multiple of the spacing
  falls on a frame's start**: a pass begins a unit at the first block boundary
  past it, the table at the next frame. Both are complete and valid for the
  file; which one a cache holds depends on the arm that built it.
