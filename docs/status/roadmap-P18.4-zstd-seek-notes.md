# P18.4 — `pgdt-zstd-seek` completed: notes

What `18.5` and `18.6` inherit from the leaf crate
([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "How a
single streamed frame becomes seekable", "What the cache holds"). The index's
shape is D286, the libzstd behaviour its engine leans on RT33; this records
what those cannot.

## What landed

`crates/pgdt-zstd-seek` beside 18.1's `Resume`, its API `pgdt-lz4-seek`'s
shape over zstd's framing: `Forward` (`new`, `resume`, `read`, `window`,
`index`, `finish`), `Index` (`from_parts`, `unit`, `unit_at`, `size`,
`largest_window`), `UnitTask` (`decode`, `begin`), `UnitRead`, and
`Checkpoint::entropy`; `Descriptor::read`, `Magic::of`, `spacing` and the
format's constants.

- **The walk** (`walk.rs`, `walk/sequences.rs`): each block's literals
  section to its Huffman description and size, its sequences section to its
  tables, and its bitstream through FSE tables built as libzstd builds them,
  for the lengths and the repeat offsets. No literal is decoded.
- **The oracle**: libzstd's frames at levels 1, 3, 19 and `long`, with and
  without a checksum, a stated size and concatenated with skippable frames
  (`tests/index.rs`); 18.1's frame builder, whose state at every boundary a
  checkpoint's window is held to; hand-framed headers and blocks for each
  refusal and for the boundary a resume would refuse (`tests/refusals.rs`).
  Every unit decodes alone, whole and a byte at a time, and a pass resumed at
  every checkpoint builds the uninterrupted index.

## What `18.5` inherits

- **The spacing is the caller's to derive before the pass**:
  `spacing(CHECKPOINT_SPACING, window)` over the first frame's
  `Descriptor::read`, read behind any skippable frames as `Origin`'s probe
  reads them; the index persists it, so a resumed pass derives nothing. A
  later frame declaring a wider window keeps the first frame's spacing.
- **A checkpoint's window is the state it carries**: the entropy in the
  crate's encoding, then the history — `Start::Block`'s `entropy` and
  `history` lengths, summed by `Checkpoint::window_len` — so the spill and
  the cache's window section take it unchanged. The encoding is the crate's
  and would bump `CACHE_FORMAT_VERSION` if it changed.
- **What a decode holds, for the charge**: a pass, libzstd's context with
  its buffer of the frame's window and a ring of up to one window; a unit
  decode at a block checkpoint, its window as handed, libzstd's copy of the
  dictionary `Resume` builds from it and the context's own buffer, the
  dictionary itself beside them while it loads; one at a frame's start, the
  context alone. `Index::largest_window` is a complete
  index's widest frame, as lz4's largest descriptor is (D285).
- **A stated content size answers `Exact` at open only for a one-frame
  file**, as lz4's: nothing short of a pass says no frame follows.
- **A frame read from its header is checked by libzstd** — its checksum and
  stated size; one entered at a block checkpoint is not, its checksum skipped.
  `pg_dump`'s frames carry neither.

## Negative results

- **Holding a boundary until a later block settles its resume is not a
  function of the file alone** unless every boundary of the held run is held
  with it: the first version held one, and a pass resumed inside the run
  placed a checkpoint the uninterrupted pass had passed over. Each boundary
  is now decided by its own state and the block after it (D286).
- **A single-segment frame's window is its content size**, which may be
  smaller than the repeat offsets every frame starts with; a resume inside
  one declares the least window a descriptor states instead
  (`Descriptor::resume_window`).
- **libzstd keeps the frame's last input byte back** while the last block's
  plaintext is unwritten (RT33), so a block's bytes are fed until all are
  taken, not until its plaintext is out.
- **Each block is copied once into the engine before libzstd sees it**,
  being walked whole first; nothing measured it against the decode.
