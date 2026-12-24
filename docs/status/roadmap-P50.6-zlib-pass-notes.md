# P50.6 — A zlib stream's first pass: notes

A zlib stream, a custom archive's gzip entry, is passed by the serial first pass lz4's and zstd's are
(`ZlibFirstPass`, `compressed/deflate/first_pass/serial.rs`), its end told or met; the decisions are
[`decisions.md`](../design/decisions.md), "D305" and "D326". The cache states a gzip index's framing and each parcel's
Adler-32, its format bumped. Only tests run the pass yet: every entry read by index is a directory's file.

## What the slices after inherit

- **For 50.7, `HeldIn::Chunks` is all a custom entry's opening says**: `EntryCodec::first_pass` and `pass_charge` take
  it, and pass a gzip stream as zlib, no codec's needing the stream's length. `CompressedEntry` says `HeldIn::File` in
  both places, for a directory's.
- **For 50.7, a zlib index loads as any gzip one does** (`OpenedDump::load_entry_indexes`), and one offered for a dump's
  own file is a mismatch (`CompressionIndex::describes`). Nothing holds an entry's loaded index to the framing its
  archive implies: its stored length and then its first pallet's header refuse one of the other.
- **For 50.7, `EntryMethod::Gzip` re-frames an archive's entries as zlib streams**, 1.14's level included, and
  `every_entry_s_rows_are_its_plain_twin_s` reads each; none is wider than a checkpoint's spacing, so that test reads
  past no first pallet until an entry is widened.
- **For 50.10, both gzip passes share `DECODE_BYTES` and `SPILLING`**, and `pgdt_gzip_seek`'s two decodes each answer
  two `Decode` traits: `inflating.rs`'s, which a step waiting for a task needs, and the serial pass's. Their decodes
  behind the frontier differ in what is resumed over: the parallel pass's index is cut to its last checkpoint first.
- **A zlib pass has no constructor over a saved index**, none being saved of an entry unfinished ("D333"). The decode
  behind its frontier does resume in the open pallet, so the framing's resume is exercised.
