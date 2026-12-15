# P42 — `--format=directory` and `--format=tar`

**Both are read as a `--format=custom` archive is**: their map whole at the open
from the table of contents, a row addressed by its entry and its offset there
([`decisions.md`](decisions.md), "D298" to "D307"). Grilled with the maintainer
on 2026-12-14.

## Scope: correct, then fast

**One entry is read at a time, a compressed one by one reader from its start**,
as a custom archive's is, and neither format gets a figure: speed is P50's
([`roadmap.md`](roadmap.md), "P50 — Archives read at speed").

**An uncompressed entry is read by as many readers as a plain dump's block**, in
an archive none of whose files of rows is compressed. A directory's file and a
tar's member are a plain run of bytes, so the entry's source gives the advice of
the file beneath it, shifted to its range. Nothing is built for that; holding
such an entry to one reader is what would take code.

**One compressed file of rows makes an unstated `--jobs` one reader for the whole
directory**, the count being the archive's and settled once, so the uncompressed
files beside it are read by one too. A stated `--jobs` gives them up to that many,
each charged a decode, and the manual says both. *Rejected*: a plain file's count
there, code for the speed of a rare directory, speed being P50's.

**A local archive whose entries are not compressed is read inside a whole-file
gzip, `.xz`, zstd or lz4**: every tar, nearly all of which are kept compressed,
and `pg_dump -Fc -Z0 | zstd`. A member is a range of the file's plaintext, so the
whole-file decoders read it as they read a compressed plain dump, under the one
checkpoint index a cache already holds. What it needs is a map built before the
file's length is known, a first pass telling that only at its end.

