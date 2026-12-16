# P42 — `--format=directory` and `--format=tar`: notes

What P50 inherits, and what the spec does not say. The decisions are
[`../design/decisions.md`](../design/decisions.md), D308 to D316; the formats are
[`../design/postgres-invariants.md`](../design/postgres-invariants.md), I115 to I121; what is
owed to speed is [P50's inbox](../design/roadmap-P50-archive-speed-inbox.md).

## What both formats are tested against

- **Every schema has a `directory.dir/` and a `tar.tar` at every major**, off the load its
  `default.sql` and `custom.dump` come from, and `edge_cases` alone the variants:
  `directory-uncompressed`, `directory-lz4` and `directory-zstd` (the last two from 16),
  `directory-inserts` and `tar-inserts`, whose twin is `inserts.sql`. The `.list` beside each is
  `pg_restore --list --verbose`'s.
- **What a person does to an archive is done by a test to a copy**, by `pgdt-fixtures`:
  `decompressed_directory`, `compressed_directory`, `extracted_tar`, `tar_members` and `tar_of`,
  and `compressed_as` for a whole file, `.xz` in blocks of 4 KiB so that a fixture is several.
  `OpenUntilEnd` is a source whose length is unknown until its end is read.
- **`scripts/directory_archive.py <path> [--entries]`** prints a directory's or a tar's header,
  entries and files, finding a file as `pg_restore` does.
- **`pg_restore` is no oracle for a tar cut inside a member**: it never returns (I120), so it
  runs under `timeout`. `runs/p42.1/pg_restore_probe.sh` and its log are the run I118, I120 and
  I121 condense.
- **No fixture holds** an empty large object, or more than one object to an entry from v17; a
  member of 8 GiB or more, which koji's tar held; an archive v19 wrote; or a directory written
  under `--jobs`.
- **The archives alone can be regenerated for `types`, `statistics`, `inheritance` and
  `emitters`, the three formats together**: an entry's dump ID and OIDs are its load's, and
  `test_i115_…` compares the three. The other schemas regenerate whole, `partitions` alone at 13
  and after `objects` from 14 (`generate_fixtures.py`'s own doc).

## What P50 should know

- **An entry states its own compression and where its data lies** (D308), and the header's
  method decodes nothing. `announce_entry_decode` already takes a mixed archive, the widest
  decode of any codec's first placed entry announced.
- **`entry_source` answers an `EntryRead`**, `Framed` over a custom archive's chunks, `File` over
  a directory's file, `Member` over a tar's, and the back-fill, a query's census and the replay
  reach all three through `block_source`. Each ask is a source of its own.
- **`HeldIn` says how a gzip stream is framed**: a zlib stream in a custom archive's chunks, a
  gzip file of members in a directory's file (I116).
- **`MemberSource::partitions` shifts by the member's data offset only once its header is read**,
  which `extent` does, and shifts nothing back (`KD244`). A plain file ignores the range and a
  compressed one does not, so a plan over one asks the extent first, and one over a complete
  index is cut at the wrong places.
- **A tar and a custom archive stating no place have one `Frontier`** (D307): what is placed is
  what the pass has passed, and one cut condemns every later entry. A directory's entries are
  placed at the open, each missing or short alone.
- **A map's end moves over a file of no known length** (`reach`, D315), and `DumpIndex::is_whole`,
  not the extent, is what says a map lists every block.
- **An archive under a whole-file compression is met by the scan** (`scan_preamble`'s `Prepass`,
  `archive::met`, D316), never by the open. `ArchiveRefusal::Compressed` is one with a compressed
  entry inside a compressed file, and `Remote` one that is fetched: both are P50's to lift.

## What the spec does not say

- **`info` over a map can state a listing's old size**: a listing is left out of the identity, so
  its own change goes unseen. Nothing reads by it.
- **A file is found for the map, then again for the watch**: one growing between the two leaves
  its block's stored size short. A reader takes its file's end from the file.
- **A symbolic link leading nowhere is a name not there**, the next suffix tried, as `pg_restore`
  does; one leading anywhere is refused.
- **A `COPY` file ending just after its `\.`, its newline gone, is refused and not read as
  short**: by the serial scanner as `UnendedCopyTerminator`, by the parallel one as `KD177` has it.
- **A query answers for no large object**; the check of them is a parse's alone, after every
  table. A tar ending in its zeros reads none of its objects, so one cut inside an object and
  then ending on 1,024 zero bytes of that object's own passes as whole.
- **A tar whose members are out of order is refused as cut**: the hop passes over a member named
  otherwise, so the later entry's is not found again. `pg_restore` says "out of order" (I120).
- **A tar made by GNU tar's `--format=posix` is refused by name**, its first member a pax header,
  as `pg_restore` refuses it, though its files are all in order; `./toc.dat` first is too.
- **A cold query leaves the map's end open where nothing read to it**, and `pgdt info` over that
  cache counts no stored bytes.
- **A custom archive stating its places is not cut at the open where its length is not known**: a
  place past the end is met by that entry's read.
- **A local file opening as an archive does and damaged after is refused as damaged** under a
  whole-file compression too, where the open called it compressed whatever it was.

## What it costs a plain dump

**Nothing on a reader's path, so no count pair was taken.** A plain dump's open gained one
`is_dir` and reads 518 bytes where it read 6, to test them for a tar's header; a block an entry
might hold is asked one `Option`; the scan's prepass answers in a wrapper. A file shrinking below
those 518 bytes under a run is met at the open.

Neither format has a figure, its speed and its peak unmeasured as a custom archive's are.

## The koji check

- **pgdt reads koji's tar through zstd as it reads its plain dump**: `pg_dump -Ft | zstd` of the
  local replica, parsed once by `7f05b13b`'s reader, gives every table the plain dump holds data
  for, 74 of them and 19,575,829,920 rows, the same row count, columns and types. No field's
  value was compared (`runs/koji-tar-20261215-1636/`, its `HANDOFF.md` and `full/compare.txt`).
- **It met what no fixture holds**: three members past 8 GiB, the first's size read off its
  header in base 256 (I119), and a map whose length stayed unknown until the first pass ended,
  after the last table.
- **`public.sessions` is listed empty and the plain dump holds no data for it**, as in the custom
  archive's check; `compare.py` passes that one shape by name.
- **The archive and its cache are kept for P50**, as the custom one is
  ([its inbox](../design/roadmap-P50-archive-speed-inbox.md), "Both koji archives are kept").
