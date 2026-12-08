# P18.1 — the zstd resume, proven: notes

What `18.4` and `18.5` inherit from the proof
([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "How a
single streamed frame becomes seekable"). The mechanism is D283, the libzstd
behaviour it rests on RT31; this records what those cannot.

## What landed

`crates/pgdt-zstd-seek`, a leaf with no member linking it: `Resume`, fed the
frame's bytes from a block boundary, given the frame's window, an `Entropy` —
the Huffman description, the three sequence tables, the repeat offsets — and
the plaintext before the boundary. It holds no walker: who fills an `Entropy`
is `18.4`'s.

- **The oracle is a frame builder of the tests' own**
  (`tests/frame/`), written from RFC 8878 rather than from the crate: it takes
  every literals and table mode a test names, and records each boundary's state
  by construction. libzstd's whole-frame decode of its output is the plaintext
  every resume is held to, so a builder bug shows as a frame libzstd refuses.
  libzstd's own encoder repeats only a table it described (RT31), so only such
  frames reach a repeat of an RLE or a predefined table.
- **Covered**: every boundary of one scripted frame stepping each table through
  described, predefined and RLE, each repeated, across raw, RLE and
  sequence-less blocks, and every literals mode; every boundary of 150 seeded
  random frames, windows 4–32 KiB, history longer than the window cut to it,
  every repeat-offset code after literals and after none; libzstd's streamed
  frames at levels 1, 3, 19 and `long` resumed at their first block. Each fed in
  three input and output sizes, down to a byte at a time.

## Negative results

- **An RLE table as a one-symbol distribution does not resume**, as the spec
  first proposed. A repeat of an
  RLE table reads its state with no bits, a dictionary's table with five or
  more, so the block is misread: libzstd reports corruption
  (`an_rle_table_as_a_one_symbol_distribution_does_not_resume`). The
  restatement in D283 replaced it.
- **libzstd refuses a run of steps that take and write nothing**
  (`noForwardProgress_inputEmpty`, after 16), so a resume steps it with no input
  only where its last step filled the room it was given (`Resume::owed`). A
  caller polling an exhausted resume gets a zero step, never that error.

## What `18.4` inherits

- **The walker fills `Entropy` with bytes, never re-derived tables**: a
  Huffman description from its header byte on, an FSE description as
  `ncount::measure` bounds it. `block::restate` already reads a block's
  literals section and sequences header to the descriptions' ends, which is
  the walker's first half; the repeat offsets need the sequences decoded.
- **No checkpoint is placed where its resume is refused.** libzstd refuses a
  compressed block past `min(window, 128 KiB)` (`ZSTD_blockSizeMax`), and the
  restatement adds a byte per repeated RLE table, so a block within three bytes
  of that limit, first after a checkpoint to carry sequences and repeating an
  RLE table, is `Error::Restated` at read time. The walker reads that block's
  modes byte as `block::restate` does and moves such a checkpoint to the
  nearest boundary whose resume is accepted; the resume does not widen its
  declared window to admit it, the 128 KiB limit needing the move anyway.
- **A checkpoint at a frame's start is the frame's header, not a block**:
  `Resume` takes block boundaries only, so a unit opening at a frame start is
  decoded from its own header with no dictionary, or the walker records the
  first block's boundary with `Entropy::frame_start()` and an empty history, as
  `libzstd_s_streamed_frames_resume_at_their_first_block` does.
- **A resume is fed no further than the frame's last block**: its header
  states no checksum, so a frame's checksum after it would be read as another
  frame.
- **Each resume copies its history twice**, up to the window: into the
  dictionary it builds, and libzstd's copy of that (`load_dictionary`), the
  first dropped once loaded — for a `long` frame 128 MiB a copy, beside the
  caller's own. `18.5`'s charge counts it; libzstd's by-reference load would
  drop one copy and is not tried.
