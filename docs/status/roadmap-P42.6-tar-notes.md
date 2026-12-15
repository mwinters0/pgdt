# P42.6 — A bare tar: notes

What the next slices inherit. The decision is
[`../design/decisions.md`](../design/decisions.md), "D314".

## What is there to build on

- **`ArchiveFormat::Tar` is an archive stating no place**: its open (`archive/tar.rs`)
  reads `toc.dat` behind the first header, every entry holding data `Unplaced`, and the
  pass finds each by D307's `Frontier` as it does a piped custom archive's.
  `ContainerKind::Tar` beside it; `CACHE_FORMAT_VERSION` is 128.
- **`pgdt-io`'s `source/tar.rs` holds the tar's bytes**: `TarBlock` reads a header as
  `pg_restore` does, `Hop` goes from where the last entry ended to its member, `member_end`
  walks to where one ends, `tar_ends_whole` reads the two closing blocks. `MemberSource`
  (`EntryRead::Member`) reads a member as the file's bytes and asks the file everything
  else, so it is as many readers as the file recommends.
- **`MemberSource::partitions` shifts by the member's data offset only once its header is
  read**, which `extent` does. A plain file ignores the range; 42.8's compressed file does
  not, so a plan over one must have asked the extent first.
- **`opens` takes any ustar header for an archive**, so a tar fetched or under a whole-file
  compression is refused by the preamble scan as `Remote` or `Compressed`, whatever tar it
  is. 42.8 replaces the second.
- **`pgdt-fixtures`' `tar_members` and `tar_of`** take a tar apart and make one again, as a
  person would with `tar`.

## What the spec does not say

- **A tar whose data is out of order is refused as cut, not as damaged**: the hop passes over
  a member named otherwise, so a later entry's member read past is not found again and the
  file ends ahead of it. `pg_restore` says "out of order" there (I120).
- **`toc.dat` alone is a tar whose every entry is unplaced**, its first entry holding data
  cut by the first parse, as a piped custom archive's is.
- **A tar ending in its zeros reads none of its large objects**, so one cut inside an object
  and then ending on 1024 zero bytes of that object's own passes as whole (`tar_ends_whole`).
- **`pgdt info` over a tar no parse has read** says no place is known, in its own words rather
  than a piped archive's, a tar never stating one.

## Held against the build before it

A plain dump's open reads the file's first 518 bytes where it read 6, once, and tests them for
a tar header; nothing on a reader's path changed, so no count pair was taken. A file shrinking
below that under a run is met at the open, so `pgdt-query`'s `tests/identity.rs` gives its dump
a longer preamble to keep the preamble's own read the one cut short. A custom
archive's and a directory's maps are unchanged (`tests/archive.rs`'s fixtures, every one).
