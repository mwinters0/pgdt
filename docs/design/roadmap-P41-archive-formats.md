# P41 — Archive formats: the shared model, and `--format=custom`

**A `pg_dump --format=custom` archive is read as a plain dump is**: mapped,
cached, queried and exported, by the model directory and tar share, which P42
adapts to it. Grilled with the maintainer
([2026-12-12](../status/history/2026-12-12.md), "P41 specified, and P50 split
from it").

## Scope: correct, then fast

**This phase reads a local custom archive correctly, held to the plain reader's
answers. Speed is P50's** ([`roadmap.md`](roadmap.md), "P50 — Archives read at
speed"), after P42 has read the other two containers correctly, so that what
speed needs is designed once, against all three and a working reader. Until P50
lands:

- one entry is read at a time, start to finish;
- no entry's checkpoint index is saved, so a repeat query decompresses its
  table from the start;
- an archive over HTTP or inside a whole-file compression is refused by name.

*Rejected*: the groundwork on the plain reader, 41.2 to 41.6, as a phase of its
own, with no archive to show its types are the right shape.

## The map is whole at open

**An archive's map is built from its table of contents, not by a scan.** The
file opens with a header and a TOC holding every entry, so every object and
every table is known before a row is read.

- **Spans tile the archive's own bytes**: the header, each TOC entry, its
  `defn`'s statements where they lie in it, then each entry's data. "Coverage
  increases monotonically" ([`roadmap.md`](roadmap.md)) holds of the real file.
- **The DDL grammar runs over each entry's `defn` in place**, and attribution —
  name, kind, schema, owner, tablespace, the partition root (I2) — is read from
  the entry's fields rather than from comment lines.
- **A block may be listed and not yet read**, a state the map gains: today a
  block's `row_count` is always there and a back-fill refuses one that does not
  match an earlier reading. `pgdt parse` reads the blocks a map lists; a cold
  query reads its table's entries and no other.
- **A table's blocks are every entry whose `COPY` statement names it**, off the
  whole TOC. They are not adjacent: entries sort by the partition's own name
  where the statement names its root (I2), so no walk stops where a name
  changes.
- **An `--inserts` entry is an `INSERT` run**, read by the plain reader's syntax
  (D208, D209), `standard_conforming_strings` from the `STDSTRINGS` entry.
- *Rejected*: rendering the SQL `pg_restore` would print and scanning it. Its
  offsets address no file, and a cold query reads through tables it does not
  need.

## A row's address is its entry and its offset there

**A position is a pair, the entry and an offset in that entry's plaintext**,
ordered by entry and then offset, of which a plain dump is the case with one
address space. Each entry is read through a byte source of its own, starting at
zero. Block identity (D167), the resume token and the ledger's order hold the
pair; a directory entry, a file of its own, is the same pair (P42).

**A byte source wrapping another forwards every method of `ByteRangeSource`**,
most of them defaulted, so a forgotten forward compiles and answers the default:
a test enumerates the trait's methods over each wrapper.

*Rejected*: the entry packed into a `u64`'s high bits, under which no printed
offset, extent or count of bytes read means anything.

## Unset offsets are walked lazily, once

**An archive written to a pipe is walked as far as a read needs**, chunk length
to chunk length, decompressing nothing, and each position found is saved, so no
stretch is walked twice. `pgdt info` walks nothing; a query walks to its table's
entries; a parse finds each entry where the last one ended. A status line says
the offsets are missing and why the file is read. `docker exec … pg_dump -Fc > file` writes such an archive.

*Rejected*: the whole walk at open, minutes of a hard disk before `pgdt info`
answers, a 4 KiB chunk leaving nothing to skip.

## What an error names

**`pgdt-core` owns the position type**, which orders, compares and prints
itself; its errors, the ledger and the model hold the one type. A plain dump's
messages stay as they are. An archive's name the entry by the dump ID
`pg_restore -l` lists, its kind and its table: `offset 93 of entry 3456 (TABLE
DATA public.big)`. A line counts from 1 in the entry's data, as the server's
`COPY big, line 5` does; psql's file line (D180) has no counterpart there.

*Rejected*: an address rendered by whoever raises the error, which leaves no
value to match on.

## The schema fold takes statements, and its cut-off is stated

**Parsed statements become a type apart from the kinds that tile a file**, which
`SpanBody` holds in one enum today. The fold takes a stream of them, with the
database and the versions beside it, from a plain scan or from a TOC, whose
header states what `\connect` and the version comments do.

**The cut-off is the fold's parameter**: a plain dump's first data, an archive's
pre-data section. The schema it answers is today's. Post-data statements are
spans of the map and counted by `pgdt info`, and enter no model: that, and one
`AlterType` for the `ALTER TYPE` variants, stay P32's
([its inbox](roadmap-P32-schema-model-inbox.md)).

## The database an archive states

**Its name is the catalog's** in `pgdt sql`, under the rule a `--create` dump's
has, `NAME=` replacing it. A non-plain format forces `--create` on (`main`,
`pg_dump.c`), so the header names the database and a `DATABASE` entry holds its
`CREATE DATABASE`.

**Its collation is read, closing `KD40`**, here and in a `--create` or
`pg_dumpall` dump: under `C` or `POSIX` an uncollated column compares exactly,
and under any other the divergence is stated by the collation's name. Comparing
by one stays the Future item's ([`roadmap.md`](roadmap.md), "Future — wanted,
unscheduled").

## What is refused, and what a damaged archive answers

**Versions 1.14 to 1.16 are read**, what `pg_dump` 13 to 18 write; another is
refused by its number and the majors read. *Rejected*: an older version's
fields, which no supported `pg_dump` writes a test of.

**A dump cut short is read as far as it is whole**, as a cut plain one is. An
interrupted `pg_dump` leaves the TOC whole, its offsets unset, one entry cut and
the later ones missing. The map opens; a query over whole entries answers; one
reaching a cut or missing entry fails, naming it; a parse reads and saves every
whole entry, then fails naming the first that is not. A damaged TOC is refused
at open.

**Every check the writer left is verified** (D297): a zlib entry's Adler-32 on
its first pass, each unit recording its Adler-32 beside its CRC-32 so that a
resumed pass still compares the trailer.

## The oracle is the plain reader

**Each schema is dumped plain and custom off one load, at every major**, and the
two answer alike: rows, types, schema and statistics, but addresses and what
the section on the database adds. `edge_cases` alone carries the variants:
uncompressed, lz4, zstd, through a pipe, `--inserts`, `--data-only`,
`--schema-only`, and one cut inside an entry. The entries read are held to
`pg_restore -l`'s list. An entry wide enough to split is generated by its test,
never committed.

## What is saved, and what `pgdt info` shows

**One cache an archive**, holding the map and each entry's position. The unit of
saving is the entry: an interrupted parse keeps every entry it finished and
reads the one it was inside again.

**`pgdt info` with no cache answers from the TOC**, decompressing nothing: each
table and its columns, the roles, the object kinds, the versions. A table no
pass has read says `not read` where its row count would be; `Scan completion`
counts tables and stored bytes; one line gives the format, the method, the
creation time and whether offsets are missing; `--map` lists entries by the ID
`pg_restore -l` gives.

## What is checked

**A plain dump pays nothing**: each slice on a shared hot path is priced by
`--count-pair`, a resolved rise reworked or accepted (D108). **koji**: a `-Fc`
archive taken off the local replica is parsed once and every table's row count
held to the plain dump's, by hand and no figure. An archive's own figures are
P50's.

## Placement

One concept joins the map ([`concepts.md`](concepts.md)), **the archive
container**, spanning crates along D68's layering:

| Crate | Its part | Why there |
|---|---|---|
| `pgdt-core` | the position type | its errors hold it, and every crate reads it |
| `pgdt-model` | the entries as the cache persists them: dump ID, kind, section, where the data is, whether it was read | persisted vocabulary (D74) |
| `pgdt-io` | an entry's byte source: de-framing, decompression; the walk of chunk lengths | bytes, below the parsers; told where an entry starts and its method, it knows no TOC, so P42 hands it a file |
| `pgdt-gzip-seek` | zlib's framing beside gzip's | the same inflater and index |
| `pgdt-dump` | the header and TOC read, and the map built from them | parsing and the DDL grammar |
| `pgdt-mapping` | the pass reading the entries a map lists | the mapping pass is its |

*Rejected*: an archive crate, which would sit below the codec adapters and above
the DDL grammar both.

## Facts the design rests on

Read in `src/bin/pg_dump` at v18.7, the archive version and the chunk sizes
compared at every major to v19.0, and observed on archives v18.7 wrote: one a
compression method, one `--inserts`, one through a pipe. 41.1 reads each at
every supported major and registers it as an invariant.

- **Header.** `PGDMP`, the archive version, the integer and offset widths, the
  format, then the compression method (1.15 and later) or its level (before),
  the creation time, the database, the server's and `pg_dump`'s versions. v13 to
  v15 write version 1.14, v16 1.15, v17 to v19 1.16; 1.16 adds `relkind` to an
  entry (`WriteHead`, `ReadToc`).
- **An entry holds** its dump ID, whether it has data, its catalog OIDs, tag,
  kind, section, `defn`, drop statement, `COPY` statement, schema, tablespace,
  access method, owner and dependencies, the strings length-prefixed and
  uncompressed. Custom adds the data offset and its state.
- **The partition-root marker is the `TABLE DATA` entry's `defn`**, as I2's line
  without its newline, and `copyStmt` names the root; observed for a table
  hash-partitioned on an enum.
- **Under `--inserts` an entry has no `copyStmt`** and its data is `INSERT`
  statements.
- **The TOC does not hold every statement a restore runs**: `ALTER … OWNER TO`
  and each `SET` of a tablespace or access method are made from the fields
  (`_printTocEntry`). `search_path` is set once, by the `SEARCHPATH` entry's
  `defn`, which every supported major writes.
- **Data entries lie in TOC order**, each a type byte, its dump ID, then chunks:
  a length, that many bytes, a zero length last. A large-object entry is a run
  of such streams, each behind its OID.
- **The data offset is unset in an archive written to a pipe** (state 1, where
  a seekable file's is 2 and an entry with no data's 3), and in one whose dump
  did not finish, the TOC being rewritten last. Reading it then means walking
  chunk lengths.
- **A chunk's size depends on method and major.** Through v18 gzip's are 4,096
  bytes but the last; lz4's and zstd's vary, tens of KiB observed; an
  uncompressed entry's are **one a write**: a `COPY` row each, and under
  `--inserts` several a row, each value and separator its own. v19 buffers every
  method's to about 128 KiB (`DEFAULT_IO_BUFFER_SIZE`, `NoneCompressorState`).
- **A gzip entry is a zlib stream** (2-byte header, Adler-32 trailer), where
  `pgdt-gzip-seek` reads RFC 1952 members. Its header and trailer, its
  speculation's framing states and its trailer check know that framing, and so
  do three things beneath them: the native inflater decodes a symbol only with 64
  bits held from its first, which a member's eight-byte trailer always gives and
  zlib's four do not (`native/inflate.rs`, `SYMBOL_LOOKAHEAD`); an index's
  first checkpoint is a member's header (`Start::Member`); and a unit of whole
  BGZF members carries no CRC-32. A resumed pass rebuilds the trailer's check
  from the units' CRC-32s, from which no Adler-32 follows.
- **The three codec crates are fed slices and number a stream from 0**, so a
  de-framed entry feeds them as a file does. `pgdt-io`'s local arms over them
  hold the dump's `File` and its length instead.

## Slices

Evidence first; 41.2 to 41.6 change the plain reader alone, so a regression
there shows before an archive is read; reworks of tested code land apart from
new modules.

| Slice | What lands |
|---|---|
| 41.1 | Paired fixtures, and the format's invariants at every major; no reader |
| 41.2 | The position type in the errors, the ledger and block identity, a plain dump's behaviour unchanged |
| 41.3 | Every reader takes its block's own source rather than the file's, behaviour unchanged |
| 41.4 | Parsed statements apart from tile kinds; the fold over them, its cut-off a parameter |
| 41.5 | The database's collation read, closing `KD40` |
| 41.6 | A block listed and not read, which the back-fill can read |
| 41.7 | The header and TOC reader, the map built from it, `pgdt info`, the refusals by version, place and wrapper |
| 41.8 | The entry source for an uncompressed archive: parse, `query` and `sql`, `--inserts` included |
| 41.9 | zlib framing in `pgdt-gzip-seek`, its Adler-32 recorded a unit |
| 41.10 | gzip, zstd and lz4 entries read start to finish |
| 41.11 | Archives with offsets missing, and ones cut short |
| 41.12 | The koji check, the manual, the compatibility matrix and the README |
