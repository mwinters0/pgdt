# P18.3 — `pgdt-lz4-seek`: notes

What `18.3.1` inherits from the leaf crate
([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "Where it
lives"). The index's shape is D284, the decoder's behaviour RT32; this records
what those cannot.

## What landed

`crates/pgdt-lz4-seek`, a leaf no member links, its API gzip-seek's shape over
lz4's framing: `Forward` (`new`, `resume`, `read`, `window`, `index`,
`finish`), `Index` (`from_parts`, `unit`, `unit_at`, `size`), `UnitTask`
(`decode`, `begin`) and `UnitRead`, beside `Descriptor::read`, `Magic::of` and
the format's constants. `Checkpoint` names a byte offset, not a bit, and a
block's checkpoint carries its frame's `Descriptor` and first plaintext offset,
so a unit begins with nothing but the window.

- **The oracle is the plaintext and `lz4_flex`'s frame reader**
  (`tests/support/`): every descriptor a header states — four block sizes,
  linked and independent, each combination of block checksums, content
  checksum and stated size — and legacy, skippable and dictionary-naming
  frames framed by hand over `lz4_flex`'s block writer, it writing none of
  them. Every unit decodes alone, whole and fed in pieces down to a byte; a
  pass resumed at every checkpoint builds the uninterrupted index; the index
  is the same however a pass is fed (`tests/index.rs`). Each refusal is held
  by `tests/refusals.rs`.

## What `18.3.1` inherits

- **The leaf stops where the shell begins.** It decodes from bytes it is fed
  and reads no file; the serial pass the shell runs is `Forward` stepped under
  the pass's lock, its windows spilled as gzip's are (D115). A Frame
  checkpoint's window is empty, a linked block's the frame's last 64 KiB, an
  independent or legacy block's empty: `Checkpoint::window_len` says which.
- **What a decode holds depends on the frame**: `Descriptor::decoder_bytes`
  per frame, `DECODER_BYTES_MAX` for a legacy frame's, the most any holds. A
  pass meets frames of many descriptors and is charged at open, so the adapter
  either charges the maximum or reads the first header and re-charges; nothing
  here decides which.
- **A stated content size answers `Exact` at open only for a one-frame
  file**: `Descriptor::read` reads it off the first header, but a later frame
  may follow, and nothing short of a pass says none does.
- **Recognition is the adapter's** (the spec's "Recognition"): `Magic::of` names
  the three magics, and skipping leading skippable frames to the one behind is
  `Origin`'s, the pass reading them again from offset zero.
- **`Error`** carries compressed offsets but `UnitCheck` and `IndexMismatch`,
  which carry plaintext ones, as gzip-seek's does.

## Negative results

- **A unit opening at an end mark holds nothing**, so the end mark is no
  checkpoint; a frame's start is placed only once its magic is read, so a run
  of trailing skippable frames never opens an empty unit. An empty frame after
  the last checkpoint still can: the last unit is then empty, which
  `UnitRead` accepts there alone.
- **A pass resumed inside a frame cannot compare its content checksum**,
  XXH32 having no combine; each unit's CRC-32 is still recorded. `pg_dump`
  writes no content checksum.
- **A block is decoded whole**: `lz4_flex` has no streaming block decode, so
  a block arriving in pieces is gathered first, and one whose plaintext does
  not fit the caller's room is decoded aside and handed out from there. A
  caller feeding whole blocks with room for one copies nothing twice.
