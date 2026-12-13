# P41.9 — zlib's framing: notes

What the next slices inherit. A zlib stream is `pgdt_gzip_seek::Framing::Zlib`, its reasons
[`../design/decisions.md`](../design/decisions.md), "D305". The oracle is the gzip member
holding the same deflate data: a stream's index is that member's moved by the header's
difference, at every level `flate2` writes (`forward/tests/zlib.rs`).

## For a gzip entry's reader (41.10)

- **`Forward::new(Framing::Zlib, spacing)` is the pass**, fed an entry's de-framed chunks.
  It starts no thread and wants no length, so an entry, which states none, feeds it as it
  is read, and `finish` is what says the stream was whole: an entry whose chunks end
  inside it is `Error::Truncated`, and one whose chunks go on past it
  `Error::PastStream`, both at offsets in the entry's compressed bytes.
- **The trailer is compared as the pass reads it, by the step reaching it**, which can be
  after the step that wrote the last plaintext: a reader that has its last row has not yet
  compared the stream, so it is read to its end before what it read is saved
  ([41.8](roadmap-P41.8-uncompressed-entries-notes.md), "Under another method").
- **A pass placing no index is not offered**: one checkpoint a spacing is placed and its
  window copied whether or not the caller keeps either.

## What is gzip's alone

- **The BGZF walk and the parallel pass**, the second with the native inflater's 64-bit
  lookahead, which nothing a zlib stream is read through here runs. Both are facts in
  [P50's inbox](../design/roadmap-P50-archive-speed-inbox.md), "Only gzip's framing is
  inflated ahead, or persisted", beside the length the parallel pass wants and an entry
  does not state.

## What moved for a gzip file

- **`Checkpoint::crc` is `Checkpoint::check`**, a CRC-32 with room for an Adler-32 beside it
  in the bytes a checkpoint already took, so an index costs what it did.
- **No count pair was taken**: none of its rows reads a compressed file. What a gzip
  decode runs anew is one test of the framing for each call of the inflater, nothing a
  row or a byte.
- **The `zlib-ng` and `zlib` engines pass the same tests**, their `adler32` and
  `adler32_combine` being `libz-sys`'s.