**A compressed file's archive is recognised by the scan that meets it**: the
preamble scan's first read, made once the run's floor is checked and its readers
hinted, hands it to the archive's open rather than refusing it. An open still
pays no decode to look (D303), so `pgdt info` before a parse answers for a
`mydb.tar.gz` as for a compressed plain dump: no cache, and the `parse` that
makes one. *Rejected*: the open looking inside the file, so that `info` answers
unparsed — its decoder sized by the file before any floor exists (D288), and
every compressed plain dump paying for a look. A URL is never looked into.
([2026-12-15](../status/history/2026-12-15.md), "42.8 reviewed: an archive in a
compressed file is found by its scan").

**Left to P50**, each refused by name until then: an archive over HTTP, and a
compressed entry inside a compressed file (`pg_dump -Fc | gzip`), whose reader
holds two decoders at once.

*Rejected*: every wrapped archive left to P50, a tar reader then refusing almost
every tar there is.

## A directory is the files `pg_restore` would read

**The input contract is what `pg_restore` reads, not what `pg_dump` wrote**
([`roadmap.md`](roadmap.md), "The input contract is valid PostgreSQL, not
`pg_dump`'s output"), `pg_dump`'s own documentation inviting a user to compress
an archive's files by hand.

- **An entry's file is the one its entry names**, found as `pg_restore` finds it:
  under that name, else with `.gz`, `.lz4` or `.zst` after it, the first there
  is, in that order. So how it is compressed is a fact of each file, and the
  method the header states is what `pg_dump` was asked for and nothing is
  decoded by it.
- **`toc.dat` is found the same way**, a compressed one decoded whole into memory
  at the open, which the schema's size bounds.
- **A name holding a path separator is refused, and so is a file that is not a
  regular one**, as v18's `pg_restore` refuses both.

*Rejected*: reading only what `pg_dump` writes, `gzip mydb.dir/*` being the
obvious way to do what upstream documents, and it compresses `toc.dat` too.

## The map lays a directory's files end to end, and nothing is read by that

**A directory's map tiles `toc.dat`, then each entry's file in the table of
contents' order**, so the spans, the coverage rule ("Coverage increases
monotonically"), the stored bytes `pgdt info` counts and what places an entry
hold of a directory as of a file. A tar has that shape on the disk.

**No read goes through such an offset.** Each entry is read through its own
file from its first byte, and what a person is shown names the file, an offset
into the files laid end to end being nowhere they can look.

*Rejected*: a file beside each span's offsets, a second coordinate for every
consumer of spans; a map of `toc.dat` alone, whose coverage is then not the
archive's.

## A directory's identity is each file's

**The cache records the name, the stored size and the modification time of
`toc.dat` and of each table's file.** A file whose size moved, or that is
missing, or is now read under another name, refuses the cache, naming the file.
**A modification time never refuses it, and is only warned of**: many
environments cannot preserve one, a copied directory's being every one new.
`--strict-identity=time` binds it, as it does any source's, a user having asked.
**While a run reads**, the same comparison is made at the save's cadence (D62),
and there a time that moves is an error as every source's is (D21): nobody
copies a file inside a run, and one rewritten in place at its own size shows in
nothing else. So a directory `pg_dump` is still writing is met as one changing.

**A large object's file is in no identity**, each object being a file: a
database of a million would owe a million `stat`s an open for bytes nothing
reads.

*Rejected*: the sum of the sizes and the newest time, which ask the same `stat`s
and cannot say which file moved.

**The cache sits beside the directory and is named for it**, `mydb.dir.pgdt`,
the path's own name resolved first, so that neither `mydb.dir/` nor `.` puts it
inside. `mydb.dir/toc.dat` given as the dump is refused, naming the directory.

## A tar is an archive that states no place

**Its members are found as far as a read needs, and each place found is saved**,
by D307's mechanism and no other: one point parts what is placed from what is
not, and a tar changes only how an entry's end is found, its next member's
header being read where a custom archive's chunk lengths are walked. So a tar
has the cache states an archive written to a pipe has, and no more.

**The tars read are those `pg_restore` reads**, decompressed first where they are
compressed: `toc.dat` the first member, the rest in the table of contents'
order, none compressed, whoever packed them. **Any other tar is refused by
name**, saying to extract it and give the directory: `tar czf mydb.tar.gz
mydb.dir/` foremost, its members under the directory's name in the filesystem's
order and `toc.dat` perhaps last (`KD241`, which waits for a user of one).

*Rejected*: every header read at the open, which would let `pgdt info` state
stored sizes and a cut before any parse. Nearly every tar in use is compressed,
and over one with no index yet a hop to the next header decodes what lies
between, the whole file before `info` answered: it would be a second path, with
states of its own, for the rare tar that is not.

## What is cut short, and what is answered for the large objects

**A query over whole tables answers, and a parse reads and saves every whole
table, then fails naming the first that is not** (D307). A directory's files are
missing or short each alone, so one condemns no other; a tar's, like a custom
archive's, every later one. A file of rows is whole where its `\.`, or under
`--inserts` its two newlines, ends it.

**A parse checks that the large objects are there, and opens none.** Of a
directory it reads each listing and asks that every object named has a file, a
`stat` an object that no open pays; an object's file cut short goes unseen, and
the manual says so. A tar is whole where it ends in its two blocks of zeros;
only one that does not has its objects walked to find where it stops. The map
gives a directory's large-object entry its listing's bytes and not its objects',
and a tar's the one stretch from the first object to the file's end.

**A listing not there under the name its entry states is looked for as
`blobs_<dumpId>.toc`**, the name `pg_dump` gives it. From v17 an extracted tar's
table of contents names a file that is no member of it, and v18's `pg_restore`
fails there; but extracting a tar is what pgdt tells a person to do with one it
refuses, so that directory is read. It is the one place more is read than
`pg_restore` reads, and no table's rows rest on it.

## What `pgdt info` shows

The `archive:` line names the format, and the compression its files were found
in. Of a directory, `--map` gives each span its file's name and its place in that
file, and `--json` both; a file read under another name than its entry's shows
the name read. Of a tar nothing has parsed it says what it says of a piped custom
archive: no stored sizes, and that the places are not known.

## The oracle is the plain reader

**Every schema is dumped `directory` and `tar` beside its plain and custom
dumps, off one load at every major**, and each answers as its plain twin does:
rows, types, schema and statistics. `edge_cases` alone carries the containers'
variants: a directory uncompressed, under lz4 and zstd, `--inserts` in both. What
a person does to an archive is done by the test to a copy: files compressed and
decompressed by hand, one missing, one cut on a row's end, the tar under each
whole-file compression, a tar made again. The entries read are held to
`pg_restore --list`'s.

**A plain dump pays nothing**: a slice on a shared hot path is priced by
`--count-pair`, a resolved rise reworked or accepted (D108).

**koji is checked once, by hand, as a tar written through zstd**, every table's
row count held to the plain dump's, and no figure. It holds what no fixture can:
a member past 8 GiB, its size in base 256, and a map whose length stays unknown
for hours. `pg_dump` writes each table to a temporary file before the tar takes
it, about 400 GB on the HDD. *Rejected*: a koji directory, plain files through
decoders koji has already been read by.

## Placement

The archive container ([`concepts.md`](concepts.md)) gains parts and no concept
joins the map:

| Crate | Its part | Why there |
|---|---|---|
| `pgdt-io` | a directory's source, over its files; an entry's source over a plain run of bytes; the tar's hop from header to header, beside the chunk walk | bytes, below the parsers (D68); told which file an entry is in, it reads no table of contents |
| `pgdt-model` | which format an archive is, and of each entry its file's name and how that is compressed | persisted vocabulary (D74) |
| `pgdt-dump` | each format recognised, an entry's filename read, the map built, a directory's identity | parsing, and the cache's identity is its |
| `pgdt-mapping` | places found and large objects answered for, in the pass that does both already | the mapping pass is its |

## Facts the design rests on

Read in `src/bin/pg_dump` at every major from v13.23 to v19.0, and observed on
v13.23, v16.16 and v18.7 (`runs/p42-grilling-20261214/`). The phase's first
slice reads each at every supported major and registers it as an invariant.

- **One table of contents, custom's but for an entry's last field.** A
  directory's `toc.dat` and a tar's first member both state format 3, tar's, so
  an extracted tar is a directory archive. Each entry ends in a file's name, or
  an empty string, where custom's ends in an offset and its state
  (`_WriteExtraToc`).
- **A table's data is `<dumpId>.dat`**, the rows, `\.` and two newlines of I108
  with nothing framing them, and in a directory `.gz`, `.lz4` or `.zst` after
  the name where compressed. gzip's is an RFC 1952 member, `gzopen`'s, where
  custom's is a zlib stream.
- **A large-object entry is a listing and a file an object**: `blob_<oid>.dat`,
  compressed as a table's, and a line `<oid> blob_<oid>.dat` each in an
  uncompressed `blobs.toc`, or from v17 `blobs_<dumpId>.toc`, one a group (I12).
  An archive before 1.16 is read through `blobs.toc` whatever its entry names
  (`_LoadLOs`), and a tar's entry names `<dumpId>.dat` at every major, which is
  no member: v18's `pg_restore` fails over an extracted tar for that.
- **`pg_restore` finds a file by trying its names** and never by the header's
  method: the bare name, then `.gz`, `.lz4`, `.zst` (`InitDiscoverCompressFileHandle`,
  from v16), or `.gz` alone (`cfopen_read`). A directory gzipped whole by hand,
  `toc.dat` included, restores at each major; one gunzipped under a header
  stating gzip does too; and where both names are there the bare one is read.
- **A directory's `toc.dat` is written whole before any data**, so a dump that
  stopped leaves every entry listed, and under `--jobs` any of their files
  missing or short, in no order.
- **An uncompressed file cut on a row's end restores without an error**,
  `pg_restore` and the server both taking its end for the rows'. Its missing
  `\.` is what says so.
- **A tar refuses compression.** Its members are `toc.dat`, each entry's data in
  the table of contents' order, a large-object entry's objects ahead of their
  listing, `restore.sql`, then two blocks of zeros. Each member is a 512-byte
  ustar header stating its size, in octal or past 8 GiB in base 256, then its
  data padded to 512.
- **`pg_restore` reads a tar somebody made again** where `toc.dat` is its first
  member and the rest are in order, and refuses one made of the directory
  itself, `mydb.dir/toc.dat`.
- **Large objects' data follows every table's** in the table of contents
  (`pg_dump_sort.c`'s priorities).

## Slices

Evidence first. The two reworks of tested code, 42.2 and 42.7, land apart from
what needs them; a directory comes before a tar, adding files and leaving how a
place is found alone; and 42.7 waits for a tar that reads bare, so that a failure
there is no tar's.

| Slice | What lands |
|---|---|
| 42.1 | Fixtures of both formats, and their invariants at every major; no reader |
| 42.2 | How an entry is compressed and where its data lies stated an entry, a custom archive's behaviour unchanged but where it holds no rows, which is charged no decode |
| 42.3 | A directory opened: its files found, its map, its identity, its cache's place, `pgdt info`, the refusals |
| 42.4 | A directory's uncompressed files read; files missing and short; the large objects' check, an extracted tar's among them |
| 42.5 | Its gzip, lz4 and zstd files read, those compressed by hand and `toc.dat` among them |
| 42.6 | A bare tar: recognised, its members found as a read needs them, read, cut short; any other tar refused (`KD241`) |
| 42.7 | An archive's map over a file whose length is not known; nothing new is read |
| 42.8 | A tar and an uncompressed custom archive inside gzip, `.xz`, zstd and lz4 |
| 42.9 | The koji check, the manual, the compatibility matrix and the README |
