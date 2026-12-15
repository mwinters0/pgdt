# P42.4 — A directory's uncompressed files read: notes

What the next slices inherit. The decisions are
[`../design/decisions.md`](../design/decisions.md), "D311" and "D312".

## What is there to build on

- **`entry_source` (`block_source.rs`) answers an `EntryRead`**, `Framed` over a custom
  archive's chunks or `File` over a directory's `EntryFileSource`, so the back-fill, a
  query's census and the replay all reach a file through `block_source` as before.
- **A compressed file is refused by `ArchiveRefusal::FileCompressed` in two places**:
  `entry_source`, for a file of rows, and `Places::find_objects`, for a listing. 42.5
  removes both, with the manual's row.
- **`announce_entry_decode` charges a directory's codecs from no head**, a file starting at
  no place in the file the source reads; so a zstd file is charged the least a zstd
  decode takes. Every compressed file of rows still makes the unstated count one reader.
  42.5 sizes zstd's by its first file's head, read through `EntryFileSource`.
- **`pgdt-fixtures` makes what a person would**: `decompressed_directory` writes each
  file decompressed under its bare name, and `extracted_tar` lays a tar's members out as
  `tar xf` would.

## What the spec does not say

- **A `COPY` file ending just after its `\.`, its newline gone, is refused, not read
  whole**: the serial scanner raises `UnendedCopyTerminator`, which is no sign of a short
  file, and the parallel one `UnterminatedCopyBlock` (`KD177`), which is. Neither is a dump
  `pg_dump` writes.
- **A file of `INSERT`s cut inside a statement is found short as one cut on a statement's
  end is** (`inserts_whole`): no two newlines follow where the run's read ends.
- **A query answers for no large object**: the check of their files is a parse's alone,
  in `Places::finish`, after every table.
- **A listing's line naming a path is refused as an entry naming one is**
  (`ArchiveRefusal::FileName`), and one that is no `<oid> <name>` by its byte in the
  listing (`EntryDamaged`), as `pg_restore` fails on both.
- **An extracted tar reads whole at every major**, its listings found under `pg_dump`'s
  names (I117).

## Held against the build before it

`CACHE_FORMAT_VERSION` is 127: a cut entry now also says its directory's file is short.
No plain dump's path changed past one `Option` asked a block an entry might hold, so no
count pair was taken.
