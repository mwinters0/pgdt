# P50.5 — A directory's compressed files by index: notes

A table's compressed file in a directory archive is read by the first pass and the compressed source a compressed dump
is read by, its index a row of the dump's table once a read has finished it, saved and loaded with the cache; the
decisions are [`decisions.md`](../design/decisions.md), "D313" and "D333". The cache's format is bumped.

## What the slices after inherit

- **For 50.7, `CompressedEntry` (`source/entry/compressed.rs`) is one opening away from a custom entry's source**: past
  `open`, all it names of its stream is a `Positioned` and a name for its status lines. gzip's first pass is the
  exception: `EntryCodec::first_pass` asks the stream its length and fails where it states none, which is where 50.6's
  serial adapter goes.
- **For 50.7, a load asks how many bytes each entry's stream is stored in** (`OpenedDump::load_entry_indexes`), a
  directory's file's size answering it in the cache (`entry_indexes`). An entry with an index and no file of its own
  contradicts the cache today, so a custom entry needs its stored length from its places there.
- **For 50.7, `EntryCharge` still has two makers.** `EntryCharge::decoding`, a decode and the answer kept beside it, is
  the custom entry's alone, and goes with its decode; `EntryCharge::passing` is what stays.
- **For 50.7, an entry's end must be read by the read that finishes its rows, or kept.** `read_out` and `inserts_whole`
  go on past the rows after the pass has handed over; the last bytes a pass answered are kept for them, or a parcel
  would be decoded a second time an entry.
- **For 50.9, an archive with a compressed entry still recommends one reader**, however many of its entries are indexed
  (`LocalFileSource::default_workers`): the split is a stated `--jobs`' alone until then. What each stream allows is
  already its own source's `partitions`.
- **An index is saved by the save of the read that built it.** A replay whose entry has none, its cache's map complete,
  passes it, reads by the index after, and writes nothing. No cache this build writes is short of one that way.

## What else moved

- **A zstd header cut short is `Truncated`**, in `pgdt-zstd-seek` as in `pgdt-lz4-seek`, so an entry's file ending
  inside its first header is cut short like any other. It said the magic was wrong.
- **A refusal inside an entry names the plaintext it had reached**, a position in an entry counting that; a file's still
  names the frame's own byte.
- **`directory/decoded.rs` is `directory/small_file.rs`**, for what it reads: `toc.dat` and a listing.
- **A first pass says nothing of a small entry.** Its start and end are said once it is read past a checkpoint's
  spacing.
