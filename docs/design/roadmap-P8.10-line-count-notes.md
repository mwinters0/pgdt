# P8.10 — psql's line count in the map: notes

Slice 8.10 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "The row
unit, and the positions the map records". A cache-format bump
(`CACHE_FORMAT_VERSION` 98): a block's address and the map's frontier each
record a line as psql numbers it (D180, I102).

## What the next slices inherit

- **`BlockAddress::line` is the line `header_offset` begins**: a run's
  `data_offset` is on it, a `COPY` block's on `line.after(1)`. `FileLine` is
  psql's number, 1-based; `past(bytes)` and `after(newlines)` count on from
  one.
- **`Scanner::resume(offset, in_copy, strings, line)` takes the line from
  every caller**, as it takes the strings (D179): the forward pass the map's
  frontier (`DumpIndex::line`), `ChunkedScanner::skip_to` the line its leader
  counted, the back-fill its block's data line. A reader of `COPY` rows that
  resumes inside them knowing no line states `FileLine::FIRST` — an interior
  piece, and the replay's `UNNUMBERED` at a row or a token — and reads no
  number. Where `8.4` and `8.5` teach a reader runs, it states the run's
  line: its address's at `data_offset`, a checkpoint's at a checkpoint.
- **`CopyStart::line` and `RunStart::line`** are the header's and the run's
  first line, a run of no rows' the line just past its entry's last `--`
  line; `Scanner::line` stands at the position.
- **A region the leader closes numbers on by its rows** (`forward.rs`):
  data line plus `row_count + 1`, every row and the `\.` a region closes on
  each ending in an LF (`KD177`). A piece counts no line of its own.
- **`pgdt_dump::internal::line_at(source, address, offset, chunk)`** numbers
  an offset in a block by reading back from its header; `8.4`'s checkpoints,
  each with its line, are what shortens that read.

## Negative results

- **The map builder cannot count a pending comment's lines for the prepass's
  stop**: a run of no rows the file's end closes follows a last line no LF
  ends, and the builder's lines carry no ending, so it overcounts by one. The
  prepass reads the bytes from its stop to the block back instead, one read
  of a comment block a parse.
- **The `Line` event carries no number**: one more `u64` breaks `scan.rs`'s
  size assert on `Event`, every row's move lengthened.
