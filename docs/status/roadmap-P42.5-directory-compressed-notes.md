# P42.5 — A directory's compressed files read: notes

What the next slices inherit. The decision is
[`../design/decisions.md`](../design/decisions.md), "D313".

## What is there to build on

- **`EntrySource::in_file` decodes a whole file as an entry**, over the `EntryFileSource`
  of it, so what the archive is stays the archive's. `walk::Entry::file` is the framing:
  no head, no chunks, its end the file's. `EntryRead::File` holds either source.
- **`HeldIn` says how a gzip stream is framed**: a custom archive's chunks hold a zlib
  stream, a directory's file a gzip file of members. 42.8's whole-file decoders need none
  of it, a tar's members being uncompressed.
- **`directory/decoded.rs` is a `Read` over a file decoded in order**, what `toc.dat` and a
  listing are read through. `DirectoryFiles::contents_length` is `toc.dat`'s plaintext,
  which the map tiles; the open asks it and no `stat`. A listing is read in
  `directory/listing.rs`, apart from `files.rs`: the read contract names
  `DirectoryFiles`, and an edge from there to the codecs closes a module cycle.
- **`announce_entry_decode` sizes a directory's zstd decode by its first file's head**,
  read through that file's `EntryFileSource`.
- **`pgdt-fixtures`' `compressed_directory`** compresses each file of a directory by hand
  under one codec, as `gzip mydb.dir/*` does.

## What the spec does not say

- **A file ending inside its compressed stream is cut short** (`NotWhole::Short`), its
  table alone condemned, even where its rows and `\.` decode whole and only the trailer
  is gone (D313). `Short`'s message then says the file ends before its rows do, which is
  false; `M397` rewords it.
- **`pg_restore` reads two `.gz` files pgdt refuses as damaged**: one with bytes after its
  gzip stream, and one that is no gzip at all (`KD243`).
- **`pgdt info --map` names a compressed `toc.dat`'s spans `toc.dat`**, at offsets in its
  plaintext, the name looked for and not the one found.

## Held against the build before it

No plain dump's path changed: the walk and the decode are reached through an archive's
entry alone, and an archive's open asks `toc.dat`'s length of the source it opened rather
than `stat`ing it again. So no count pair was taken. Nothing persisted changed, so
`CACHE_FORMAT_VERSION` stands.
