# PostgreSQL invariants we rely on

Every entry is a property of `pg_dump`'s output — or, where a decision turns on
what the *server* accepts rather than on what `pg_dump` emits, of PostgreSQL
itself — that some design decision treats as guaranteed. Each records what the
invariant is, the source that proves it, the versions it was verified against,
and how to re-verify it.

**This exists because a new PostgreSQL major release can quietly invalidate
one of these**, and the resulting bug would surface as wrong data rather than
an error. When a new major lands, walk this file: re-run each re-verification
step against the new source tree, and update "Verified against" — or, if an
invariant broke, fix the design doc named in "Relied on by" before anything
else.

**Half of that walk is mechanical, and it goes first.** Add the new major to
`ROUTINE_VERSIONS` in `scripts/generate_fixtures.py`, regenerate
(`cd scripts && uv run generate_fixtures.py --version <N>`), and read what the
cross-major differ says:

```sh
cd scripts && uv run oracle_differences.py
```

Every comparison the new server answers differently from its predecessor is
named there with a verdict, and a **non-additive** one fails the run unless its
literal is exempt beside an invariant: it is a break in the union rule I35
records, and it has to be understood before anything is re-verified by hand.
So does a transition no row of the manual's "Where PostgreSQL majors differ"
records. Re-file the differences with `--write` once it
is. The prose half — re-running each entry's `Re-verify` grep — is unchanged.

*Rejected: a separate "things to check when a new major lands" document.*
Nothing fails when nobody follows a checklist, and this project has twice
chosen a script over one (`measure.py --stale`, `deficiencies.py`). The ritual
keeps the home it already has — this file, whose every entry carries its own
re-verification step — and a second document would compete with it for the same
trigger.

A `Re-verify` reads the source through one variable a major,
`$POSTGRES_<N>_SOURCE_DIR` ([`../../CONTRIBUTING.md`](../../CONTRIBUTING.md),
"Source checkouts"), `<N>` being the major it is run at and a loop over every
major naming 13 to 19. All line numbers below are from `release-v18.6` and are
a starting point, not an anchor — grep for the quoted code instead.

---

## I1 — `CREATE EXTENSION` and `CREATE TYPE` always precede every `COPY` block

**Claim.** Within one database's dump, no extension or type definition can
appear after the first `COPY ... FROM stdin;`. A preamble scan may therefore
stop at the first `COPY` header with no fallback.

**Proof.** `addBoundaryDependencies()` in `pg_dump.c` classifies
`DO_EXTENSION`, `DO_TYPE` and `DO_SHELL_TYPE` as pre-data objects: the
pre-data boundary object depends on each of them, and every `DO_TABLE_DATA`
depends on that boundary, so the topological sort has no freedom to interleave
them. `dbObjectTypePriorities` in `pg_dump_sort.c` agrees (`PRIO_EXTENSION` 5,
`PRIO_TYPE` 6, `PRIO_PRE_DATA_BOUNDARY` 25, `PRIO_TABLE_DATA` 26) but is only
a tiebreak within the sort — the dependency is the real guarantee.

**Scope limit.** The invariant is **per database, not per file**. `pg_dumpall`
concatenates one `pg_dump --create` output per database, so a later database's
preamble legitimately follows an earlier one's data. Hence re-arming the
preamble search at each `\connect`.

**Verified against:** v13.0, v16.0, v18.6 — identical.
**Relied on by:** `decisions.md` ("D30"); the mapping pass restating
`DumpMetadata` at **each** `\connect`ed database's first `COPY` block or
`INSERT` run — the first after a change of name (`KD133`) —
(`crates/pgdt-mapping/src/forward.rs`, `map_forward`), which the per-database scope limit licenses — each
database's first `COPY` header or run closes that database's preamble;
`ColumnResolution::MetadataNotScanned` (`decisions.md`, "D43"), which answers
for metadata built by some scan other than the mapping pass.
**Re-verify:** `grep -n 'addBoundaryDependencies' -A40 src/bin/pg_dump/pg_dump.c`
and confirm `DO_EXTENSION`/`DO_TYPE`/`DO_SHELL_TYPE` are still in the pre-data
arm, plus the `PRIO_*` ordering in `pg_dump_sort.c`.

---

## I2 — One `COPY` header name can own several blocks in one dump

**Claim.** A schema-qualified name appearing in a `COPY ... FROM stdin;`
header may own **more than one** `COPY` block within a single `pg_dump`
output. This happens whenever load-via-partition-root is in effect for a
partitioned table: each leaf partition gets its own `TABLE DATA` entry, but
every one of them writes a header naming the **root** table. It is not
opt-in — `pg_dump` forces the mode on its own for a table hash-partitioned on
an enum column.

What *is* one-per-table is the archive entry: `makeTableDataInfo()`
returns immediately if `tbinfo->dataObj != NULL`, so at most one `TABLE DATA`
entry exists per table, and it skips views, partitioned parents (`/* Skip
partitioned tables (data in partitions) */`), unselected foreign tables,
excluded unlogged tables, and `tabledata_exclude_oids`.

**Proof.** `dumpTableData()` in `pg_dump.c` builds the header from `copyFrom`,
which is `fmtQualifiedDumpable(getRootTableInfo(tbinfo))` — not `tbinfo` —
when `tbinfo->ispartition && (dopt->load_via_partition_root ||
forcePartitionRootLoad(tbinfo))`. `getPartitioningInfo()` documents the forced
case: *"the only case for which we force that is hash partitioning on enum
columns, since the hash codes depend on enum value OIDs which won't be
replicated across dump-and-reload."*

Observed directly against a live server (pg_dump 16.15), with **no flags**:

```
-- Data for Name: feelings_0; Type: TABLE DATA; Schema: public; Owner: postgres
--
-- load via partition root public.feelings
COPY public.feelings (id, m) FROM stdin;
...
-- Data for Name: feelings_1; Type: TABLE DATA; Schema: public; Owner: postgres
--
-- load via partition root public.feelings
COPY public.feelings (id, m) FROM stdin;
```

The TOC entry's `Name:` is the partition; the `COPY` header's name is the
root. Plain-format output carries a `-- load via partition root <root>` marker
line between the TOC comment and the header (from the entry's `defn` comment),
so the shape is detectable in the file itself; the pre-data section lists every
`ALTER TABLE ... ATTACH PARTITION`, so the set of leaf partitions is knowable
before any data is reached (I1). The marker survives `--no-comments`,
`--data-only`, both together, and `--inserts` (observed, 16.15): it is the
entry's `defn`, not a `COMMENT ON` statement.

The blocks are not contiguous. `DOTypeNameCompare()` in `pg_dump_sort.c`
orders entries by (type priority, namespace name, **object name**), and a
`TABLE DATA` entry's object name is the *partition's* own name — not the
root's. Any unrelated table whose name sorts between two partition names is
emitted between their blocks. Observed, flagless, 16.15, with partitions
`feel_a`/`feel_z` of root `feel` and an unrelated table `feel_m`:

```
-- Data for Name: feel_a; ...   COPY public.feel (id, m) FROM stdin;
-- Data for Name: feel_m; ...   COPY public.feel_m (note) FROM stdin;
-- Data for Name: feel_z; ...   COPY public.feel (id, m) FROM stdin;
```

So "read forward until the next block is a different table" does **not**
enumerate a name's blocks; only reaching EOF does.

**Scope limit.** Concatenation (`pg_dumpall`, cat'ed files) remains a
*separate* way for one name to own several blocks, across databases. This
entry is about a single database's dump.

**Verified against:** v16.15 (observed), source read v16.15 and v18.6.
**Relied on by:** `decisions.md` ("D49" — several blocks
under one key are legitimate, not an ambiguity, so a query stops at the first matching block only where nothing says
the table may have another; "D174" — a run of no rows through a root names the root).
**Re-verify:** against any live server,

```sh
psql -c "CREATE TYPE mood AS ENUM ('sad','ok','happy')" \
     -c "CREATE TABLE feelings (id int, m mood) PARTITION BY HASH (m)" \
     -c "CREATE TABLE feelings_0 PARTITION OF feelings FOR VALUES WITH (MODULUS 2, REMAINDER 0)" \
     -c "CREATE TABLE feelings_1 PARTITION OF feelings FOR VALUES WITH (MODULUS 2, REMAINDER 1)" \
     -c "INSERT INTO feelings VALUES (1,'sad'),(2,'ok'),(3,'happy')"
pg_dump | grep -E '^COPY |^-- load via partition root'
```

expecting two `COPY public.feelings` headers. Add a table named to sort
between the two partitions (`feelings_m`) and confirm its block still lands
between them. Source side: confirm `dumpTableData()` still builds `copyFrom`
from `getRootTableInfo()`, that `DOTypeNameCompare()` still sorts on
`dobj.name` (the partition), and check `getPartitioningInfo()` for whether the
forced-mode set has grown beyond hash enum_ops.

---

## I3 — TOC header comments are always present in plain-format output

**Claim.** Every object in a plain-format dump is preceded by
`-- Name: <name>; Type: <desc>; Schema: <schema>; Owner: <owner>`, and every
`COPY` block by `-- Data for Name: <table>; Type: TABLE DATA; Schema: <s>;
Owner: <o>`. `--no-comments` does **not** suppress these; it suppresses
`COMMENT ON` statements, which are unrelated.

**Proof.** `_printTocEntry()` in `pg_backup_archiver.c` emits the header under
`if (!AH->noTocComments)`. `noTocComments` is assigned in exactly one place —
`AH->noTocComments = 1` in `RestoreArchive()`, inside the branch taken when
restoring directly to a database connection ("If we're talking to the DB
directly, don't send comments since they obscure SQL when displaying errors").
No command-line option sets it, and plain-format dump output never takes that
branch.

**Caveat, not a scope limit.** `sanitize_line()` collapses newlines in the tag,
so the header is always a single line — but a dollar-quoted function body could
still *contain* a line that looks like one. TOC comments are therefore a
segmentation hint, never a correctness guarantee: the statement grammar
validates what the comment announced.

**Verified against:** v18.6.
**Relied on by:** `decisions.md` ("D31", "D174").
**Re-verify:** `grep -rn 'noTocComments' src/bin/pg_dump/` — confirm the only
assignment is still the direct-connection one in `RestoreArchive()`.

---

## I4 — COPY TEXT data is written with `DATESTYLE = ISO`, `INTERVALSTYLE = POSTGRES` and `extra_float_digits = 3`, but no `TimeZone`

**Claim.** Temporal values in COPY TEXT are ISO-formatted, and `timestamptz`
carries an explicit UTC offset — so the *instant* is unambiguous. An
`interval` value is in the **`postgres`** style, which `pg_dump` pins on its
own connection exactly as it pins `DATESTYLE`, so the text a dump holds is
`EncodeInterval`'s `INTSTYLE_POSTGRES` form and nothing else (I40 is the
grammar). The dump-time session's `TimeZone` is **not** recorded anywhere in
the file, so the offset is whatever that session had (koji's is `+00`).

**Proof.** `pg_dump.c` runs `ExecuteSqlStatement(AH, "SET DATESTYLE = ISO")`,
`ExecuteSqlStatement(AH, "SET INTERVALSTYLE = POSTGRES")` — under the comment
*"Likewise, avoid using sql_standard intervalstyle"*, guarded at v13 by
`AH->remoteVersion >= 80400`, which every supported server exceeds — and
`SET extra_float_digits TO 3` (or the `--extra-float-digits` override) on the
*source connection*. None of the three is written into the dump:
`_doSetFixedOutputState()` in `pg_backup_archiver.c` emits `statement_timeout`,
`lock_timeout`, `idle_in_transaction_session_timeout`, `transaction_timeout`,
`client_encoding`, `standard_conforming_strings`, the search_path, ROLE,
`check_function_bodies`, `xmloption`, `client_min_messages` and `row_security`
— and no temporal or float settings at all.

**Observed shape.** koji: `2016-04-13 16:52:35.456696+00`, with fractional
seconds trailing-trimmed to between 0 and 6 digits (`…10.41925+00`,
`…52.27108+00`). Booleans render as `t`/`f`.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11 and v18.6 source
— all six carry the `SET INTERVALSTYLE = POSTGRES` statement; koji
(`pg_dump 16.14`) data. The committed fixtures are the behavioural half:
`fixtures/<13–18>/types/default.sql` writes `1 year 2 mons 3 days 04:05:06`
for a value inserted as `1 year 2 months 3 days 04:05:06`, which is the
`postgres` style at every major.
**Relied on by:** `decisions.md` ("Type resolution and decoders" — temporal mapping;
`interval` left as a `Utf8View`, and "D55", whose
`interval` comparison parses that one style), `docs/manual/type-handling.md`.
**Re-verify:** `grep -n 'DATESTYLE\|INTERVALSTYLE\|extra_float_digits'
src/bin/pg_dump/pg_dump.c` and `awk '/_doSetFixedOutputState\(ArchiveHandle/,/^}$/'
src/bin/pg_dump/pg_backup_archiver.c` — confirm no `SET TimeZone` appears in
the emitted output, and that the three settings above are on the source
connection only.

---

## I5 — The `COPY` column list excludes dropped and generated columns

**Claim.** A `COPY` header's column list can legitimately be a strict subset of
the columns in the table's `CREATE TABLE`, and the two can never be assumed to
match position-for-position. It can also be **absent entirely**.

**Proof.** `fmtCopyColumnList()` in `pg_dump.c` skips every attribute with
`attisdropped[i]` or `attgenerated[i]`, and returns `""` — no parentheses at
all — when that leaves no columns. Separately, under `--binary-upgrade`,
`dumpTableSchema()` re-creates dropped columns in the `CREATE TABLE` body as
`INTEGER /* dummy */`, so the DDL there contains columns the data never will.
`dumpCompositeType()` does the same for a composite's dropped attribute, then
drops it again with `ALTER TYPE <type> DROP ATTRIBUTE <placeholder>;`, so the
type's list holds a field `record_out` never writes until that statement is
read.

Nor can two blocks of one table (I2) be assumed to match each other: under
load-via-partition-root `dumpTableData()` takes the header's *name* from
`getRootTableInfo(tbinfo)` but its *list* from `fmtCopyColumnList(tbinfo, …)`,
the leaf's own attributes in the leaf's `attnum` order — which differs from
the root's for a partition created standalone and then attached. So each
block of a partitioned table lists the same names in its own order.

**Verified against:** v18.6 (source); the `dropped_column`/`generated_column`
tables in `scripts/fixture_schema_edge_cases.sql` reproduce both shapes in
real `pg_dump` output on 13.23/16.16/18.7 — the dummy column only appears
under `--binary-upgrade`, matching the gate above. The absent list and the
per-leaf list: `scripts/fixture_schema_partitions.sql`'s `hollow` (no
columns), `derived` (only generated ones) and `shuffle` (a leaf attached in
another order) on 13.23, 14.25, 15.20, 16.16, 17.12 and 18.7, under both
flag sets.
**Relied on by:** `resolve.rs`'s `resolve_columns`, which takes a block's
columns in its `COPY` header's order and looks each up in the DDL by name;
`stream/replay/plan.rs`'s `TableColumns`, which reorders a table's blocks by name,
unions their census by name, and reads a header listing no columns as a
block copying none; `ddl/metadata.rs`'s `fold_alter_type_drop_attribute`, for
the composite (`fixtures/<version>/emitters/binary-upgrade.sql`'s
`emitters.trio`, all six majors).
**Re-verify:** `awk '/^fmtCopyColumnList\(/,/^}$/' src/bin/pg_dump/pg_dump.c`,
`grep -n 'DROP ATTRIBUTE %s' src/bin/pg_dump/pg_dump.c` inside `dumpCompositeType`,
and `grep -n 'fmtCopyColumnList(tbinfo' src/bin/pg_dump/pg_dump.c` still
passing the leaf's `tbinfo` where `copyFrom` is the root's.

---

## I6 — Under `--binary-upgrade`, enum labels follow the type as `ALTER TYPE ... ADD VALUE`

**Claim.** A `--binary-upgrade` dump emits `CREATE TYPE x AS ENUM (\n);` with an
**empty body**, then one `ALTER TYPE x ADD VALUE '<label>';` per label. The
labels are still in the preamble, in the same TOC entry — so they are
recoverable without scanning further into the file. A label extractor that only
reads the `AS ENUM ()` body silently yields an empty enum.

**Proof.** `dumpEnumType()` in `pg_dump.c` gates the label loop on
`if (!dopt->binary_upgrade)`, then under `if (dopt->binary_upgrade)` emits
`-- For binary upgrade, must preserve pg_enum oids`, a
`binary_upgrade_set_next_pg_enum_oid('<oid>'::pg_catalog.oid)` call, and
`ALTER TYPE %s ADD VALUE ` per label.

**Verified against:** v18.6 (source); `scripts/fixture_schema_types.sql`'s
`public.mood` enum reproduces this exactly in real `pg_dump --binary-upgrade`
output on 13.23/16.16/18.7 (`fixtures/<version>/types/binary-upgrade.sql`) —
empty `AS ENUM ()` body, one `binary_upgrade_set_next_pg_enum_oid` +
`ALTER TYPE ... ADD VALUE` pair per label, all still ahead of the first
`COPY` block. The same dump carries this OID-preservation noise before
*every* object's real statement (tables included, not just types), so under
`--binary-upgrade` it stands between a TOC comment and the statement it
announces.
**Relied on by:** `decisions.md` ("Type resolution and decoders", enums).
**Re-verify:** `awk '/^dumpEnumType\(Archive/,/^}$/' src/bin/pg_dump/pg_dump.c`.

---

## I7 — `LF 5C 2E` cannot occur at the start of a data line

**Claim.** Within a `COPY` block, a single `memmem` search for the 3-byte
needle `LF \ .` finds the block terminator directly and safely; no newline
enumeration is needed.

**Proof.** COPY TEXT doubles backslashes in field values, so a data row whose
content is `\.` appears in the file as `\\.` — in `LF 5C 5C 2E` the dot is not
directly preceded by newline-backslash. A match is therefore always the real
terminator.

**Verified against:** koji (19.58B rows, no false terminator); the
`public.escapes` round-trip on `pg_dump` 13.23 / 16.16 / 18.7.
**Relied on by:** `decisions.md`, "D51" — a sub-stream that
starts inside a `COPY` block resyncs to a *line start* and never hands the
scanner a mid-row byte, because this claim is about a line start and a row's
own tail can be the two bytes `\.` (a value ending in an escaped backslash, cut
between them). Also `decisions.md`, "D52": a piece of an open block's interior
finds its first row at a line start, and the earliest piece reporting a `\.`
line holds the real terminator, since no line inside the block can be mistaken
for one. And `decisions.md`, "D341": a block whose end is in the chunk its
header was read in is found so by that search, and read on by one reader. The
scanner enumerates lines; its own needle search, which this would make safe, is
deferred (`decisions.md`, "D29").
**Re-verify:** the `public.escapes` fixture test already asserts the escaping
rule this rests on; a new major that changed it would fail that test.

---

## I8 — Built-in types are unqualified in DDL; user-defined types are schema-qualified

**Claim.** In a `CREATE TABLE` column list, a built-in type appears bare
(`integer`, `text`, `timestamp with time zone`, `character varying(16)`) and a
user-defined type appears schema-qualified (`public.mood`,
`public.pgstattuple_type`). So a declared type containing a `.` is a cheap,
reliable first discriminator, and a user type's lookup key is its qualified
name — the same form its `CREATE TYPE` statement uses.

**Proof.** `pg_dump` runs with `search_path` emptied — `ALWAYS_SECURE_SEARCH_PATH_SQL`
on the connection, and `SELECT pg_catalog.set_config('search_path', '', false);`
written into the dump by `dumpSearchPath()`. With nothing on the path,
`format_type()` qualifies every type not in `pg_catalog`, while built-ins keep
their standard SQL spellings.

**Observed.** koji declares `RETURNS public.pgstattuple_type` (qualified,
user-defined) alongside `RETURNS integer` and
`RETURNS timestamp with time zone` (bare, built-in) — all `format_type` output
through the same path. No koji *column* uses a user-defined type; the case is
covered by `fixture_schema_types.sql`.

What makes a built-in bare is visibility, not standardness: `pg_catalog` is
on the search path implicitly whatever `search_path` is set to, so
`format_type` qualifies nothing in it — including a type with no standard SQL
spelling at all, which falls back to its bare `typname`. It is searched
*before* the explicit list unless the path names it (`namespace.c`'s header
comment), so only a path naming `pg_catalog` after another schema lets a
declared object shadow one of its names.
`fixtures/<13–18>/types/default.sql` writes `t_int2vector`'s column as `v_vec
int2vector` at all six majors. A declared name with no `.` in it is a
`pg_catalog` name, whether or not the SQL standard has a word for the type.

**The standard spelling is not always the one written.** `format_type` puts a
typmod where the grammar does — `timestamp(3) with time zone`,
`time(2) without time zone`, `interval day to second(2)` — and writes a
`character` or `bit` column with no typmod as `bpchar` and `"bit"`, the SQL
word alone meaning length 1 (`format_type.c`, the `BPCHAROID` and `BITOID`
cases). `fixtures/<13–18>/types/default.sql`'s `t_type_spelling` carries
`bpchar`, and its `t_bit` a column declared `bit` written `bit(1)` and one
declared `"bit"` written so, at all six majors. Both are read:
`declared.rs`'s `builtin_name` gives `character` its length of 1, and
`grammar/input.rs`'s `text_grammar` gives `bit` its.

**Under `--quote-all-identifiers` a built-in is quoted, still unqualified.**
`format_type` passes a name it does not spell as a keyword through
`quote_identifier`, which `pg_dump` then sets to quote everything, so
`fixtures/<13–18>/types/quote-all-identifiers.sql` writes `"text"`, `"date"`,
`"box"` and `"bpchar"` where `default.sql` writes them bare, and `integer`,
`timestamp(3) with time zone` and `interval day to second(2)` alike in both. A
reader comparing a built-in's spelling reads it through `declared.rs`'s
`builtin_name`, which takes a quoted name as a catalog name.

**Verified against:** v18.6 source; koji and all three fixture versions emit
the empty-`search_path` line.
**Relied on by:** `decisions.md` ("Type resolution and decoders").
**Re-verify:** `grep -n 'dumpSearchPath' -A45 src/bin/pg_dump/pg_dump.c`, and
confirm fixtures still contain `set_config('search_path', '', false)`;
`grep -n 'BPCHAROID' -A14 src/backend/utils/adt/format_type.c`;
`grep -n 'implicitly-searched namespaces' -A14 src/backend/catalog/namespace.c`; and
`python3 scripts/release.py run -- cargo test -p pgdt-query --test pgtype`, which reads `t_type_spelling` and
`t_bit`.

---

## I9 — The version header lines print once per `pg_dump` invocation, not once per `\connect` segment

**Claim.** `-- Dumped from database version` / `-- Dumped by pg_dump version`
are written exactly once, at the very top of a plain-format file (before any
`CREATE DATABASE`/`\connect`), never repeated when a `--create` dump switches
into the database it just created. A `pg_dumpall` file is the exception, but
only because it is several *separate* `pg_dump --create` invocations
concatenated — each one gets its own pair, at the top of its own segment,
for the same reason.

**Proof.** Both lines are written in `RestoreArchive()`
(`pg_backup_archiver.c`), unconditionally near the top of the function, ahead
of the `\restrict` token and any TOC-entry processing — there is exactly one
call to `RestoreArchive()` per plain-format output, regardless of how many
databases' worth of `\connect` segments that output goes on to contain.
`pg_dumpall` (`pg_dumpall.c`) does not merge multiple databases into one
`pg_dump` invocation at all: for each database it `find_other_exec()`s a
fresh `pg_dump` child process with `--create` and concatenates that child's
complete output (banner, version headers, `CREATE DATABASE`, `\connect`,
content) after the previous one's.

**Observed.** The koji sample (`pg_dump --create` against a single database)
has exactly one `-- Dumped from`/`-- Dumped by` pair, ahead of its one
`\connect koji` — confirmed by grepping the raw file, not inferred from
source alone.

**Consequence for `crate::ddl`.** The version headers describe the
whole `pg_dump` invocation, not the database whose segment happens to
contain them positionally. A `--create` dump's pre-`\connect` stretch holds
its `CREATE DATABASE` and is no database of its own: the statement is folded
into the database it makes (I58, `dump_metadata_from_spans`) and the rest is
discarded, so the headers are carried forward onto the database the first
`\connect` switches into. A later `\connect` whose headers precede it is
carried them too, by the staging below.

`pg_dumpall` emits two segment shapes, and the header order differs between
them. `dumpDatabases()` passes `--create` to its `pg_dump` child for ordinary
databases — those segments print their version headers *ahead of* their own
`\connect`, which puts the lines in `dump_metadata_from_spans`'s
`VersionHeader` arm while `current` is still the previous database's segment,
already holding its own pair, so they are staged in `pending_headers` and
consumed on that segment's own `\connect`, whether or not the previous
segment held a `COPY` block. For `postgres` and `template1` it passes
**no** `--create` and writes `\connect <db>` itself, under the comment "Since
pg_dump won't emit a `\connect` command, we must"; those segments print
`\connect` *first*, so their headers arrive into a segment that is already
`current` and holds no pair yet — that arm's ordinary path, not the staging
one. `pg_dumpall`'s own globals section writes no pair, so nothing is carried
onto `template1` ahead of its own. Both databases are always dumped, so a
`pg_dumpall` file taken without `--clean` contains both shapes; under
`--clean` those two are `--create` invocations like the rest
(`emitters/dumpall-clean.sql`), and a hand-built concatenation of `--create`
outputs produces only the first.

Both segment shapes hold against a real `pg_dumpall` run:
`fixtures/{13,18}/edge_cases/dumpall.sql`
(`pg_dumpall --no-role-passwords` against the fixture cluster) show, on both
the oldest and newest routine versions, `template1`/`postgres` printing
`\connect` *then* their version-header pair, and `pgdt_fixture` printing the
pair *then* its own `\connect`.

**Verified against:** v18.6 source (`RestoreArchive()`,
`pg_dumpall.c`'s `dumpDatabases()` per-database invocation and its
`postgres`/`template1` special case); koji
(`pg_dump 16.14`); two concatenated `--create` fixtures
(`crates/pgdt-fixtures/src/lib.rs`'s `multidb_fixture`, versions 13/16/18);
`fixtures/{13..18}/edge_cases/dumpall.sql`, a real `pg_dumpall` run at
every major (`tests/preamble.rs`,
`every_dumpall_database_keeps_its_own_version_headers`).
**Relied on by:** `decisions.md` ("D36", "D328"); `ddl/metadata.rs`'s
`dump_metadata_from_spans`, which gives each header pair to the `\connect`
segment it heads, and `Invocations`, which refuses a pair still waiting on its
`\connect` when data arrives, and a first `\connect` behind data or a second
pair.
**Re-verify:** `grep -n 'Dumped from database version' -B5
src/bin/pg_dump/pg_backup_archiver.c` — confirm it's still inside
`RestoreArchive()` and still unconditional-per-call; `grep -n
'"--create"' src/bin/pg_dump/pg_dumpall.c` — confirm pg_dumpall still shells
out to a fresh `pg_dump --create` per database rather than driving one dump
across all of them, and that the `postgres`/`template1` branch still writes
its own `\connect` instead; `grep -n 'Dumped' src/bin/pg_dump/pg_dumpall.c` —
confirm `pg_dumpall` still writes no version line of its own.

---

## I10 — A range type's companion multirange type is never dumped; its name survives only inside the range's own DDL

**Claim.** `CREATE TYPE x AS RANGE (...)` auto-creates a companion multirange
type (PostgreSQL 14+), and `pg_dump` emits **no `CREATE TYPE` statement for
it at all** — in any flag combination. The only evidence the file carries that
the companion exists, or what it is called, is the
`multirange_type_name = <name>` parameter inside the range type's own
`CREATE TYPE ... AS RANGE` body. A column declared with that companion type is
therefore explained by nothing else in the dump.

Secondarily: the `AS RANGE` parameter list is always emitted **multi-line**,
one parameter per line, `subtype` first, and the subtype may be a multi-word
type name (`subtype = double precision`).

Thirdly: a range type's `canonical` function is written into that same body,
as `canonical = <function>`, whenever `pg_range.rngcanonical` is set. The
parameter is emitted after `multirange_type_name`, `subtype_opclass` and
`collation` and before `subtype_diff`, so it is never the first parameter and
never the last. It is the file's only evidence that such a function exists,
and PostgreSQL rewrites every value of that range through it before storing or
comparing one (I46) — arbitrary server-side code no reader of the dump can
apply.

**Proof.** `selectDumpableType()` (`pg_dump.c`) reclassifies any type with
`typtype = TYPTYPE_MULTIRANGE` as `DO_DUMMY_TYPE` under the comment "skip
auto-generated array and multirange types", exactly as it does for
auto-generated array types — so no `dumpType()` ever runs for one.
`dumpRangeType()` writes `"CREATE TYPE %s AS RANGE ("` followed by
`"\n    subtype = %s"` and, when `rngmultitype` is non-null,
`",\n    multirange_type_name = %s"`. The multi-line layout is in the format
strings themselves, not a wrapper, and is identical back to v13 (which has
the `\n    subtype` line but no multirange parameter — multiranges postdate
it).

The `canonical` parameter is the same function, six statements further on and
unconditional in every major:

```c
	procname = PQgetvalue(res, 0, PQfnumber(res, "rngcanonical"));
	if (strcmp(procname, "-") != 0)
		appendPQExpBuffer(q, ",\n    canonical = %s", procname);
```

`rngcanonical` is a `regproc`, and a dump runs with `search_path` set to `''`,
so the name it renders to is schema-qualified.

**Observed.** Probed against `postgres:16-alpine` (16.15): `CREATE TYPE
public.myrange AS RANGE (subtype = float8);` dumps as `CREATE TYPE
public.myrange AS RANGE (\n    subtype = double precision,\n
multirange_type_name = public.mymultirange\n);` — note `float8` came back
canonicalised to the two-word `double precision`. A table with a
`public.mymultirange` column dumps that column with no accompanying type
definition anywhere in the file. The `canonical` parameter is observed against
a 16.15 dump of a range type declaring one; the fixture family carries no such
type, since a canonical function must be declared against the shell type and a
SQL function cannot take one (I11's `LANGUAGE internal` recipe is what it
takes).

**Consequence for `crate::pgtype`.** `TypeKind::Range` carries the companion
name so a column declared with it resolves to a multirange — a list of the
range's struct — instead of `Unknown`. The six built-in multirange names are recognized in the
built-in table alongside the six built-in range names, since like them they
appear bare and never reach the user-defined lookup (I8). The range grammar
tolerates a multi-line body and a multi-word subtype value.

**Verified against:** v18.6 source (`selectDumpableType()`,
`dumpRangeType()`), v13.23 source (`dumpRangeType()`, no multirange, and the
same `canonical = %s` append); probed `pg_dump` 16.15;
`fixtures/{13..18}/types/default.sql`'s
`public.myrange`/`public.myrange_multi` — all six routine versions, carrying
the PG13/PG14+ split in the `multirange_type_name` parameter's presence. No
fixture carries a `canonical` parameter, so that third claim rests on the
source at both ends of the supported range plus the 16.15 probe.
**Relied on by:** `decisions.md` ("Type resolution and decoders" — the mapping
table and "Ranges and multiranges"); `compare/walk.rs`'s `unanswerable_range` for the `canonical` parameter;
`declared.rs`'s companion lookup and `TypeKind::Range`'s
`multirange_type_name` and `canonical` fields.
**Re-verify:** `grep -n 'skip auto-generated array and multirange types' -A 4
src/bin/pg_dump/pg_dump.c` — confirm multiranges are still `DO_DUMMY_TYPE`;
`grep -n 'AS RANGE' -A 40 src/bin/pg_dump/pg_dump.c` — confirm the parameter
list is still emitted one-per-line, that `multirange_type_name` is still the
only trace of the companion, and that `rngcanonical` still reaches the body as
`canonical = %s`.

---

## I11 — A base type is emitted twice under one name, and both it and a shell type are reachable without compiled C

**Claim.** `pg_dump` emits a C-level base type as **two** TOC entries sharing
one type name: first `CREATE TYPE <name>;` under `Type: SHELL TYPE`, then the
full `CREATE TYPE <name> (INPUT = ..., OUTPUT = ..., ...)` under `Type: TYPE`.
A genuinely never-completed shell type emits only the first, also under
`Type: TYPE` (not `SHELL TYPE`).

Both shapes — and a user-defined range type — are creatable from **pure SQL**
against a stock server, with no compiled extension, so the fixture generator
can produce all three.

**Proof.** Two separate emitters: `dumpShellType()` writes `"CREATE TYPE %s;\n"`
with `.description = "SHELL TYPE"`, and `dumpUndefinedType()` writes the same
statement for a type that never got I/O functions, under the ordinary `TYPE`
description — its comment distinguishes "this case from where we have to emit
a shell type definition to break a circular dependency". `DefineType()`
(`typecmds.c`) requires the shell to exist first ("we must already have a
shell type, since there is no other way that the I/O functions could have been
created"), which is what makes the pair unavoidable rather than incidental.
The I/O functions themselves need no C source: `LANGUAGE internal` bodies
naming the built-in symbols `textin`/`textout` satisfy `CREATE FUNCTION`
against a shell return type (the server emits `NOTICE: return type ... is
only a shell` and proceeds). Creating a base type requires superuser
(`errmsg("must be superuser to create a base type")`), which the fixture
containers run as.

**Observed.** Probed against `postgres:16-alpine` (16.15). This is the whole
recipe:

```sql
CREATE TYPE public.myrange AS RANGE (subtype = float8);
CREATE TYPE public.shellonly;
CREATE TYPE public.mybase;
CREATE FUNCTION public.mybase_in(cstring) RETURNS public.mybase
    AS 'textin' LANGUAGE internal IMMUTABLE STRICT;
CREATE FUNCTION public.mybase_out(public.mybase) RETURNS cstring
    AS 'textout' LANGUAGE internal IMMUTABLE STRICT;
CREATE TYPE public.mybase (INPUT = public.mybase_in,
    OUTPUT = public.mybase_out, INTERNALLENGTH = VARIABLE,
    STORAGE = extended);
```

`pg_dump` then emits `mybase` twice (SHELL TYPE, then TYPE), `shellonly` once,
and `myrange` with its multirange parameter (I10).

The same three statements are in `scripts/fixture_schema_types.sql`, generated
across all six routine versions (`fixtures/<version>/types/default.sql`) and
backed by tables (`t_base_type`, `t_user_range`) so the types round-trip
through a real `COPY` block. `pg_dump` writes the completed `mybase` body's
parameters in its own order — `INTERNALLENGTH` first, then
`INPUT`/`OUTPUT`/`ALIGNMENT`/`STORAGE`.

**Consequence for `pgdt_dump::ddl` / `pgdt_codec::pgtype`.** One name is declared
twice, so `record_type` keeps one `TypeDef` per name: a definition replaces the
entry in place and a `Shell` never replaces one, and `resolve_user_type` finds
the completed base type rather than its shell.

**Verified against:** v18.6 source (`dumpShellType()`, `dumpUndefinedType()`,
`DefineType()`); probed `pg_dump` 16.15; `fixtures/{13..18}/types/default.sql`
— the same recipe across all six routine versions.
**Relied on by:** `decisions.md` ("D36").
**Re-verify:** `grep -n '"SHELL TYPE"' -B 12 src/bin/pg_dump/pg_dump.c` —
confirm `dumpShellType()` still emits a bare `CREATE TYPE x;` ahead of the
real definition; re-run the recipe above against the newest major.

---

## I12 — Large-object data is a line-oriented region that cannot contain a `COPY` block

**Claim.** In plain-format output, large-object *data* sits after every
`COPY` block and before post-data DDL, and its contents are ordinary
single-line SQL statements — `SELECT pg_catalog.lo_open('<oid>', 131072);`, a
run of `SELECT pg_catalog.lowrite(0, '\x…');`, `SELECT
pg_catalog.lo_close(0);` — each `BEGIN;`/`COMMIT;`-wrapped. No line inside
it can be mistaken for a `COPY` header or a `\.` terminator, because the
payload is a bytea hex literal and hex cannot contain a line break.

How many archive entries the data is split across differs by major, and the
routine version matrix (13-18) spans both shapes — confirmed by
`scripts/fixture_schema_objects.sql`'s two hand-built large objects, real
`pg_dump` output, all 6 versions (`fixtures/<version>/objects/default.sql`):

| | v13-16 | v17-18 |
|---|---|---|
| Definition entry (ownership/comment) | one `BLOB` entry per object | one `BLOB METADATA` entry per group of objects of one owner and ACL, up to 1,000 |
| Data entry | **one `BLOBS` entry for every large object in the dump**, one shared `BEGIN;`/`COMMIT;` wrapping every object's `lo_open`/`lowrite*`/`lo_close` run back to back | **one `BLOBS` entry per such group**, each with its own `BEGIN;`/`COMMIT;` |
| `lo_create` call | inside the `BLOB` definition entry | inside the `BLOB METADATA` definition entry, in the same position |

Large-object *definitions* (ownership, comments) are separate entries,
ahead of the pre-data boundary on v13-16 and from v17 in the data section,
between the sequences' values and the first `BLOBS` entry. Their `ACL`s sort with
them, and a plain dump prints each in a later pass, after the post-data DDL, as it
does every `ACL`.

**Proof.** `dbObjectTypePriorities` (`pg_dump_sort.c`) places
`PRIO_LARGE_OBJECT_DATA` between `PRIO_TABLE_DATA` and
`PRIO_POST_DATA_BOUNDARY`, and `PRIO_LARGE_OBJECT` (the definition entries)
before `PRIO_PRE_DATA_BOUNDARY` to v16 and directly before
`PRIO_LARGE_OBJECT_DATA` from v17 (`PRIO_BLOB_DATA` and `PRIO_BLOB` on v14 and v15,
unnamed numbers in the same order on v13) — so the data region sits in a fixed position
either way, never interleaved with table data. On v13-16, `pg_dump.c`
creates exactly one archive entry named `BLOBS` (`.description = "BLOBS"`)
covering every large object in the database; on v17+ (`pg_dump.c`, "Create a
BLOBS data item for the group, too") large objects are split into groups, each
group with its own `BLOBS` entry — a fixture with two large objects exercises
only one group, so the threshold, `MAX_BLOBS_PER_ARCHIVE_ENTRY`, is the source's
alone.
`_StartLOs()`/`_EndLOs()` (`pg_backup_null.c`, the plain format's archiver;
`_StartBlobs()`/`_EndBlobs()` before v16) emit the `BEGIN;`/`COMMIT;` wrapper
(one per data entry, whatever it covers) — `pg_backup_archiver.c`'s
`StartRestoreLOs()` writes its own only for `pg_restore`; `_StartLO()` emits the `lo_open(...)` line,
and `_WriteLOData()` there (`_WriteBlobData()` before v16) each chunk through
`appendByteaLiteralAHX()` as `SELECT pg_catalog.lowrite(0, %s);`.

**Size.** Chunks are `LOBBUFSIZE`-bounded but the region is not: hex encoding
roughly doubles the on-disk size of the objects, so a dump of a
large-object-heavy database can carry hundreds of gigabytes here. This is the
one inter-`COPY` gap not bounded by schema size.

**Consequence.** `_StartLOs()`/`_EndLOs()` are the *only* emitter
of a bare `BEGIN;`/`COMMIT;` pair anywhere in plain `pg_dump` output
(confirmed across the fixture set used to verify this entry), so
`crate::scan::Scanner` recognizes `BEGIN;` as a large-object region opener
(`State::InLargeObjectRegion`, the tier `State::InCopy` sits at) and skips
every line up to `COMMIT;` unread instead of emitting `Event::Line` for each
one (`decisions.md`, "D33").

On v17+, `crate::map::Builder` merges the several `BEGIN;`/`COMMIT;` regions
the scanner reports into one `Data(LargeObjects)` span, on the priority-band
fact above: `BLOB METADATA` and `COMMENT` definition entries sort entirely
*before* the first `BLOBS` data entry, their `ACL`s are printed after the whole
data section, and the `BLOBS` sort together in
their own contiguous band, so nothing else can legitimately arrive between two
of a v17+ file's `BLOBS` entries and a second `BEGIN;` arriving before any
span push is the same region continuing. An input violating this ordering
degrades to several smaller spans, still correctly tiled. An object's OID
is recoverable from the TOC header alone only on v17+, for a group of one
(`-- Data for Name: <oid>; Type: BLOBS`, a larger one's being `<first>..<last>`),
and otherwise from the `lo_open('<oid>', ...)` line; per-object spans are not built
either way.

**Verified against:** v13.23 through v18.6 source (`pg_dump_sort.c`
priorities; `dumpLOs`/`BLOBS`/`BLOB METADATA` entries; `_StartLOs`, `_StartLO`
and `_WriteLOData` in `pg_backup_null.c`) and
real fixture output on all 6 routine versions
(`fixtures/<version>/objects/default.sql`) — koji has no large objects, so
this is fixture-only.
**Relied on by:** `decisions.md` ("D33"); `pg-dump-compatibility.md`.
**Re-verify:** `grep -nE 'PRIO_(LARGE_OBJECT|BLOB)_DATA|DO_BLOB' src/bin/pg_dump/pg_dump_sort.c`
— confirm it still sits between `PRIO_TABLE_DATA` and
`PRIO_POST_DATA_BOUNDARY`; `grep -n 'lowrite' src/bin/pg_dump/pg_backup_null.c`
— confirm it still emits one bytea literal per
statement; `grep -n 'description = "BLOB' src/bin/pg_dump/pg_dump.c` — confirm
whether a given major still uses `BLOB`/`BLOBS` per-database or `BLOB
METADATA` per group.

---

## I13 — `pg_dump` emits table data only as `COPY … FROM stdin;` in TEXT format, or as `INSERT`

**Claim.** There is no `pg_dump` output in which a `COPY` block carries an
options clause. Data is emitted either as `COPY <table> [(<cols>)] FROM
stdin;` with COPY's default TEXT format, or — under `--inserts` /
`--column-inserts` — as `INSERT INTO` statements. No flag produces
`WITH (FORMAT csv)`, `WITH (FORMAT binary)`, a custom `DELIMITER`, or any
other `COPY` option.

**Proof.** `dumpTableData()` (`pg_dump.c`) branches on exactly one condition:

```c
if (dopt->dump_inserts == 0) {
    dumpFn = dumpTableData_copy;
    printfPQExpBuffer(copyBuf, "COPY %s ", copyFrom);
    appendPQExpBuffer(copyBuf, "%s FROM stdin;\n", fmtCopyColumnList(tbinfo, clistBuf));
} else {
    dumpFn = dumpTableData_insert;
}
```

The `COPY` branch is a fixed format string terminated by `FROM stdin;` — the
column list is the only variable part, and there is no code path that appends
anything after it. The server-side read is symmetric: `dumpTableData_copy()`
issues `COPY <table> <cols> TO stdout;` (or `COPY (SELECT …) TO stdout;` for
foreign tables and partition-root loads), again with no options clause.
`grep -rni csv src/bin/pg_dump/` matches nothing whatsoever. `pg_backup_tar.c`
independently assumes the same shape, validating that a stored `copyStmt`
ends in the literal `" FROM stdin;\n"`.

**Consequence.** The scanner's `parse_copy_header` rejects any `COPY` line
carrying a trailing `WITH (...)` and treats it as ordinary SQL rather than
guessing — safe because `pg_dump` never emits one, so such a line is either
not `pg_dump` output or inside a dollar-quoted body, where it must be ignored
anyway. CSV-format `COPY` blocks are a non-shape, not a compatibility gap:
see `pg-dump-compatibility.md`. `--inserts` *is* a real output shape,
read as `INSERT` runs (`decisions.md`, "D33").

**Verified against:** v13.23, v16.15 and v18.6 source (`dumpTableData()`,
`dumpTableData_copy()`, `pg_backup_tar.c`'s `copyStmt` check) — the `COPY`
format string is unchanged across all three. Also consistent with every
fixture in `fixtures/` and with koji (`pg_dump 16.14`), none of which
contains a `COPY` line with an options clause.
**Relied on by:** `crates/pgdt-core/src/copy.rs`'s `parse_copy_header` (its doc
comment states the deliberate non-match for `WITH (...)`);
`pg-dump-compatibility.md` ("`COPY` header variants" and "CSV-format `COPY`
blocks").
**Re-verify:** `grep -n 'FROM stdin' src/bin/pg_dump/pg_dump.c` — confirm the
statement is still built from a fixed format string with no options clause;
`grep -rni csv src/bin/pg_dump/` — confirm it still matches nothing.

---

## I14 — `real`/`double precision` switch to scientific notation at a fixed exponent threshold, not by digit count

**Claim.** `float4out`/`float8out` render the shortest round-trip decimal
(I4 already establishes this part) in fixed-point form when the value's
decimal exponent is in `[-4, 6)` for `real` or `[-4, 15)` for `double
precision`, and in scientific notation (`d.ddde±NN`, sign always shown,
exponent zero-padded to at least 2 digits) otherwise. The threshold is the
literal constant (6 / 15) — not the number of significant digits the
shortest-round-trip representation happens to have, which is what a
textbook `%g` implementation switches on instead.

**Proof.** `float4out`/`float8out_internal` (`src/backend/utils/adt/float.c`)
call `float_to_shortest_decimal_buf`/`double_to_shortest_decimal_buf`, which
live in `src/common/f2s.c`/`d2s.c` (PostgreSQL's port of the public-domain
Ryu algorithm). Each file's `to_chars` picks the format directly on the
computed display exponent:

```c
// src/common/f2s.c
if (exp >= -4 && exp < 6)
    return to_chars_df(v, olength, result) + sign;
// src/common/d2s.c
if (exp >= -4 && exp < 15)
    return to_chars_df(v, olength, result + index) + sign;
```

`6` and `15` are `FLT_DIG`/`DBL_DIG`'s values written as literals in the
Ryu-derived formatter, not references to those macros (which are used
elsewhere in `float.c` only for the *non*-shortest-decimal fallback path,
`extra_float_digits <= 0`) — a coincidence of naming, not of code path, but
the threshold value is identical either way.

**Observed shape.** `real`: `1e5` → `100000`, `1e6` → `1e+06`. `double
precision`: `1e14` → `100000000000000` (`1e14`, 15 digits), `1e15` →
`1e+15`; `123456789012345` (15 digits, exponent 14) prints fixed,
`1234567890123456` (16 digits, exponent 15) prints
`1.234567890123456e+15` — digit count is not what switched it, the exponent
crossing 15 is. Confirmed against a running `postgres:16-alpine`
(`extra_float_digits = 3`) as well as the source above.

**Relied on by:** `crates/pgdt-codec/src/value/float.rs`'s `render_f32`/`render_f64`
(`docs/design/decisions.md`, "D45"), whose fixed/scientific decision uses
`FLT_DIG`/`DBL_DIG` (6/15) as the threshold, and the round-trip test under
`decisions.md`'s "D73".
**Re-verify:** `grep -n 'exp >= -4' src/common/f2s.c src/common/d2s.c` —
confirm the literal thresholds are still `6` and `15`.

---

## I15 — `COPY TO`'s TEXT-format output uses a small, fixed escape set

**Claim.** `COPY ... TO` (what `pg_dump` uses for table data) escapes exactly
seven things in a field's text: the six control-character mnemonics `\b \f
\n \r \t \v` and a literal backslash (doubled: `\\`). Every other byte,
including other ASCII control characters and the high bytes of multibyte
UTF-8, is written unescaped. The octal (`\NNN`) and hex (`\xNN`) forms are a
`COPY FROM` *reader* convenience only — `COPY TO` never emits them.

**Proof.** `CopyAttributeOutText` (`src/backend/commands/copyto.c`) switches
on each byte: bytes `< 0x20` go through a `switch` that maps only `\b \f \n
\r \t \v` to their letter form (`case '\b': c = 'b'; break;`, etc.) and falls
through unescaped for anything else in that range unless it's the delimiter
byte; `c == '\\'` is the only non-control-character case that gets
backslash-prefixed. No code path in `copyto.c` ever writes `\NNN` or `\xNN`.

**Verified against:** `CopyAttributeOutText` in `release-v18.6/src/backend/commands/copyto.c`
(identical logic in `release-v16.15`), and the `public.escapes` fixture (one
row per `chr(n)` codepoint) round-tripping through
`pgdt_core::escape_field`/`unescape_field` byte-for-byte —
`copy_text_escaping_round_trips_through_postgres`, `tests/scan.rs`.

**Relied on by:** `crates/pgdt-core/src/copy.rs`'s `escape_field`, which
implements these seven escapes only — `unescape_field`'s inverse for text
`pg_dump` could have produced, not a general COPY-text encoder. Also
`decisions.md`, "D52": `\n` is one of the seven, so a literal LF byte inside a
data region is always a row boundary and never part of a value, which makes an
LF-split of an open `COPY` block's interior a split into whole rows.

**Re-verify:** `grep -n "case '\\\\b'" src/backend/commands/copyto.c` in a new
major's source — confirm the mnemonic set and the "no octal/hex on output"
shape are unchanged.

---

## I16 — The TOC comment's `Type:` vocabulary is closed, and its `Owner:` field is the only owner record for most objects

**Claim.** Two properties of the TOC header comment I3 guarantees is present.

*Closed vocabulary.* The `Type:` field ranges over a finite, source-enumerable
set: 57 string literals assigned to `ArchiveEntry.description` across
`src/bin/pg_dump/*.c`, plus seven computed values — `reltypename` ∈ {`TABLE`,
`VIEW`, `MATERIALIZED VIEW`, `FOREIGN TABLE`} and `keyword` ∈ {`FUNCTION`,
`PROCEDURE`, `CHECK CONSTRAINT`, `CONSTRAINT`} — for a universe of ~63 kinds.
No path constructs a description from catalog text, so the set cannot grow
except by an upstream source change.

*Owner is TOC-only for inherited-ownership objects.* `_printTocEntry()` emits
`ALTER … OWNER TO` only for objects whose ownership is independently settable.
Indexes, constraints, ACL entries, column defaults, `SEQUENCE OWNED BY` and
`SEQUENCE SET` entries inherit ownership from their parent and emit no such
statement, so their owner appears **only** in the comment's `Owner:` field.

`--no-owner` suppresses both halves consistently — the TOC field becomes
`Owner: -` and the statements are dropped — so the two sources can never
disagree.

**Proof.** Enumerable directly from source (see re-verify). Measured on the
koji sample (`pg_dump 16.14`, 603 TOC entries): `TABLE` 75, `SEQUENCE` 30,
`FUNCTION` 8, `SCHEMA` 2, `DATABASE` 1, `TYPE` 1 — all 117 emitting `OWNER TO`;
`FK CONSTRAINT` 191, `CONSTRAINT` 112, `INDEX` 59, `ACL` 34,
`SEQUENCE OWNED BY` 30, `DEFAULT` 30, `SEQUENCE SET` 30 — 486 entries, none
emitting `OWNER TO`. `--no-owner` behaviour observed in
`fixtures/18/edge_cases/no-owner.sql`: 22 `Owner: -` headers, zero `OWNER TO`.

**Scope limit.** Both properties are about `pg_dump`'s own archiver. A
`pg_dump`-compatible dump produced by other ecosystem tooling may carry no TOC
comments at all, which is why `decisions.md` treats them
as an enrichment layer over a statement-driven pass rather than as the primary
structure.

**Verified against:** v18.6 source; koji (`pg_dump 16.14`); fixtures at 18.7.

**Relied on by:** `decisions.md` ("D30"; "D31").

**Re-verify:**

```sh
grep -rhoP '\.description = "\K[^"]+' src/bin/pg_dump/*.c | sort -u   # the 57 literals
grep -n 'reltypename = \|keyword = ' src/bin/pg_dump/pg_dump.c        # the computed 7
```

Confirm no new `.description =` assignment reads a catalog value, and that
`_printTocEntry()`'s ownership branch still gates on the entry's own `owner`
field rather than emitting unconditionally.

---

## I17 — `INSERT`-format table data has no line-anchored statement boundary

**Claim.** In `pg_dump --inserts` / `--column-inserts` output, a statement can
span multiple physical lines: values are single-quoted SQL literals, and a
value containing a newline puts the remainder of its statement on the next
line, which begins with the literal's continuation rather than `INSERT INTO`.
There is therefore **no line-anchored marker** for the end of an `INSERT` run,
unlike a `COPY` block (I7) or the large-object region (I12). Finding a real
statement end requires lexing its literals, under the setting I50 says the
dump states.

A `TABLE DATA` TOC entry is also emitted for tables with **zero** rows, so an
`INSERT` run may legitimately contain no statements at all.

**Proof.** Observed directly in real `pg_dump` output.
`fixtures/*/edge_cases/inserts.sql`'s `public.escapes` table holds one row per
`chr(n)` codepoint; row 10 (`chr(10)`, a newline) emits

```
INSERT INTO public.escapes VALUES (10, '
');
```

across two physical lines, the second beginning `');`. Row 13 (`chr(13)`) does
the same. `public.empty_table` carries a `TABLE DATA` header with no statements
under it.

**Scope limit.** Applies to `INSERT`-format data only. `COPY` blocks and the
large-object region keep their line-anchored guarantees; this invariant exists
precisely because those two do not extend to the third bulk region.

**Verified against:** fixtures at 13.23 through 18.7.
**Relied on by:** `decisions.md` ("D33"), which is why `INSERT` runs get a string-aware scan
rather than the prefix check the other two regions allow.
**Re-verify:** `grep -A1 "VALUES (10, '$" fixtures/*/edge_cases/inserts.sql`
— confirm the statement still breaks across lines on a newline-bearing value.

---

## I18 — The TOC header line's field grammar: fixed order, optional trailing `Tablespace:`, two shapes of "no value"

**Claim.** `_printTocEntry()` writes the header line (I3) as one `ahprintf`
call with fields in a fixed order and literal separators:

```
-- [Data for |Statistics for ]Name: <tag>; Type: <desc>; Schema: <schema>; Owner: <owner>[; Tablespace: <tablespace>]
```

`Tablespace:` is appended only when `te->tablespace` is non-empty and
`ropt->noTablespace` is unset — every other header lacks the suffix entirely,
not an empty one.

"No value" for `Schema:`/`Owner:` is written by `sanitize_line(str,
want_hyphen)`, and which shape appears depends on the **caller's
`want_hyphen`**, not on the field: `Schema:` always passes `want_hyphen =
true` (so an absent schema is always `-`), while `Owner:` passes
`ropt->noOwner ? NULL : te->owner` with `want_hyphen = true` too — **except**
some entry kinds (observed: `COMMENT`) pass `te->owner = ""` (empty string,
not `NULL`) directly, which `sanitize_line` leaves as `""` rather than
substituting `-` (the hyphen substitution only fires on a true `NULL`). So a
reader must treat both `-` and empty as "no value" for `Owner:`, but only `-`
for `Schema:`.

**Proof.** `pg_backup_archiver.c`'s `_printTocEntry()` (see re-verify for the
exact `ahprintf` call) and `dumputils.c`'s `sanitize_line()`. Observed in
fixtures: `fixtures/*/objects/verbose.sql` has `-- Name: EXTENSION
postgres_fdw; Type: COMMENT; Schema: -; Owner: ` (trailing space, empty
owner); `fixtures/*/edge_cases/no-owner.sql` (`--no-owner`) has `Owner: -`
throughout instead.

**Scope limit.** None — closed by the `objects` fixtures. `Tablespace:` is
exercised by `fixtures/<version>/objects/default.sql`'s
`objects.tablespaced_table` (all 6 routine versions:
`-- Name: tablespaced_table; Type: TABLE; Schema: objects; Owner: postgres;
Tablespace: fixture_ts`), created via `generate_fixtures.py`'s
`prepare_tablespace_dir` (`mkdir`/`chown` in the fixture container, then
`CREATE TABLESPACE fixture_ts LOCATION ...` in
`scripts/fixture_schema_objects.sql`). `TOC_PREFIX_STATS` is exercised by
`fixtures/18/objects/stats.sql` (`-- Statistics for Name: events;
Type: STATISTICS DATA; Schema: objects; Owner: -`, `dumpRelationStats` setting no
owner). The flag that produces
it is `--statistics`; `--with-statistics` exists in no version.
`map::toc::parse_toc_header_line` recognizes all three prefixes; the boundary
signal `looks_like_toc_name_line` recognizes `TOC_PREFIX_STATS`, whose entry
runs into the statement it heads, but not `TOC_PREFIX_DATA`, whose comment its
`COPY` block or `INSERT` run absorbs instead, so a statement intervening under
I31 does not take the entry.

**Verified against:** v18.6 source; fixtures at 13.23 through 18.7 for the
`Schema:`/`Owner:` placeholder shapes and the `Tablespace:` suffix; v18.7
fixture for `TOC_PREFIX_STATS` (PG18+ only, per `--statistics`'s own
availability).
**Relied on by:** `pgdt_dump`'s `map::toc::parse_toc_header_line`, which splits the
line on these exact literal separators in this exact order.
**Re-verify:**

```sh
grep -n 'ahprintf(AH, "-- %sName: %s; Type: %s; Schema: %s; Owner: %s"' src/bin/pg_dump/pg_backup_archiver.c
grep -n 'Tablespace: %s' src/bin/pg_dump/pg_backup_archiver.c
grep -n "if (\*s == '\\\\n' || \*s == '\\\\r')" src/bin/pg_dump/dumputils.c
```

Confirm the field order and separators are unchanged, and that
`sanitize_line`'s `NULL`-only hyphen substitution still holds.

---

## I19 — The role/tablespace statement shapes `dumputils.c`/`_selectTablespace()` emit are fixed and never appear inside a TOC entry's own header

**Claim.** Four statement shapes, each a single physical line ending in `;`,
carry every role/tablespace reference a TOC header's `Owner:`/`Tablespace:`
fields (I16/I18) don't already cover:

- `GRANT <privs> ON <type> [<name>] TO <grantee>[ WITH GRANT OPTION];` —
  `buildACLCommands()`'s `"%sGRANT %s ON %s "` + literal `"TO "` + either the
  literal, unquoted, uppercase pseudo-role `PUBLIC` or `fmtId(grantee)`.
- `REVOKE <privs> ON <type> [<name>] FROM <grantee>;` — the same function's
  `"%sREVOKE %s ON %s "` + literal `"FROM "` + the same two grantee shapes.
- `ALTER DEFAULT PRIVILEGES FOR ROLE <owner> [IN SCHEMA <nspname>] ` —
  `buildDefaultACLCommands()`'s literal prefix, `fmtId(owner)`, concatenated
  directly onto one of the two shapes above to form a single statement (one
  line, one `;`) rather than two.
- `SET default_tablespace = <value>;` — `_selectTablespace()`'s
  `"SET default_tablespace = %s"`, where `<value>` is `fmtId(tablespace)` for
  a real tablespace or the literal quoted empty string `''` when reverting to
  the database's own default (`want == ""`).

None of these four is itself a TOC entry (`_printTocEntry()` never assigns
one of `_printTocEntry`'s own `ArchiveEntry.description` values to a
`GRANT`/`REVOKE`/`SET` statement — a `GRANT`/`REVOKE` line is instead a `TOC`
entry's own `defn` under kind `ACL`/`DEFAULT ACL`, and `SET default_tablespace`
is framing pg_dump writes ahead of a definition, not a `defn` of its own), so
none is reachable through I16/I18's `Owner:`/`Tablespace:` fields — a reader
needs the statement text itself.

**Proof.** `dumputils.c`'s `buildACLCommands()` (`"%sGRANT %s ON %s "`/
`"%sREVOKE %s ON %s "`/`"TO "`/`"FROM "`/`"PUBLIC;\n"`) and
`buildDefaultACLCommands()` (`"ALTER DEFAULT PRIVILEGES FOR ROLE %s "`);
`pg_backup_archiver.c`'s `_selectTablespace()` (`"SET default_tablespace = %s"`
/ the `want == ""` branch's literal `''`). Byte-identical across
v13.23 through v18.6 (the `ALTER ... OWNER TO` emission point sits elsewhere
in v13 than in v18 — a helper-buffer refactor — while the text it produces is
identical; see I16). Observed in
`fixtures/16/objects/default.sql`: `GRANT SELECT ON TABLE objects.events TO
fixture_reader;`, `GRANT SELECT ON TABLE objects.widgets TO PUBLIC;`, `ALTER
DEFAULT PRIVILEGES FOR ROLE postgres IN SCHEMA objects GRANT SELECT ON TABLES
TO fixture_reader;`, `SET default_tablespace = '';`.

**Scope limit.** None — closed by the `objects` fixtures. `REVOKE` is exercised by
`objects.no_public_execute()`: revoking a function's default PUBLIC `EXECUTE`
privilege is the one ACL shape whose target state has *fewer* privileges than
the default, so `pg_dump`'s ACL diff emits a solo `REVOKE ALL ON FUNCTION
objects.no_public_execute() FROM PUBLIC;` with no offsetting `GRANT` —
confirmed across all 6 routine versions. (Revoking a privilege from an
*owner* instead pairs the `REVOKE` with a `GRANT` restoring the owner's
remaining implicit privileges — still both of I19's shapes, but not a solo
`REVOKE`.) A non-empty `SET default_tablespace` value is exercised by
`objects.tablespaced_table` (`SET default_tablespace = fixture_ts;` ahead of
its definition, `SET default_tablespace = '';` after) — the same fixture I18's
`Tablespace:` claim cites.

**Verified against:** v13.23 through v18.6 source; `fixtures/16/objects/default.sql`
for the `GRANT`/`REVOKE`/`ALTER DEFAULT PRIVILEGES`/`SET default_tablespace`
(both a real tablespace and the reset) shapes.

**Relied on by:** `decisions.md` ("D30") — `ddl::refs::extract_statement_cross_refs` matches these four
shapes by marker substring rather than a full grammar.

**Re-verify:**

```sh
grep -n '"%sGRANT %s ON %s \|"%sREVOKE %s ON %s \|appendPQExpBufferStr(thissql, "TO \|appendPQExpBufferStr(firstsql, "FROM ' src/bin/pg_dump/dumputils.c
grep -n '"ALTER DEFAULT PRIVILEGES FOR ROLE %s "' src/bin/pg_dump/dumputils.c
grep -n '"SET default_tablespace = %s"\|default_tablespace = ..' src/bin/pg_dump/pg_backup_archiver.c
```

Confirm the four literal shapes and their separators are unchanged.

---

## I20 — The three nested literal forms use two different escape conventions, not one

**Claim.** Inside a `COPY` field, the container literals `pg_dump` can emit for
a non-scalar value quote and escape their parts by three closely related but
**non-identical** rules. Specifically:

| Form | Wrapper | Separator | Quote when a part… | Inside a quoted part |
|---|---|---|---|---|
| array (`array_out`) | `{`…`}` | the element type's `typdelim`, `,` for every type except `box` | is empty, is `NULL` case-insensitively, or contains `"` `\` `{` `}` the delimiter, or whitespace | `"` → `\"`, `\` → `\\` (**backslash**) |
| composite (`record_out`) | `(`…`)` | `,` | is empty, or contains `"` `\` `(` `)` `,` or whitespace | `"` → `""`, `\` → `\\` (**doubling**) |
| range bound (`range_bound_escape`) | `[`/`(` … `]`/`)` | `,` | is empty, or contains `"` `\` `(` `)` `[` `]` `,` or whitespace | `"` → `""`, `\` → `\\` (**doubling**) |

Three further asymmetries follow from the same functions:

- **An array distinguishes a NULL element from the string `NULL` by quoting
  alone** — a SQL NULL element is emitted as bare `NULL`, and a element whose
  text is `NULL` is force-quoted to `"NULL"`. A composite instead spells a NULL
  field as *nothing at all* between its separators, and force-quotes an empty
  string to `""`. A range bound cannot be NULL; an absent bound is likewise
  nothing at all, and `""` is an empty-string bound.
- **`array_out` prefixes the literal with `[lb:ub]`… `=` for every dimension
  whenever any dimension's lower bound is not 1**, and returns the bare `{}`
  for any array with zero elements regardless of its dimensionality.
- **A multirange (`multirange_out`) does not quote or escape its member ranges
  at all** — it concatenates each `range_out` result inside `{`…`}`, separated
  by `,`. The member's own bracket characters are what make it re-parseable.

All of this sits *inside* the COPY TEXT field escaping of I15, which is undone
first: `copy::unescape_field` returns the literal exactly as the `*_out` function
produced it.

**Proof.** `array_out()` in `src/backend/utils/adt/arrayfuncs.c` — the
`needquote` computation (empty string, `pg_strcasecmp(values[i], "NULL")`, then
the per-character scan for `"`/`\`/`{`/`}`/`typdelim`/`array_isspace`), the
`needdims` loop over `AARR_LBOUND`, and the emit loop that writes `*p++ = '\\'`
before a `"` or `\`. `record_out()` in `rowtypes.c` — the `nq` scan over
`"`/`\`/`(`/`)`/`,`/`isspace`, and its emit loop, which appends the character
*itself* before re-appending it. `range_bound_escape()` in `rangetypes.c` — the
same doubling emit loop, over a scan that adds `[` and `]`.
`multirange_out()` in `multirangetypes.c` appends `OutputFunctionCall` results
with no escaping step between them.

**Scope limit.** These are the *output* functions, so the invariant is about
what a dump contains, not about what the corresponding `*_in` functions accept.
Those are considerably more permissive, and disagree with each other where
these three merely differ — **I44** is that half. A reader must handle what is
emitted; a *renderer* that claims to reproduce a dump byte-for-byte must
reproduce the `needquote` predicates exactly, including the `NULL` case-fold
and the whitespace test.

**Verified against:** v13.23, v16.15, v18.6 — the `needquote`/`nq` predicates
and both emit loops are character-for-character identical across all three.

**Relied on by:** `decisions.md`, "D45" — the decoder's
parameterization, and the exactness requirement on render-back — and "D151",
the same grammar walked.

**Re-verify:**

```sh
grep -n 'force quotes for literal NULL' -B12 -A30 src/backend/utils/adt/arrayfuncs.c
grep -n 'sprintf(ptr, "\[%d:%d\]"' -B12 src/backend/utils/adt/arrayfuncs.c
grep -n 'Detect whether we need double quotes' -A30 src/backend/utils/adt/rowtypes.c
grep -n 'range_bound_escape' -A35 src/backend/utils/adt/rangetypes.c
grep -n 'multirange_out' -A30 src/backend/utils/adt/multirangetypes.c
```

Confirm array still backslash-escapes while composite and range bound still
double, and that the quote-forcing character sets are unchanged.

---

## I21 — An array's dimensionality and lower bounds are per *value*, and appear nowhere in the DDL

**Claim.** `pg_dump` writes an array column's declared type with exactly one
trailing `[]` however it was declared — `integer[][]` and `integer[3]` both
come back as `integer[]` — because PostgreSQL's type system does not record
dimensionality. The number of dimensions and the lower bound of each are
properties of the individual stored value, and **two rows of the same column
may legitimately disagree about both**.

**Proof.** `doc/src/sgml/array.sgml:62` — "The current implementation does not
enforce the declared number of dimensions either." `pg_dump` writes a column's
type with `format_type(atttypid, atttypmod)`, which reconstructs an array as
the element type plus a single `[]`: columns declared `int[][]`, `int[3]` and
`int[]` all print `integer[]`, and the `attndims` that did record the
declaration (2, 1, 1 respectively) is discarded. Observed directly: a single
`int[]` column accepts `{1,2}`, `{{1,2},{3,4}}` and `[0:2]={7,8,9}` in three
consecutive rows, and `COPY … TO STDOUT` emits each one back in the shape it
was stored (see the re-verify script below).

**Scope limit.** A domain over an array (`CREATE DOMAIN d AS int[]`) can carry a
`CHECK` constraint that pins dimensionality, but the constraint text is not
something type resolution interprets — the invariant holds for anything this
project reads out of the declared type.

**Verified against:** v16.15 (behaviour, live server); the `format_type`
reconstruction is unchanged v13.23 through v18.6.

**Relied on by:** `decisions.md`, "Type resolution and decoders" (the array paragraph)
and "D35" — it is the reason an array column's Arrow type
cannot be settled from the DDL alone.

**Re-verify:**

```sh
grep -n 'does not enforce the declared' -A3 doc/src/sgml/array.sgml
psql -X -q <<'SQL'
create temp table i21 (v int[][]);
insert into i21 values ('{1,2}'), ('{{1,2},{3,4}}'), ('[0:2]={7,8,9}');
select format_type(atttypid, atttypmod), attndims from pg_attribute
  where attrelid = 'i21'::regclass and attname = 'v';
copy i21 to stdout;
SQL
```

The declared type must print as `integer[]` (with `attndims` 2, showing the
declaration was recorded and then discarded) and the three values must come
back in three different shapes.

---

## I22 — A domain inherits its base type's array delimiter, and `box` is the only built-in whose delimiter is not `,`

**Claim.** Two halves, and the decision below needs both:

1. **`box` is the only entry in `pg_type.dat` with a non-default `typdelim`.**
   Every other built-in separates array elements with `,`.
2. **`CREATE DOMAIN` copies `typdelim` from its base type**, so a domain over
   `box` has delimiter `;`, and so does a domain over a domain over `box`. The
   DDL `pg_dump` writes for that domain records nothing about it — `CREATE
   DOMAIN` has no `DELIMITER` clause — so **the base type's name is the only
   trace of the delimiter in the file.**

**Proof.** `src/include/catalog/pg_type.dat` contains exactly one `typdelim =>
';'` line, on `box`, identical in v13.23 through master.
`src/backend/commands/typecmds.c`, in the domain-definition path: `/* Array
element Delimiter */ delimiter = baseType->typdelim;` — alongside the same
copy-from-base treatment given to alignment, storage, category and the output
function. A user-defined base type may also set one (`CREATE TYPE … DELIMITER =
';'`), and there `pg_dump` *does* emit the clause: `dumpBaseType` writes
`DELIMITER = ` and the value through `appendStringLiteralAH` wherever
`typdelim` is not `,`, and `DefineType` takes the literal's first byte (`delimiter
= p[0]`, in `typecmds.c`). Such a type resolves as `TypeKind::Base` and is
refused on its own account, but an array of it beneath a composite is split at
the clause's byte.

**Scope limit.** Composites are unaffected: `record_out`
(`src/backend/utils/adt/rowtypes.c`) writes `appendStringInfoChar(&buf, ',')`
unconditionally, with no reference to any field type's `typdelim`. Ranges and
multiranges likewise separate with a literal `,`; arrays are the entire
exposure.

**Verified against:** v13.23, v18.6 and master (`pg_type.dat`); v18.6
(`typecmds.c`, `rowtypes.c`); v13.23 and v18.6 (`dumpBaseType`'s clause,
`DefineType`'s first byte); and the `emitters` fixture at every routine major,
whose `bt_varchar` declares `;` and whose `COPY` text separates its array's
elements with it.

**Relied on by:** `decisions.md`, "Type resolution and decoders" (both array refusals)
and "D45" — it is why the opaque-element refusal tests the
element type *after* domain unwrapping rather than the declared string, and why
the array separator can stay hardcoded to `,` once it does; and
`ddl::types::base_type_delimiter`, `declared::typdelim`, and `grammar::walk`'s
`Check::grammar`, which splits a strict parse's `box[]` column at `;`, and
`array_delimiter`, which splits a nested array of a base type at its `DELIMITER`.

**Re-verify:**

```sh
grep -rn "typdelim => ';'" src/include/catalog/pg_type.dat
grep -n 'Array element Delimiter' -A1 src/backend/commands/typecmds.c
grep -n 'delimiter = p\[0\]' src/backend/commands/typecmds.c
grep -n 'DELIMITER = ' -B1 -A1 src/bin/pg_dump/pg_dump.c
grep -n "appendStringInfoChar(&buf, ',')" src/backend/utils/adt/rowtypes.c
psql -X -q <<'SQL'
create domain dbox as box;
create temp table i22 (v dbox[]);
insert into i22 values (array['(1,2),(3,4)'::dbox, '(5,6),(7,8)'::dbox]);
copy i22 to stdout;
drop domain dbox cascade;
SQL
```

The first grep must return exactly one line (`box`). The `COPY` output must
separate the two elements with `;`, not `,`.

---

## I23 — A zero-field composite is legal, and `()` is what both it and a one-field NULL are written as

**Claim.** `CREATE TYPE x AS ();` is accepted, `pg_dump` re-emits it with an
empty body (`CREATE TYPE public.x AS (\n);`), and `record_out` writes its
value as `()`. **That literal is not unique to it**: a composite with one
field holding SQL NULL is written `()` as well, and so is a composite whose
every field has been dropped. So the literal alone cannot say how many fields
a record has, and **the declared field list is the only thing that can** —
arity has to be joined in from the type definition, never inferred from the
text.

**Proof.** `record_out()` in `src/backend/utils/adt/rowtypes.c` writes `(`,
loops over the tuple descriptor's columns, and writes `)`. A zero-column
descriptor runs the loop zero times. A NULL column takes the `if (nulls[i]) {
/* emit nothing... */ continue; }` arm, and `needComma` is still false for the
first column, so a one-column NULL record emits nothing between the
parentheses either. A dropped column is `continue`d over before `needComma` is
set. `dumpCompositeType()` in `src/bin/pg_dump/pg_dump.c` writes `CREATE TYPE
%s AS (`, appends one `\n\t<name> <type>` per non-dropped attribute, and
closes with `appendPQExpBufferStr(q, "\n);\n")` — no attribute writes nothing
between them.

**Scope limit.** This is about the *output* form only. It says nothing about
whether a zero-field composite is useful, and note that under
`--binary-upgrade` a dropped attribute is *not* skipped: it becomes an
`INTEGER /* dummy */ ` placeholder (I5's shape), so a type whose fields were
all dropped has a non-empty body in that dump and an empty one in an ordinary
dump.

**Verified against:** v13.23, v16.15, v18.6, master (`rowtypes.c` byte-identical
in the relevant loop; `pg_dump.c` identical modulo line numbers), plus
`fixtures/{13..18}/types/default.sql`'s `public.empty_comp` /
`t_composite.v_empty_comp`, whose DDL and `()` values are identical on all six.

**Relied on by:** `decisions.md`, "D36" (the all-or-nothing field list);
`TypeKind::Composite::fields`, an `Option` because "no fields parsed" and "no
fields declared" have to stay distinguishable in the type definition when the
literal cannot tell them apart.

**Re-verify:**

```sh
grep -n 'emit nothing' -B8 src/backend/utils/adt/rowtypes.c
grep -n 'CREATE TYPE %s AS (' -A50 src/bin/pg_dump/pg_dump.c
psql -X -q <<'SQL'
create type i23 as ();
create temp table i23t (a i23, b i23);
insert into i23t values ('()', null);
copy i23t to stdout;
drop table i23t; drop type i23;
SQL
```

The `COPY` output must be `()` followed by `\N`.

---

## I24 — A dump's type graph is acyclic: no type can contain itself, through any nesting

**Claim.** Following a declared type through composite fields, domain base
types, range subtypes and array element types always terminates. PostgreSQL
refuses to create a composite type that contains itself by any of those
routes, directly (`i24` with a field of type `i24[]`) or mutually (`a` with a
field of `b`, then `b` given a field of `a`), so no dump can hold one.

**Proof.** `CheckAttributeType()` in `src/backend/catalog/heap.c` carries a
`containing_rowtypes` list and errors — `"composite type %s cannot be made a
member of itself"` — when it re-enters a rowtype already on it. Its recursion
covers every route this project's resolution walks: `TYPTYPE_DOMAIN` recurses
on `getBaseType`, `TYPTYPE_COMPOSITE` on each attribute, `TYPTYPE_RANGE` on
`get_range_subtype`, `TYPTYPE_MULTIRANGE` on `get_multirange_range`, and a
final `get_element_type` arm recurses into an array's element type "in case
they are composite". Domains carry a separate guarantee: a domain's base type
must exist before the domain does.

**Scope limit.** This is a property of what PostgreSQL will *create*, so it
holds for every real dump and says nothing about a hand-edited file. It is
also silent about `RECORD`/`ANYARRAY` pseudo-types, which the same function
exempts and which never appear as a column's declared type in `pg_dump`
output.

**Verified against:** v13.23 and v18.6 (`heap.c`, same check and message),
plus both rejections observed live on the local PostgreSQL 16 instance.

**Relied on by:** `declared.rs`'s domain walk — it is why the type walks of `pgtype.rs` and `compare/walk.rs`
can be bounded by the number of definitions the file declares: a path that
visits more has visited one twice, which only a file this does not hold for
reaches, and it answers `Unknown` rather than recursing without end.

**Re-verify:**

```sh
grep -n 'cannot be made a member of itself' -A6 src/backend/catalog/heap.c
grep -n 'Must recurse into array types' -A6 src/backend/catalog/heap.c
psql -X -q <<'SQL'
begin;
create type i24 as (x integer);
alter type i24 add attribute y i24[];
rollback;
SQL
```

The `ALTER TYPE` must fail with `composite type i24 cannot be made a member of
itself`; a version that accepted it would make unbounded recursion reachable.

---

## I25 — An `array_out` literal's dimensionality is exactly its leading `{` run

**Claim.** For any value `array_out` writes, the number of `{` characters at
the start of the literal — after an optional `[lb:ub]…=` prefix — is exactly
the array's dimension count, and **no element can extend that run**. Three
sub-claims, all from the same function:

1. The output opens with exactly `ndim` braces.
2. Any element whose text contains `{` is force-quoted, so an unquoted element
   can never begin with one.
3. An empty array is written `{}` whatever its dimensionality, so that literal
   carries no dimension count at all — and it is emitted before the
   lower-bound prefix is ever formatted, so `{}` never carries one.

A fourth, from the header: `MAXDIM` is **6**, so a run longer than that did not
come from `array_out`.

**Proof.** `src/backend/utils/adt/arrayfuncs.c`, `array_out()`. The output
loop is `APPENDCHAR('{')` once, then `for (i = j; i < ndim - 1; i++)
APPENDCHAR('{')` with `j == 0` on the first iteration — `1 + (ndim - 1)`
braces. The quoting test is `else if (ch == '{' || ch == '}' || ch == typdelim
|| array_isspace(ch)) needquote = true`, applied to every character of every
element. The empty case is `if (nitems == 0) { retval = pstrdup("{}");
PG_RETURN_CSTRING(retval); }`, which returns before the `needdims` block that
formats `[lb:ub]`. `MAXDIM` is `#define MAXDIM 6` in
`src/include/utils/array.h` on v14+ and in `src/include/c.h` on v13 — the
same value, a moved `#define`, which is why the re-verification below greps
both.

**Scope limit.** This is a property of `array_out`'s *output*, which is what a
dump contains. Array *input* syntax is far more permissive — whitespace
between braces, unquoted elements containing braces are rejected rather than
accepted, and so on — so nothing here licenses reading a hand-written literal.
A file edited by hand can therefore carry a brace run this rule misreads;
`MAXDIM` bounds how far a consumer should trust it.

**Verified against:** v13.23 through v18.6 — the brace loop, the quoting test
and the `{}` early return are byte-identical across all six; only
`array_isspace` was renamed to `scanner_isspace` (v18), which does not change
the character set. All four output shapes observed live on the local
PostgreSQL 16 instance.

**Relied on by:** `decisions.md`, "D35" — it is why
`pgdt_model`'s census (`CensusFold`) can read a value's dimensionality off the
raw, still-COPY-escaped field with no array parser at all, and why `{}`
constrains neither bound. The fourth is why `decode_array` and `walk_array`
refuse a brace run past `MAXDIM` rather than read it.

**Re-verify:**

```sh
grep -n "for (i = j; i < ndim - 1; i++)" -A1 src/backend/utils/adt/arrayfuncs.c
grep -n "ch == '{' || ch == '}' || ch == typdelim" -A1 src/backend/utils/adt/arrayfuncs.c
grep -n 'retval = pstrdup("{}")' -B2 src/backend/utils/adt/arrayfuncs.c
grep -rn '#define MAXDIM' src/include/utils/array.h src/include/c.h
psql -X -q <<'SQL'
copy (select '{{1,2},{3,4}}'::int[], '{"c{d}"}'::text[],
             '{}'::int[], '[0:1]={7,8}'::int[]) to stdout;
SQL
```

The four values must come back as `{{1,2},{3,4}}` (run 2), `{"c{d}"}` (run 1 —
the brace inside the element is quoted, not structural), `{}` and
`[0:1]={7,8}` (run 1, after the prefix).

---

## I26 — An array of a domain over an array is legal, and its literal is one brace deep

**Claim.** PostgreSQL accepts `CREATE DOMAIN d AS T[]` followed by a column of
type `d[]`, and `pg_dump` writes that column's declared type as `d[]` with the
domain declared separately as `CREATE DOMAIN d AS T[]`. The **value** of such a
column is a one-dimensional `array_out` literal whose elements are themselves
array literals, force-quoted and backslash-escaped one layer — `{"{1,2}","{3}"}`
— **not** a two-dimensional literal.

So its *leading brace run is 1* while the type it declares is two array levels
deep. Literal depth and type depth are independent here, and this is the one
DDL shape giving an array an array-typed element in a dump `pg_dump` actually
wrote. (`integer[][]` does not: PostgreSQL collapses it to `integer[]` in the catalog and `pg_dump`
writes `integer[]`, per I21.)

**Proof.** Observed live on PostgreSQL 16 (`pg_dump` 16.x), end to end:

```
CREATE DOMAIN public.intarr AS integer[];
CREATE TABLE public.t_nested_array (id integer, x public.intarr[]);

COPY public.t_nested_array (id, x) FROM stdin;
1	{"{1,2}","{3}"}
\.
```

The one-brace-deep shape is not an accident of this example: it follows from
I25, whose force-quote test quotes any element whose text contains `{`, so an
element that is itself an array literal is always quoted and can never extend
the outer run.

**Scope limit.** The chain may be longer (a domain over a domain over an
array), and the same shape arises for an array whose element type is a
composite *containing* an array — but there the outer literal is a record, not
an array, so it reaches a different code path. This entry is about the
array-of-array-typed-element case specifically.

**Verified against:** PostgreSQL 13.23, 14.25, 15.20, 16.16, 17.12 and 18.7,
with real `pg_dump` output — `fixtures/*/types/default.sql`'s
`public.t_nested_array.v_nested_array`, byte-identical on all six. The
`array_out` half is I25, verified v13.23–v18.6 from source.

**Relied on by:** `decisions.md`, "Type resolution and decoders" — the shape
cannot be typed as nested `List`s, since one `NestedPlan::Array` chain would
have to mean two different depths; the column resolves to `Utf8View` with
`ColumnResolution::NestedArrayElement`, which lets
`resolve::retype_from_census` assume every array plan it sees is
`Array(non-array)`.

**Re-verify:**

```sh
psql -X -q -d scratch <<'SQL'
CREATE DOMAIN intarr AS int[];
CREATE TABLE t_nested_array (id int, x intarr[]);
INSERT INTO t_nested_array VALUES (1, ARRAY['{1,2}'::intarr,'{3}'::intarr]);
SQL
pg_dump -d scratch | grep -A2 -e 'CREATE DOMAIN' -e '^COPY public.t_nested_array'
```

Equivalently, on all six routine majors at once: `cd scripts && uv run
generate_fixtures.py --schema types`, then diff `public.t_nested_array`'s
`COPY` block, which carries this exact value in every one.

---

## I27 — A label-less enum is written `AS ENUM (\n);`, the same body `--binary-upgrade` writes for *every* enum

**Claim.** `CREATE TYPE x AS ENUM ()` is legal SQL, and a plain `pg_dump`
writes it as `CREATE TYPE x AS ENUM (\n);` — an empty body, byte-identical to
the body I6 says `--binary-upgrade` writes for an enum that *does* have
labels. So an empty body means "this enum has no labels" only in a dump that
is not `--binary-upgrade`; in one that is, the labels follow as `ALTER TYPE
... ADD VALUE` and the empty body means nothing at all.

**Proof.** `dumpEnumType()` in `pg_dump.c` opens the body unconditionally and
gates the label loop on `if (!dopt->binary_upgrade)`; a type with no labels
contributes no loop iterations, which is the same output the gate produces.
There is no marker distinguishing the two cases in the `CREATE TYPE` statement
itself — only the presence or absence of the `ALTER TYPE` lines that follow,
and the `-- For binary upgrade` comments around them.

**Scope limit.** About the enum body only. Everything about where the labels
go under `--binary-upgrade` is I6.

**Verified against:** PostgreSQL 13.23, 14.25, 15.20, 16.16, 17.12 and 18.7,
with real `pg_dump` output — `scripts/fixture_schema_types.sql`'s
`public.empty_enum` in `fixtures/*/types/default.sql` *and*
`fixtures/*/types/binary-upgrade.sql`, beside `public.mood` in the same files,
which is the pair that makes the ambiguity visible.

**Relied on by:** `decisions.md` ("Type resolution and decoders", enums) — an enum whose
label set is empty resolves to `ColumnResolution::EmptyEnum` rather than a
`Dictionary`, which is sound only because the label folding I6 describes runs
first.

**Re-verify:**

```sh
psql -X -q -d scratch -c 'CREATE TYPE empty_enum AS ENUM ()' \
  -c "CREATE TYPE mood AS ENUM ('sad','ok')"
pg_dump -d scratch                    | grep -A3 'AS ENUM'
pg_dump -d scratch --binary-upgrade   | grep -A3 'AS ENUM'
```

---

## I28 — PostgreSQL accepts six spellings for an array-typed column, and all six are the same type

**Claim.** A column, composite field, or domain base type may be declared as an
array in six ways, and every one produces the identical `pg_type` entry —
`integer[]`, `integer[3]`, `integer[][]`, `integer[3][4]`, `integer ARRAY`, and
`integer ARRAY[4]` all yield `_int4`. Neither the dimension count nor the
bounds survive into the type; `attndims` records what was written and is
discarded by `format_type`, so `pg_dump` writes all six back as `integer[]`
(I21).

The spelling constrains nothing about the values: a column declared
`integer[3]` may hold a four-element array, and one declared `integer[]` may
hold `{{1,2},{3,4}}`. Only the census over actual values says what a column's
shape is.

**Proof.** `src/backend/parser/gram.y`, the `Typename` production:

```
Typename:	SimpleTypename opt_array_bounds
		|	SETOF SimpleTypename opt_array_bounds
		|	SimpleTypename ARRAY '[' Iconst ']'
		|	SETOF SimpleTypename ARRAY '[' Iconst ']'
		|	SimpleTypename ARRAY
		|	SETOF SimpleTypename ARRAY

opt_array_bounds:
			opt_array_bounds '[' ']'
		|	opt_array_bounds '[' Iconst ']'
		|	/*EMPTY*/
```

`opt_array_bounds` is left-recursive, so any number of `[]`/`[n]` pairs is
accepted; every alternative sets only `arrayBounds`, which `transformTypeName`
turns into "one array type over the element", discarding the count. The
`ARRAY`/`ARRAY[n]` alternatives are the SQL-standard spelling and are
documented for user use (`doc/src/sgml/array.sgml`, "the keyword `ARRAY`, can
be used for one-dimensional arrays").

Observed live on PostgreSQL 16.15:

```
 attname | format_type | attndims
---------+-------------+----------
 a       | integer[]   |        1     -- int[]
 b       | integer[]   |        1     -- int[3]
 c       | integer[]   |        2     -- int[][]
 d       | integer[]   |        2     -- int[3][4]
 e       | integer[]   |        1     -- int ARRAY
 f       | integer[]   |        1     -- int ARRAY[4]
```

Two details a normalizer needs. The bracket run is unbounded in the DDL even
though `MAXDIM` is 6: `int[][][][][][][][][]` is accepted and yields
`integer[]` with `attndims` 9, so a declaration's bracket count needs no cap
and carries no meaning. And `ARRAY` is a keyword, so it is case-insensitive —
`INTEGER ARRAY` and `Integer Array[4]` are the same declaration. Both observed
on 16.15 alongside the table above.

**Scope limit.** This is about the *input* grammar, so it bears only on SQL
`pg_dump` did not write — a hand-written or hand-edited file, or another
producer's output (`roadmap.md`, "The input contract is valid PostgreSQL").
`pg_dump`'s own output only ever contains the first spelling, which is I21.

**Verified against:** the grammar productions are identical in v13.23, v16.15
and v18.6; the six-column observation is v16.15, live. The collapse is also in
the repo's checked-in bytes on all six routine majors:
`fixtures/*/types/default.sql`'s `public.t_array_spelling` is declared
`integer[3]`, `integer[3][4]`, `integer ARRAY` and `integer ARRAY[4]` and dumps
as four `integer[]` columns. The rejections above — `integer ARRAY[4][5]`,
`integer ARRAY[]`, `integer[] ARRAY`, `integer ARRAY ARRAY`, `integer[abc]`,
`integer[-1]`, `integerARRAY`, a bare `ARRAY` — are v16.15, live, and are what
`a_declaration_postgresql_would_reject_is_not_read_as_an_array` pins.

**Relied on by:** `decisions.md` ("Type resolution and decoders") — it is why resolution
normalizes an array declaration to its element type plus one level rather than
reading the spelling literally, and why no spelling is allowed to imply a
nested array. `pgtype.rs`'s
`every_array_declaration_spelling_is_one_array_of_the_element_type` is the
unit-test stand-in for the fixture five of the six spellings can never have
(`roadmap.md`, "Where a fixture is impossible").

**Re-verify:**

```sh
grep -n 'opt_array_bounds:' -A 8 src/backend/parser/gram.y
grep -n 'SimpleTypename ARRAY$' -A 4 src/backend/parser/gram.y
psql -X -q <<'SQL'
create temp table i28 (a int[], b int[3], c int[][], d int[3][4], e int ARRAY, f int ARRAY[4]);
select attname, format_type(atttypid, atttypmod), attndims from pg_attribute
  where attrelid = 'i28'::regclass and attnum > 0 order by attnum;
SQL
```

All six rows must print `integer[]`, with `attndims` varying — the record of
the declaration, which nothing downstream reads.

The rejections, each of which must be a syntax error (`integerARRAY` an
unknown type):

```sh
for d in 'int ARRAY[4][5]' 'int ARRAY[]' 'int[] ARRAY' 'int ARRAY ARRAY' \
         'int[abc]' 'int[-1]' 'integerARRAY' 'ARRAY'; do
  psql -X -q -c "create temp table chk (a $d);"
done
```

And on all six routine majors at once: `cd scripts && uv run
generate_fixtures.py --schema types`, then check `public.t_array_spelling`'s
`CREATE TABLE` — all four columns must read `integer[]`.

## I29 — A type name needing quotes is legal, and `pg_dump` writes it back quoted

**Claim.** A type or domain name may contain any character, including the
array-declaration metacharacters — `[`, `]`, a space, and the `ARRAY` keyword.
Such a name must be double-quoted wherever it is written, and `pg_dump` quotes
it on the way out (`fmtId()`), in the `CREATE TYPE`/`CREATE DOMAIN` statement
and in every column declaration that uses it. An array *of* such a type is the
quoted name followed by an unquoted `[]`.

The quotes are what keep the array-bounds production unambiguous:
`s."x ARRAY"` is a scalar column of a
domain, and `s."x ARRAY"[]` is an array of it; the two are told apart only by
whether the trailing `ARRAY`/`[]` falls inside the quotes. A normalizer that
strips a trailing bound or keyword without checking for a closing quote first
would read the former as an array of `s."x`.

**Proof.** Observed live on PostgreSQL 16.15. All four `CREATE`s are accepted,
and this is `pg_dump 16.14`'s own output for the table that uses them:

```sql
CREATE DOMAIN s."d[3]" AS integer;
CREATE DOMAIN s."my type" AS integer;
CREATE TYPE s."weird[]" AS ENUM ('a', 'b');
CREATE DOMAIN s."x ARRAY" AS integer;

CREATE TABLE s.t (
    a s."weird[]",
    b s."my type",
    c s."x ARRAY",
    d s."d[3]",
    e s."weird[]"[],
    f s."my type"[],
    g s."x ARRAY"[]
);
```

**Scope limit.** Nothing here is reachable from a dump of a database whose type
names are all ordinary identifiers, which is the koji sample and every fixture
but one flag set: under `--quote-all-identifiers` `fmtId()` quotes every name,
so `fixtures/<13–18>/types/quote-all-identifiers.sql` writes the quoted name
and its unquoted `[]` (`"public"."mood"[]`) for ordinary names.
It bears on the input contract (`roadmap.md`, "The input contract is valid
PostgreSQL"), and on the one spelling a type's name is compared in
(`decisions.md`, "D36").

**Verified against:** v16.15, live, `pg_dump 16.14`. Not re-checked on other
majors: `fmtId()` and the quoting rule are not version-varying, and the
`Typename` grammar this interacts with is identical across v13-v18 (I28).

**Relied on by:** `declared.rs`'s `array_element` — its bound- and
keyword-stripping helpers bail on a trailing `"`. `ddl/`'s statement
grammar — `extract_type_words`, `matching_paren`, `split_top_level_commas` —
steps over a quoted name whole, and `parse_type_name` keeps a definition's
name in the spelling `declared.rs`'s `find_type` compares a declaration in, so
the quoted declaration finds its definition.

**Re-verify:**

```sh
psql -X -q -c 'CREATE SCHEMA s' \
  -c 'CREATE DOMAIN s."x ARRAY" AS integer' \
  -c 'CREATE TABLE s.t (c s."x ARRAY", g s."x ARRAY"[])'
pg_dump --schema=s | grep -A 3 'CREATE TABLE s.t'
```

The two columns must print as `c s."x ARRAY",` and `g s."x ARRAY"[]` — the
keyword inside the quotes, the array marker outside.

---

## I30 — `pg_dumpall` writes `template1` first, then every database in `datname` order

**Claim.** The order of the `\connect`-delimited segments in `pg_dumpall`
output is fully determined by database *name*: `template1` first, then the
remaining connectable databases sorted by `datname`. It is not creation order,
OID order, or anything a fixture would have to observe empirically.

**Proof.** `dumpDatabases()` in `pg_dumpall.c` drives the loop from one query:

```sql
SELECT datname FROM pg_database d
WHERE datallowconn AND datconnlimit != -2
ORDER BY (datname <> 'template1'), datname
```

The `ORDER BY` is the whole guarantee — the boolean sorts `false` (i.e.
`template1`) first, then `datname` breaks the rest. The comment above it says
why `template1` leads: the restore script must not be connected to a database
it is about to drop.

**Scope limit.** `datallowconn AND datconnlimit != -2` excludes non-connectable
databases and (v15+) template-marked ones, so a database can be absent
entirely; that is orthogonal to the ordering of those present. Says nothing
about `pg_dump --create`, which emits one database and no ordering question.

**Verified against:** v13.23, v18.6, master — the query is byte-identical in
all three; and observed in output on all six routine majors, where
`pgdt_tenant` lands between `pgdt_fixture` and `postgres` in every
`edge_cases/dumpall.sql`.
**Relied on by:** `scripts/generate_fixtures.py`'s `TENANT_DB_NAME`. The
`edge_cases/dumpall` fixture's database sequence is chosen by naming, not
observed: a second
data-carrying database named `pgdt_tenant` lands between `pgdt_fixture` and
`postgres`, which is what makes "cancel inside the *second* database's data" a
deterministic file offset for the recurring-metadata-boundary test
(`crates/pgdt-query/tests/map_file.rs`,
`an_interrupt_inside_a_later_database_types_the_segments_it_finished`). If the ordering
changed, that test, which finds the database by name, would cross one data-carrying
segment's boundary, not two, and still pass.
**Re-verify:**
```sh
grep -n "datname <> 'template1'" -B 6 src/bin/pg_dump/pg_dumpall.c
```

## I31 — `--disable-triggers` writes statements between a data entry's TOC comment and its data

**Claim.** With `--disable-triggers`, `pg_dump` emits `ALTER TABLE <table>
DISABLE TRIGGER ALL;` **after** each `TABLE DATA` entry's `-- Data for Name:`
comment block and **before** the `COPY` header or first `INSERT INTO` line,
plus a `SET SESSION AUTHORIZATION DEFAULT;` ahead of the first such entry. The
comment block is therefore not adjacent to the data it heads — the one
adjacency `map::Builder::on_copy_start` and `Mode::Comment`'s `INSERT`-run arm
both depend on.

**Proof.** `restore_toc_entry()` in `pg_backup_archiver.c` calls
`_printTocEntry(AH, te, true)` — which writes the comment block — and only then
`_disableTriggersIfNecessary(AH, te)`, which writes
`_becomeUser(AH, ropt->superuser)`'s `SET SESSION AUTHORIZATION` line followed
by `ahprintf(AH, "ALTER TABLE %s DISABLE TRIGGER ALL;\n\n", …)`. The matching
`ENABLE TRIGGER ALL;` is written after the data by `_enableTriggersIfNecessary`.

**Scope limit.** Opt-in and gated on a data-only restore: the guard is
`if (!ropt->dataOnly || !ropt->disable_triggers) return;` on v13–v17 and
`if (ropt->dumpSchema || !ropt->disable_triggers) return;` on v18/master, so
`--disable-triggers` alone emits nothing — `--data-only` or `--section=data`
must accompany it. Says nothing about any other flag: no other `pg_dump` option
is known to interpose a statement at this position.

**Verified against:** source in all of v13.23, v14.24, v15.19, v16.15, v17.11,
v18.6 and master (identical call order); output observed against 16.15, both
`--data-only --disable-triggers` and `--section=data --disable-triggers`, in
`COPY` and `--inserts` form.
**Relied on by:** `decisions.md` ("D31") — why
`looks_like_toc_name_line` refuses `"Data for "`; and the whole of deficiency
`KD1`.
**Re-verify:**
```sh
grep -n "_printTocEntry(AH, te, true)" -A 25 src/bin/pg_dump/pg_backup_archiver.c
pg_dump -d <db> --data-only --disable-triggers | grep -B 6 'DISABLE TRIGGER ALL'
```

## I32 — A plain dump records no database collation unless `--create`

**Claim.** A `pg_dump` plain-format file carries **no statement of the
database's collation** — no `LC_COLLATE`, no `LOCALE`, no `ICU_LOCALE` — unless
it was taken with `--create` (or `-C`). The preamble states
`client_encoding`, `standard_conforming_strings` and `search_path`, and stops
there. A per-column `COLLATE` clause appears in `CREATE TABLE` only where the
column's collation differs from **its type's** default — not the database's —
so it never supplies the database default either. It does, however, say more
than nothing: a column whose type's default collation is `default` (`text`,
`varchar`, `char`) and that carries no clause is on the database default and
therefore unknown, while a clause that *is* present states the collation
outright, and a `name` column with no clause is on `C`, because `name`'s
`typcollation` is `C` rather than `default`.

**Proof.** `dumpDatabase` is the only emitter of `LC_COLLATE`/`LOCALE`/
`ICU_LOCALE`, and `pg_dump.c`'s `main` calls it under exactly one condition:

```c
/* The database items are always next, unless we don't want them at all */
if (dopt.outputCreateDB)
    dumpDatabase(fout);
```

In a plain dump `outputCreateDB` is set by `--create` alone; `main` sets it for
every other format. Verified in the v13.23, v14.24,
v15.19, v16.15, v17.11, v18.6 and master worktrees — the gating line is
identical in all of them.

The per-column half is `dumpTableSchema`'s own attribute query, whose comment
states the rule verbatim: *"Since we only want to dump COLLATE clauses for
attributes whose collation is different from their type's default, we use a
CASE here to suppress uninteresting attcollations cheaply."* Observed against
`postgres:16` (16.15, glibc 2.41): `pg_type.typcollation` is `default` for
`text` and `C` for `name`, and `'A' < 'a'` answers false for `text`, `varchar`
and `char(n)` while answering true for `name`.

**Scope limit.** A `--create` dump *does* carry it, and so does `pg_dumpall`,
whose per-database `CREATE DATABASE` statements come from the same function, for
each database but `postgres` and `template1`, which it creates only under
`--clean`. So
this is a statement about the ordinary single-database plain dump, which is the
input pgdt is built around, not about every file `pg_dump` can write.

**Consequence.** A text ordering comparison on a `default`-collation column
with no `COLLATE` clause cannot be made to agree with the server from the dump
alone: PostgreSQL orders `text` by collation, and under any non-`C` collation
the answer differs from a bytewise comparison (`'a' < 'B'` is true in
`en_US.UTF-8`, false bytewise). pgdt therefore compares bytewise and
**registers the divergence** rather than claiming agreement — see
[`decisions.md`](decisions.md)'s "Predicates", which holds the ordering
register. The comparison oracle asks each text pair under `COLLATE "C"` and
under the database's own collation, so `fixtures/<version>/oracle/comparisons.tsv`
shows bytewise agreeing under the first and diverging under the second.

Where the file *does* state the collation, the register says so instead: an
explicit `COLLATE "C"`/`"POSIX"`, a bare `name` column, and a bare `text` one of
a database whose `CREATE DATABASE` orders by either (I114), agree with the server
exactly and on every server. What is unknown is only the database default, only
for columns whose type defers to it, and only where no `CREATE DATABASE` states
it.

The database default alone would not settle the order either. PostgreSQL
applies whatever the platform's libc provides for a locale name and promises no
more: `en_US.utf8` is `strcmp` on musl and glibc's collation on glibc, so
`'A' < 'a'` answers `t` on the one and `f` on the other. The server tracks that
in `pg_collation.collversion` — `2.41` for a libc-provider collation, the libc
version verbatim — and no dump carries it.

**Relied on by.** The comparison register's `UnknownCollation` verdict — the
one it reaches for a `default`-collation column with no clause, in a dump
holding no `CREATE DATABASE` for its database. That statement's grammar is I114;
the clause's own, at every site it appears, is I37.

**Re-verify.**

```sh
grep -n 'outputCreateDB' "$POSTGRES_<N>_SOURCE_DIR"/src/bin/pg_dump/pg_dump.c
pg_dump --no-owner mydb | grep -ci 'lc_collate\|locale'   # expect 0
pg_dump --create --no-owner mydb | grep -ci 'locale'      # expect > 0
grep -n -B4 'suppress uninteresting attcollations' \
  "$POSTGRES_<N>_SOURCE_DIR"/src/bin/pg_dump/pg_dump.c
psql -c "select typname, typcollation from pg_type where typname in ('text','name')"
```

---

## I33 — The scalar comparison operators the ordering register claims agreement with are byte- or value-order, and NaN is the largest float

**Claim.** For the types the ordering register marks *Agrees*, PostgreSQL's
own `<`/`<=`/`>`/`>=` are exactly the order pgdt computes over the decoded
value:

- **`float4`/`float8`** — `NaN` sorts **above** every other value, infinity
  included, and `NaN = NaN` is true. This is not IEEE and not Rust's
  `partial_cmp`, which answers `None` for either.
- **`uuid`** — `memcmp` over the 16 bytes, with no field-wise or
  version-aware reordering.
- **`bytea`** — `memcmp` over the shorter length, then the shorter value
  first: `[u8]`'s own lexicographic order.
- **`boolean`** — C's `>` on the two values, so `false < true`.
- **`numeric`** — compared by value and never by display scale, so `1.5` and
  `1.50` are one value written two ways. For two values already carried to one
  scale that is the order of their unscaled integers; for a column that keeps
  its own scale per value it is the order of sign, then magnitude, then
  fraction, over the digits `numeric_out` wrote.
- **enum** — ordered by `pg_enum.enumsortorder`, which `CREATE TYPE … AS
  ENUM` and an appending `ADD VALUE` assign in **declaration order**, and an
  `ADD VALUE … BEFORE` or `AFTER` between the neighbour it names and that
  neighbour's own neighbour on that side — never by the label text.

**Proof.** `src/include/utils/float.h`:

```c
float8_gt(const float8 val1, const float8 val2)
{
	return !isnan(val2) && (isnan(val1) || val1 > val2);
}
```

`float8_cmp_internal` is `float8_gt`/`float8_lt` and nothing else.
`uuid_internal_cmp` (`src/backend/utils/adt/uuid.c`) is a bare
`memcmp(arg1->data, arg2->data, UUID_LEN)`. `byteacmp`
(`src/backend/utils/adt/varlena.c`) is `memcmp` over `Min(len1, len2)` then a
length tiebreak. `boolgt` (`src/backend/utils/adt/bool.c`) is `arg1 > arg2`.
`enum_cmp_internal` (`src/backend/utils/adt/enum.c`) compares OIDs on the fast
path and `enumsortorder` otherwise, and `pg_enum.c` fills `enumsortorder` with
`elemno + 1` in declaration order. `AddEnumLabel` gives an appended label the
largest order plus one, and one with a `neighbor` the neighbour's order minus or
plus one at either end and otherwise the midpoint of the two, renumbering the
type first where they are adjacent, after an `"%s" is not an existing enum
label` error for a neighbour the type lacks.

`numeric`'s scale-independence is `cmp_numerics`' non-special branch, which
delegates to `cmp_var_common` — a comparison of sign, then weight, then
digits, with no reference to `dscale` at all. `numeric_out` is the other half:
it returns the three special spellings and otherwise `get_str_from_var`, which
writes an optional `-`, the integer digits and `dscale` fraction digits, in
plain notation with no exponent — so the text in a dump is exactly the digit
string that comparison reads.

**Scope limit.** *Agreement of the operator*, not of the value: a type whose
decoder loses information diverges regardless, which is why `text` (I32,
collation) is registered as divergent rather than covered here. A bare
`numeric` **is** covered — it is held as text and compared as an
arbitrary-precision decimal over that text, which loses nothing. Says nothing
about the nested types, whose comparison is their positions' ([`decisions.md`](decisions.md), "D59").

**Verified against.** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 and
master — all seven carry the `float8_gt` and `uuid_internal_cmp` bodies quoted
above verbatim, and in all seven `cmp_numerics`' non-special branch is the one
`cmp_var_common` call quoted above and `numeric_out` ends in
`get_str_from_var`, and `AddEnumLabel`'s `neighbor` and `newelemorder` lines are
identical. v13's `numeric_out` handles `NaN` alone; v14+ handle the
infinities as well (I34).

**Relied on by.** The comparison register's *Agrees* and enum rows —
[`decisions.md`](decisions.md), "D55";
`compare/walk.rs`'s `comparison_for` and `key/order.rs`'s `pg_float_cmp`;
`pgdt-dump`'s `ddl/metadata.rs`, `fold_alter_type_add_value`, placing a label
beside its neighbour.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n -A3 'float8_gt(const float8' src/include/utils/float.h
grep -n 'memcmp(arg1->data, arg2->data, UUID_LEN)' src/backend/utils/adt/uuid.c
awk '/^byteacmp/,/^}/' src/backend/utils/adt/varlena.c
grep -n 'Anum_pg_enum_enumsortorder' src/backend/catalog/pg_enum.c
awk '/^AddEnumLabel\(/,/^}$/' src/backend/catalog/pg_enum.c | grep -n 'neighbor\|newelemorder'
grep -n -A8 'cmp_var_common(NUMERIC_DIGITS' src/backend/utils/adt/numeric.c
awk '/^numeric_out\(PG_FUNCTION_ARGS\)/,/^}/' src/backend/utils/adt/numeric.c
```

---

## I34 — `date`/`timestamp`/`interval` infinities and `numeric` `NaN` are ordered values with one fixed spelling, and a typmod'd `numeric` cannot hold an infinity

**Claim.** Four properties, each about a value a healthy database can hold and
`pg_dump` therefore writes:

- **`date`, `timestamp` and `timestamptz` have `infinity` and `-infinity`**,
  written in exactly those two spellings, lower case and unsigned-positive.
  Each type's own `<`/`>` places `-infinity` below and `infinity` above every
  finite value of that type, and each equals itself.
- **`interval` has the same two on v17+**, in the same two spellings and with
  the same order. It is the one of the four whose ordering is not an integer
  comparison over a reserved range: `interval_cmp_value` collapses an
  `Interval` to a 128-bit span (I40), and an infinite one has every field at
  its own extreme, so the extreme span falls out of the arithmetic rather than
  being special-cased.
- **`numeric` has `NaN`**, written `NaN`, which orders **above** every non-NaN
  value — `Infinity` included — and equals itself.
- **A `numeric(p,s)` column can hold `NaN` but never `±Infinity`.** The typmod
  does not apply to a `NaN`; an infinity is rejected by *any* typmod
  restriction. Since a `numeric` without a typmod is the only other kind, no
  column that resolves to a `Decimal128`/`Decimal256` can hold an infinity.
- **`numeric` has `±Infinity` on v14+.** v13 has neither the values nor the
  rejection, so the previous property is vacuous there. `interval`'s two exist
  on v17+; v13–v16 reject the literal outright, which the oracle records as
  `E22007` and the cross-major differ reads as additive (I35).

**Proof.** The spellings are `src/include/utils/datetime.h`:

```c
#define EARLY			"-infinity"
#define LATE			"infinity"
```

which `EncodeSpecialDate`/`EncodeSpecialTimestamp` — and, from v17,
`EncodeSpecialInterval` — are the only writers of, and
`src/backend/utils/adt/numeric.c`'s `numeric_out`, which returns a literal
`"Infinity"` / `"-Infinity"` / `"NaN"` before it formats anything. The two
families capitalize differently, and each type answers only to its own
spelling.

The order is the representation. `src/include/utils/date.h` says *"Infinity and
minus infinity must be the max and min values of DateADT"* and defines
`DATEVAL_NOBEGIN`/`DATEVAL_NOEND` as `PG_INT32_MIN`/`PG_INT32_MAX`;
`src/include/datatype/timestamp.h` defines `DT_NOBEGIN`/`DT_NOEND` as
`PG_INT64_MIN`/`PG_INT64_MAX`. `date_lt` is `dateVal1 < dateVal2` and
`timestamp_cmp_internal` is `(dt1 < dt2) ? -1 : ((dt1 > dt2) ? 1 : 0)` — plain
integer comparisons over a range whose two ends are reserved.

`numeric`'s is explicit rather than representational, in `cmp_numerics`:

```c
	/*
	 * We consider all NANs to be equal and larger than any non-NAN (including
	 * Infinity).  This is somewhat arbitrary; the important thing is to have
	 * a consistent sort order.
	 */
```

and the typmod rule is `apply_typmod_special`, whose comment says *"NaN is
allowed regardless of the typmod … Inf is rejected if we have any typmod
restriction"*, ending in `errdetail("A field with precision %d, scale %d cannot
hold an infinite value.")`.

**Scope limit.** Says nothing about `real`/`double precision`, whose three
special values are IEEE's and are covered by I33. Says nothing about
*materializing* one: this is the order, and no Arrow type gains a
representation from it — `interval` included, built as Arrow's
`Interval(MonthDayNano)`, which has no encoding for its infinities, so they
fail at decode as `date`'s do.

**Verified against.** The spellings, `DATEVAL_*`, `DT_*` and the `cmp_numerics`
comment are byte-identical in v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 and
master. `apply_typmod_special` exists in v14 onward only, and
`INTERVAL_NOBEGIN`/`INTERVAL_NOEND` in v17 onward only.
`fixtures/<13–18>/oracle/comparisons.tsv` is the behavioural record for
`interval`: every cell naming an infinity is `E22007` at 13–16 and an ordinary
answer at 17–18. Live against the koji replica (PostgreSQL 16.15): every one of
`'infinity'::date > '2020-01-01'`, `'2020-01-01'::date > '-infinity'`,
`'infinity'::timestamp > '2020-01-01'`, `'NaN'::numeric > 5`,
`'NaN'::numeric = 'NaN'`, `'NaN'::numeric > 'Infinity'::numeric` and
`'Infinity'::numeric > 5` answers `t`; `'NaN'::numeric(5,2)` yields `NaN`;
`'Infinity'::numeric(5,2)` raises *numeric field overflow*.

**Relied on by.** `key/order.rs`'s `special_order_key` and `OrderKey`'s three
non-finite variants — [`decisions.md`](decisions.md), "D55", whose `Date32`, `Timestamp`, `Decimal` and
`interval` register rows are *Agrees* only because of this.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'define EARLY\|define LATE' src/include/utils/datetime.h
grep -n 'define DATEVAL_NOBEGIN\|define DATEVAL_NOEND' src/include/utils/date.h
grep -n 'define DT_NOBEGIN\|define DT_NOEND' src/include/datatype/timestamp.h
grep -n 'define INTERVAL_NOBEGIN\|define INTERVAL_NOEND' src/include/datatype/timestamp.h
awk '/^EncodeSpecialInterval/,/^}/' src/backend/utils/adt/timestamp.c
awk '/^timestamp_cmp_internal/,/^}/' src/backend/utils/adt/timestamp.c
grep -n -A8 '^cmp_numerics' src/backend/utils/adt/numeric.c
grep -n -A15 '^apply_typmod_special' src/backend/utils/adt/numeric.c
```

---

## I35 — No two supported majors disagree about a typed comparison both accept, but where a named narrowing does

**Claim.** Across PostgreSQL 13–18, for every case in the comparison oracle's
table, two adjacent majors that both *accept* an input agree about it: the same
six operators answer the same way, and an accepted literal canonicalizes to the
same `*_out` text. Every difference between two adjacent majors is **additive**
— the older one rejected an input the newer one accepts — but a cell asking a
literal `oracle_differences.py`'s `EXEMPT` names, each beside the invariant
recording a major's narrowing (I62, I66, I74, I79, I82, I83, I84), where the
manual's "Where PostgreSQL majors differ" says which reading is taken.

So version-varying semantics are implemented as the *newest* semantics
unconditionally, with no branch on the version the dump header records: an
older server cannot have produced a value it does not accept.

**Scope limit.** It is a property of the **cases the oracle asks**, not of
PostgreSQL in general: a type or operator no case constructs is not covered,
and adding a case is the only answer available (`comparison_oracle.py`'s
`TYPE_CASES`). It says nothing about a *minor* release, which the tree pins to
one per major. And the text answers are **glibc's** — the Debian (`-trixie`)
fixture containers, `datcollate` `en_US.utf8`, `collversion` 2.41 — so it does
not speak for a musl deployment, which orders the same locale bytewise
([`decisions.md`](decisions.md), "D71"). Each exempt narrowing is an exception
[`roadmap.md`](roadmap.md)'s "A literal is guaranteed in `*_out`'s form and
never read past `*_in`'s" takes to the newest's semantics.

**Proof.** Observed: `fixtures/<13…18>/oracle/` holds each major's answers as
the server itself gave them, and `fixtures/oracle-differences.tsv` every cell
that differs between adjacent majors, each additive or exempt, and each
answering to a row of the manual's table, every row asked
(`oracle_differences.py`'s `MANUAL_ROWS`).

**Verified against.** 13.23, 14.25, 15.20, 16.16, 17.12, 18.7 — the versions
`meta.tsv` records per major.

**Relied on by.** [`decisions.md`](decisions.md), "D71", and every comparison there that implements one semantics for all
majors — "D55" for `interval`'s and `numeric`'s
infinities, "D45" for the four `*_in` transcriptions, and
`value/nested/key.rs` for the multirange types.

**Re-verify.**

```sh
cd scripts && uv run oracle_differences.py
```

A non-additive difference no exemption names is the failure, and it is
reported by case with both answers. Re-taking the oracles themselves is
`uv run generate_fixtures.py --skip-dumps`.

---

## I36 — The version header's version string is the build's full version string, which a packager may extend

**Claim.** `-- Dumped from database version <s>` and `-- Dumped by pg_dump
version <s>` do not carry a bare `<major>.<minor>`. `<s>` is whatever the
build's version string is, and a distribution that configures
`--with-extra-version` appends a parenthetical to it — Debian's PGDG packages
write `16.15 (Debian 16.15-1.pgdg13+2)`. A reader must therefore take the rest
of the line verbatim and must not parse a number out of it.

**Proof.** `RestoreArchive()` in `pg_backup_archiver.c` prints
`AH->archiveRemoteVersion` and `AH->archiveDumpVersion`. The first is
`AH->public.remoteVersionStr` (`pg_backup_db.c`), which is the connected
server's `server_version` GUC; the second is `PG_VERSION`, assigned once in
`_allocAH()`. `configure` defines that as `PG_VERSION="$PACKAGE_VERSION$withval"`
when `--with-extra-version` is given and as `$PACKAGE_VERSION` when it is not
— so both strings carry the packager's suffix on a build that sets it, and
neither does on a vanilla build.

**Observed.** Every fixture in `fixtures/` is a Debian (`-trixie`) build and
carries the parenthetical on both lines. The koji sample — a plain-format
`pg_dump` of Fedora's Koji database, at `$PGDT_KOJI_DUMP`
([`../../CONTRIBUTING.md`](../../CONTRIBUTING.md), "Measurement locations") —
was observed in the copy taken 2026-07-23 by `pg_dump` 16.14, a build that
sets no extra version: `16.14` on both lines. Both shapes are in the tree.

**Scope limit.** It says nothing about the *content* of the suffix, which is a
packager's to choose, nor about the two lines agreeing with each other — a
dump taken by a client of a different build than the server writes two
different strings.

**Verified against.** 13.23, 14.25, 15.20, 16.16, 17.12, 18.7 (Debian PGDG),
and `pg_dump` 16.14 (the 2026-07-23 koji sample, no extra version).

**Relied on by.** pgdt-dump's `map::toc::version_header_field`, which keeps the rest
of the line whole but for its surrounding whitespace, and `DatabaseMetadata::{server_version, pg_dump_version}`,
which are reported and never compared or ordered.

**Re-verify.**

```sh
grep -n -A3 'archiveRemoteVersion' \
  "$POSTGRES_<N>_SOURCE_DIR"/src/bin/pg_dump/pg_backup_archiver.c
head -9 fixtures/16/types/default.sql | grep 'Dumped'
head -9 "$PGDT_KOJI_DUMP" | grep 'Dumped'
```

A koji sample other than the 2026-07-23 one prints the versions of whatever
build took it; the claim holds if neither line is a bare number the build did
not write.

---

## I37 — A `COLLATE` clause is written at three sites, in one form, and only where the collation differs from the type's own default

**Claim.** `pg_dump` writes `COLLATE <collation>` in exactly three places — a
`CREATE TABLE` column, a `CREATE DOMAIN` base type, and a composite `CREATE
TYPE`'s attribute — and in each it writes one only when that object's collation
differs from **its own type's** default (`pg_type.typcollation`). The reference
is always `fmtQualifiedDumpable`'s output: schema-qualified and quoted where
quoting is needed, so `pg_catalog."C"`, `pg_catalog."en_US.utf8"`,
`public.mycoll` — never a bare `C`.

Four consequences:

- **The clause is not adjacent to the type.** In a `CREATE TABLE` column it is
  appended *after* `DEFAULT`/`GENERATED` and after `NOT NULL`, so a parser that
  looks at the token following the type words finds nothing. In a `CREATE
  DOMAIN` and a composite attribute it does directly follow the type.
- **What can sit between the type and the clause is version-dependent.** On
  v13–v17 the column emission is
  `[GENERATED ALWAYS AS (expr) STORED | DEFAULT expr]` then `[NOT NULL]`. v18
  emits three further shapes in that window: a *named* not-null constraint,
  `CONSTRAINT <name> NOT NULL`; a following `NO INHERIT`; and a **virtual**
  generated column, `GENERATED ALWAYS AS (expr)` with no `STORED`.
- **Its absence is a fact about the type, not about the column.** The four
  collatable built-ins split two ways: `text`, `varchar` and `bpchar` have
  `typcollation = default`, so a bare column of one is on the database's
  collation, which a plain dump states only where it creates it (I114); `name` has `typcollation =
  C`, so a bare `name` column is bytewise on every server.
- **A domain's own clause is a type default in turn.** A column declared with a
  domain that itself says `COLLATE "C"` carries no clause of its own, and a
  column-level clause is written exactly to override the domain's.

**Proof.** Three emitters in `pg_dump.c`, each guarded by
`OidIsValid(...collation)` over a value the fetching query has already reduced
to zero where it matches the type's default:

- `dumpTableSchema`, whose attribute query carries the comment *"Since we only
  want to dump COLLATE clauses for attributes whose collation is different from
  their type's default, we use a CASE here to suppress uninteresting
  attcollations cheaply"*, and whose emission — `appendPQExpBuffer(q, " COLLATE
  %s", fmtQualifiedDumpable(coll))` — sits under the comment `/* Add collation
  if not default for the type */`, after the `DEFAULT`/`GENERATED` and
  `NOT NULL` appends. Those two appends are where v18 differs: its
  `print_default` branch has a third arm for `ATTRIBUTE_GENERATED_VIRTUAL`
  (`" GENERATED ALWAYS AS (%s)"`, no `STORED`), and its `print_notnull` branch
  writes `" CONSTRAINT %s NOT NULL"` when `notnull_constrs[j]` is non-empty
  and appends `" NO INHERIT"` when `notnull_noinh[j]`. v17's is a bare
  `appendPQExpBufferStr(q, " NOT NULL")` with no branch at all.
- `dumpDomain`: `/* Print collation only if different from base type's
  collation */`, emitted directly after `CREATE DOMAIN %s AS %s`.
- `dumpCompositeType`: `/* Add collation if not default for the column type */`,
  emitted directly after each attribute's `%s %s`.

`typcollation` is `pg_type.dat`: `name` carries `typcollation => 'C'`, while
`text`, `bpchar` and `varchar` carry `typcollation => 'default'`.

**Observed, in committed bytes.** `scripts/fixture_schema_types.sql`'s
`public.t_collate` reaches all three emission sites, and
`fixtures/<13–18>/types/default.sql` is what each of the six servers wrote:

```
CREATE COLLATION public.c_collation (provider = libc, locale = 'C');
CREATE TYPE public.collated_pair AS (
	plain text,
	c text COLLATE pg_catalog."C"
);
CREATE DOMAIN public.text_c AS text COLLATE pg_catalog."C";
CREATE TABLE public.t_collate (
    id integer NOT NULL,
    v_text_c text COLLATE pg_catalog."C",
    v_text_locale text COLLATE pg_catalog."en_US.utf8",
    v_text_ucs text COLLATE pg_catalog.ucs_basic,
    v_nd text COLLATE public.nd_collation,
    v_name name,
    v_domain_c public.text_c,
    v_pair public.collated_pair,
    v_text_def text DEFAULT 'x'::text COLLATE pg_catalog."C",
    v_user text COLLATE public.c_collation,
    v_src text,
    v_gen_nn text GENERATED ALWAYS AS (upper(COALESCE(v_src, ''::text))) STORED NOT NULL COLLATE pg_catalog."C"
);
```

Four things are visible there and nowhere else in the tree. The reference is
schema-qualified and quoted **only where quoting is needed** — `pg_catalog."C"`
against `pg_catalog.ucs_basic` — and `v_user` shows the same rule for a
collation outside `pg_catalog`, unquoted because `c_collation` needs no
quoting. Two bare columns are on their type's own
default rather than the database's, as `v_src` is: `name`'s is `C`, and `v_domain_c`'s is
the domain's own clause, which the `CREATE DOMAIN` carries instead. And the
composite's attribute clause sits directly after its type, as the domain's
does.

The displacement is in those bytes too, at all six majors. The fixture SQL
writes each clause directly after the type; `pg_dump` writes the two with a
constraint behind them at the end of the fragment. `v_text_def` shows one
displacer and `v_gen_nn` the whole v13-v17 stack — `GENERATED ALWAYS AS (expr)
STORED`, then `NOT NULL`, then the clause, with a nested call and a quoted
literal inside the expression. Both lines are byte-identical across 13.23
through 18.7.

**Scope limit.** There is a **fourth** `COLLATE %s` emission,
`createDummyViewAsClause`'s `NULL::<type> COLLATE <coll> AS <name>`, written
only for a view whose real definition is postponed by a circular dependency. It
is inside a `CREATE VIEW`, which is none of the statement shapes the
preamble grammar triggers on, so it never reaches a column definition — but a
count of `COLLATE %s` in `pg_dump.c` finds four, not three.

The three v18-only shapes are in the `types` schema's v18 sidecar,
`scripts/fixture_schema_types.18.sql`, so `fixtures/18/types/*.sql` alone
carry them, `t_v18_columns` writing each with its clause displaced behind it:
`text CONSTRAINT t_v18_named_present NOT NULL COLLATE pg_catalog."C"`,
`text NOT NULL NO INHERIT COLLATE pg_catalog."C"` and
`text GENERATED ALWAYS AS (upper(v_named)) COLLATE pg_catalog."C"`.

Beyond that, the entry says nothing about which collations *exist* on a server,
nor about what a named collation orders like: `pg_collation.collversion` is the
server's own notion of that, and no dump carries it (I32). `CREATE COLLATION`
itself `pg_dump` emits as an ordinary object — `fixtures/<13-18>/types/*.sql`
carry `public.c_collation`, and this entry says nothing about that statement's
own grammar.

**Verified against.** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 — all six
carry the same three comments and four `COLLATE %s` emissions, and in all six
the column emission follows the `GENERATED`/`DEFAULT`/`NOT NULL` appends. The
placement and every form above are observed in the committed fixtures at all
six, the three v18-only window shapes at 18.

**Relied on by.** `crate::ddl::column`'s `extract_collation` (the placement and the
form) and `ColumnDef::collation`/`TypeKind::Domain::collation`; its `generated`
(the stored and the virtual form), and `ColumnDef::generated`; the comparison
register's collatable arms in `crate::pgtype`, which read a clause's absence as
the type's default.

**Re-verify.**

```sh
grep -n -B2 'COLLATE %s' \
  "$POSTGRES_<N>_SOURCE_DIR"/src/bin/pg_dump/pg_dump.c
grep -n -B32 'Add collation if not default for the type' \
  "$POSTGRES_<N>_SOURCE_DIR"/src/bin/pg_dump/pg_dump.c
grep -n -A6 "typname => 'name'" \
  "$POSTGRES_<N>_SOURCE_DIR"/src/include/catalog/pg_type.dat
psql -c "select typname, typcollation::regtype from pg_type
         where typname in ('text','varchar','bpchar','name')"
grep -n -A13 'CREATE TABLE public.t_collate' fixtures/*/types/default.sql
```

The last of those re-verifies the placement from committed bytes at the six
majors we generate. For a newly released major, before any fixture for it
exists, the probe below answers the same question and needs nothing but the
image:

```sh
sudo docker run -d --name i37 --memory 512m -e POSTGRES_HOST_AUTH_METHOD=trust \
  docker.io/library/postgres:<N>-trixie
# pg_isready can answer from the image's transient init instance, so retry
# the first DDL-capable command rather than trusting it.
until sudo docker exec i37 createdb -U postgres probe; do sleep 1; done
sudo docker exec -i i37 psql -U postgres -d probe -v ON_ERROR_STOP=1 <<'SQL'
CREATE TABLE t (
    v_def  text COLLATE "C" DEFAULT 'x',
    v_nn   text COLLATE "C" NOT NULL,
    v_both character(10) COLLATE "C" DEFAULT 'x' NOT NULL,
    v_gen  text COLLATE "C" GENERATED ALWAYS AS (upper(v_nn)) STORED NOT NULL
);
SQL
sudo docker exec i37 pg_dump -U postgres probe | grep -A6 'CREATE TABLE public.t'
sudo docker rm -f i37
```

Every clause goes in directly after its type; each one that comes back at the
end of its fragment is the placement claim holding for that major, and whatever
sits between is the window this entry has to describe.

---

## I38 — `character(n)` values are written blank-padded, and PostgreSQL compares them with trailing blanks stripped

**Claim.** A `COPY` block writes every non-NULL value of a `character(n)`
column padded with spaces to exactly `n` characters, while PostgreSQL's
`bpchar` comparison operators first strip **all** trailing blanks from both
sides. So a bytewise comparison of the stored text against an unpadded literal
is not the server's answer, whatever the column's collation: a field whose
significant text equals the literal compares *greater* bytewise and *equal* on
the server.

**Proof.** `bpcharcmp` (and `bpchareq`, `bpcharlt`, …) in
`src/backend/utils/adt/varchar.c` call `bcTruelen` on both arguments before
`varstr_cmp`:

```c
len1 = bcTruelen(arg1);
len2 = bcTruelen(arg2);
cmp = varstr_cmp(VARDATA_ANY(arg1), len1, VARDATA_ANY(arg2), len2,
                 PG_GET_COLLATION());
```

`bcTruelen` is `bpchartruelen`, which walks back from the end while `s[i] ==
' '`. The padding itself is `bpchar_input`/`bpchar`'s `maxlen` branch, which
fills to the declared length. Trimming happens before the collation is consulted
at all, which is why a `COLLATE "C"` clause does not make the two agree.

**Observed.** `fixtures/16/types/default.sql`'s `public.t_text` writes
`v_char char(10)` as ten spaces for `''` and as `hi` followed by eight spaces
for `'hi'`.

**Scope limit.** `character varying(n)` and `text` are not padded and not
trimmed, so neither half applies to them. It is about the comparison operators;
`length()` and the output function have their own rules.

**Corollary: padding the literal is sound for `=` and unsound for `<`.** Padding
both sides to `n` and comparing bytewise agrees with trim-then-compare for
equality — padding to a fixed width is a bijection on the trailing-blank
equivalence classes — but not for ordering, because a byte below `0x20` sorts
under the pad space while the server, having stripped the pad, ranks the longer
string above the shorter. Trimming both sides is the canonicalization that holds
for both operators. Probed on 16.15:

```
select ('ab'||chr(9))::char(3) > 'ab'::char(3);                     -- t
select rpad('ab'||chr(9),3,' ') > rpad('ab',3,' ') COLLATE "C";     -- f
```

**Verified against.** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 — `bcTruelen`
is called by every `bpchar` comparison in all six.

**Relied on by.** The comparison register's `character` arm in `crate::pgtype`,
which is `CompareKind::PaddedText` — trailing `0x20` off both sides, then the
same collation question `text` asks, in that order because the corollary above
says the other order is unsound — see [`decisions.md`](decisions.md),
"D40". The corollary is checked across all six majors:
`fixtures/<13-18>/oracle/comparisons.tsv` asks `character(10)` against a
tab-bearing value under both collations.

**Re-verify.**

```sh
grep -n -A12 '^bpcharcmp' \
  "$POSTGRES_<N>_SOURCE_DIR"/src/backend/utils/adt/varchar.c
grep -n -A6 'bpchartruelen(char' \
  "$POSTGRES_<N>_SOURCE_DIR"/src/backend/utils/adt/varchar.c
grep -A4 'COPY public.t_text ' fixtures/16/types/default.sql | cat -A
```

---

## I39 — `oid` is unsigned in the file and in the order, and the server reads a signed literal by wrapping it

**Claim.** Three properties of PostgreSQL's `oid`, which is `unsigned int`
(`typedef unsigned int Oid`, `src/include/postgres_ext.h`):

- **In the file** — `oidout` is `snprintf(result, 12, "%u", o)`, so a `COPY`
  block writes an OID as unsigned decimal digits with no sign, whatever its
  value. `4294967295` is what the file holds, never `-1`.
- **In the order** — `oidlt`/`oidgt` are C's `<`/`>` on two `Oid`s, hence
  unsigned comparison, and `oid_cmp` is the same three-way. So the order over
  the whole range is the numeric order of the digits the file holds.
- **On input** — `oidin` accepts a leading minus and **wraps** it: `strtoul`
  is allowed to return a value that does not fit, and the branch commented
  *"For backwards compatibility, we want to accept inputs that are given with
  a minus sign"* keeps it when it matches after signed extension. `'-1'::oid`
  is 4294967295.

**Proof.** `src/backend/utils/adt/oid.c`:

```c
Oid			o = PG_GETARG_OID(0);
char	   *result = (char *) palloc(12);
snprintf(result, 12, "%u", o);
```

```c
oidgt(PG_FUNCTION_ARGS)
{
	Oid			arg1 = PG_GETARG_OID(0);
	Oid			arg2 = PG_GETARG_OID(1);
	PG_RETURN_BOOL(arg1 > arg2);
}
```

The input wrap is `oidin_subr`'s

```c
	if (cvt != (unsigned long) result &&
		cvt != (unsigned long) ((int) result))
```

which is in `oid.c` at v13–v15 and moved verbatim into `numutils.c`'s
`uint32in_subr` at v16, where `oidin` delegates. It is also in master.
The oracle records the behaviour rather than the source:
`fixtures/<13…18>/oracle/literals.tsv` carries `oid  -1  ok  4294967295` at all
six majors.

**Scope limit.** The v16 move changed the `strtoul` base from 10 to **0**, so
`0x2a` is accepted as an OID from v16 and rejected below it. That affects
which literals the *server* takes, not the file's spelling and not the order;
no oracle case asks for one.

**Verified against.** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 — all six
carry the `oidout` and `oidgt` bodies quoted above verbatim, and all six carry
the minus-sign branch (in `oid.c` up to v15, `numutils.c` from v16).

**Relied on by.** `oid`'s `UInt32` mapping and its `CompareKind::UnsignedInt`
comparison in `pgtype.rs` — [`decisions.md`](decisions.md), "Type resolution
and decoders" and "D55". The third property is why a signed filter literal is
refused there rather than compared (`decisions.md`, "D55"): this build does
not implement the wrap.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'snprintf(result, 12, "%u", o)' src/backend/utils/adt/oid.c
awk '/^oidgt\(PG_FUNCTION_ARGS\)/,/^}/' src/backend/utils/adt/oid.c
grep -rn 'cvt != (unsigned long) ((int) result)' src/backend/utils/adt/
```

and, from the repo root, the behaviour the source predicts:

```sh
grep -P '^oid\t-1\t' fixtures/*/oracle/literals.tsv
```

---

## I40 — `interval`, `timetz` and the network types each have one output form and a comparison that is not byte order

**Claim.** Four properties, one per family, and each is two halves: the text a
dump can hold, and the order PostgreSQL puts two such values in.

- **`interval`.** Written by `EncodeInterval` under `INTSTYLE_POSTGRES`, which
  `pg_dump` pins (I4): an optional `<n> year[s]`, then `<n> mon[s]`, then
  `<n> day[s]`, then an optional `[+|-]HH:MM:SS[.ffffff]` tail, single-space
  separated, with a wholly-zero interval written `00:00:00`. A part is
  suppressed when its value is zero; the unit takes an `s` whenever the value
  is not exactly `1`, so `-1 days` is what a minus-one-day interval is written
  as; and a part that is positive and *follows* a negative one carries a `+`.
  The hour field is at least two digits and unbounded above; minutes and
  seconds are exactly two. Unbounded above is literal: nothing normalizes
  hours into days, so the tail of `interval '100000000 hours'` is written
  `100000000:00:00`, and the field's true ceiling is the `Interval` struct's
  own — `time` is `int64` *microseconds* (I62). The order is `interval_cmp_value`: months collapse
  to 30 days, days to 86400 seconds, and the result is a **128-bit**
  microsecond span. So `1 mon`, `30 days` and `720:00:00` are one value, and
  the collapse is what a text comparison cannot approximate.
- **`time with time zone`.** Written as `HH:MM:SS[.ffffff]` followed by
  `EncodeTimezone`'s `±HH[:MM[:SS]]` — minutes appended only when nonzero,
  seconds only when nonzero. The stored `zone` is seconds **west** of GMT,
  which is the negation of the sign displayed. `timetz_cmp_internal` sorts by
  `time + zone * 1e6` — the UTC-equivalent instant — and breaks a tie on
  `zone`, so two spellings of one instant are ordered rather than equal.
- **`inet` and `cidr`.** Written by `pg_inet_net_ntop`, with `cidr_out`
  appending `/bits` when the address form omitted it and `inet_out` not; so an
  `inet` at its family's full width has no `/bits` and a `cidr` always does.
  `network_cmp_internal` is family first (`PGSQL_AF_INET6` is
  `PGSQL_AF_INET + 1`, so every IPv4 address sorts below every IPv6 one), then
  `bitncmp` over the **shorter** of the two netmasks, then the netmask lengths,
  then `bitncmp` over the family's full width. The middle step is what makes
  this not a byte order: `10.1.0.0/8` sorts *below* `10.0.0.0/16`, because
  their first eight bits agree and `8 < 16`. One input rule tells the two
  types apart: `cidr_in` refuses a value with a bit set below its netmask
  (`22P02`, "Value has bits set to right of mask"), where `inet_in` keeps it.
- **`macaddr` and `macaddr8`.** Written as six (resp. eight) lowercase hex
  pairs joined by `:`. `macaddr_cmp_internal` and `macaddr8_cmp_internal`
  compare the high half then the low half of the octets, which is the plain
  byte order of the address.

**Proof.** `src/backend/utils/adt/datetime.c`'s `EncodeInterval`
(`case INTSTYLE_POSTGRES:`) and its `AddPostgresIntPart` helper, whose
`sprintf` format is `"%s%s%lld %s%s"` — the leading space, the `+` under
`(*is_before && value > 0)`, the value, the unit, and the `s` under
`(value != 1)`. `EncodeTimezone` in the same file is the offset form.
`src/backend/utils/adt/timestamp.c`:

```c
	days = interval->month * INT64CONST(30);
	days += interval->day;
	span = int64_to_int128(interval->time);
	int128_add_int64_mul_int64(&span, days, USECS_PER_DAY);
```

v13's `interval_cmp_value` splits the time field into whole days and a
remainder before doing the same sum, which is the identical value. `date.c`'s
`timetz_cmp_internal` is the `t1 = time1->time + (time1->zone * USECS_PER_SEC)`
comparison with the zone tiebreak, under the comment *"we only want to say
that two timetz's are equal if both the time and zone parts are equal"*.
`network.c` carries `network_cmp_internal`, `bitncmp` and `network_out`, and
`network_in`'s `if (is_cidr)` refusal through `addressOK`;
`mac.c`/`mac8.c` carry the two `*_cmp_internal`.

The behavioural half is committed:
`fixtures/<13–18>/oracle/comparisons.tsv` holds the server's own answer for
every pair of each family's case list — 492 ordered pairs across the six
majors — and `fixtures/<13–18>/oracle/literals.tsv` holds each value's output
spelling beside the input that produced it (`interval  1.5 hours  ok
01:30:00`, `inet  192.168.1.1  ok  192.168.1.1`, `macaddr  08-00-2b-01-02-04
ok  08:00:2b:01:02:04`).

**Scope limit.** The *output* forms only, but for `cidr_in`'s one refusal. Each type's `*_in` accepts a far
wider grammar — `1.5 hours` and `P1Y2M` for an interval, an abbreviated
`10` for an IPv4 network, four separator conventions for a MAC — and this
entry says nothing about those beyond that they exist: the network types'
grammar is I67's, the MAC types' refusals I68's. Says nothing about
`interval`'s infinities, which are I34's.

**Verified against.** v13.23, v14.24, v15.19, v16.15, v17.11 and v18.6 —
`EncodeInterval`'s `INTSTYLE_POSTGRES` arm, `EncodeTimezone`,
`timetz_cmp_internal`, `network_cmp_internal` and `bitncmp` are byte-identical
across all six but for v13's `interval_cmp_value`, noted above, and v17's
addition of the `INTERVAL_NOT_FINITE` branch ahead of `EncodeInterval`;
`network_in` differs only in v16's soft-error plumbing.
`AddPostgresIntPart` differs only in the width of its `value` argument and the
matching `printf` conversion — `int`/`%d` at v13–v14, `int64`/`%lld` at
v15–v17, `int64`/`PRId64` at v18 — which changes no output for any value the
type can hold.

**Relied on by.** `key/order.rs`'s `CompareKind::Interval`, `TimeTz`, `Network`
and `MacAddr` arms and the parsers they dispatch to —
[`decisions.md`](decisions.md), "D40", whose register has them agree; `cidr_in`'s refusal is I67's. The `macaddr` output form is also what
lets its one set of stored bounds serve DataFusion's semantics, which compares the
column as text — `ComparisonPlan::bounds_kinds` and
[`decisions.md`](decisions.md), "D79". The hour field's ceiling is also why a
time part can be past what an `interval` column's `Interval(MonthDayNano)` holds
— nanoseconds in the same `int64`, a thousandth of the span — and so a value
the type cannot hold, [`decisions.md`](decisions.md), "D96".

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^AddPostgresIntPart/,/^}/' src/backend/utils/adt/datetime.c
awk '/^EncodeTimezone/,/^}/' src/backend/utils/adt/datetime.c
awk '/^interval_cmp_value/,/^}/' src/backend/utils/adt/timestamp.c
awk '/^timetz_cmp_internal/,/^}/' src/backend/utils/adt/date.c
awk '/^network_cmp_internal/,/^}/' src/backend/utils/adt/network.c
awk '/^bitncmp/,/^}/' src/backend/utils/adt/network.c
awk '/^network_in\(/,/^}/' src/backend/utils/adt/network.c | grep -n 'is_cidr\|addressOK'
awk '/^macaddr_cmp_internal/,/^}/' src/backend/utils/adt/mac.c
```

and, from the repo root, the answers the source predicts:

```sh
grep -P '^interval\t(1 mon|30 days|720:00:00)\t' fixtures/17/oracle/comparisons.tsv
grep -P '^(inet|cidr|macaddr|macaddr8|time with time zone)\t' fixtures/16/oracle/literals.tsv
```

---

## I41 — `jsonb` has one output form and a structural order, and a top-level scalar is stored inside a one-element array

**Claim.** Four properties: the text a dump can hold, the text the server will
read back, the order two documents are put in, and the one part of that order
that is not a fact about the documents.

- **Output.** `jsonb_out` walks the *stored* value, so it is canonical and not
  the text that was inserted. `,` and `:` are each followed by exactly one
  space and nothing else is; a number goes through `numeric_out`, which never
  writes an exponent; a string goes through `escape_json`, which writes `\b`,
  `\f`, `\n`, `\r`, `\t`, `\"` and `\\` and renders every other byte below
  `0x20` as `\u00xx`, leaving everything else — non-ASCII included — as itself;
  and an object's pairs are written in **storage order**, which is
  `lengthCompareJsonbString`: key length first, then `memcmp`. So
  `{"z":1,"aa":2}` comes back `{"z": 1, "aa": 2}`, not alphabetized.

- **Input.** `jsonb_in` is RFC 8259 with two refusals of its own. A JSON number
  is `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?` and is stored as a
  `numeric`, so `1`, `1.0` and `1e2` are accepted while `01`, `+1`, `.5`, `1.`
  and `NaN` are not. A string may not carry an unescaped byte below `0x20`;
  `\u0000` is refused outright, because a `jsonb` string is `text` and `text`
  cannot hold a NUL; and a `\uD800`-range escape must be followed by its low
  half. Duplicate object keys are accepted and resolved to the **last** one
  written.

- **Order.** `compareJsonbContainers` walks two documents in lockstep and
  decides at the first position they differ at. A position where the two kinds
  differ is decided by the kind alone, in `JsonbValue.type`'s own numbering —
  `jbvNull` `0x0`, `jbvString` `0x1`, `jbvNumeric` `0x2`, `jbvBool` `0x3`,
  `jbvArray` `0x10`, `jbvObject` `0x11`. A position where both are containers
  of one kind is decided by the element or pair **count** before any member is
  looked at. Otherwise: two numbers by `numeric_cmp`, two booleans by
  `false < true`, two nulls equal, and two strings by `varstr_cmp`. An object's
  pairs are visited in storage order while its keys are compared as strings,
  and those are two different orders.

- **The raw-scalar wrapper.** A top-level scalar is stored as a one-element
  array with `rawScalar` set, and `compareJsonbContainers` tests that flag
  *and then lets the element count overwrite what it concluded*. So a scalar
  sorts below a one-element or longer array and **above an empty one**:
  `'1'::jsonb > '[]'::jsonb` is true, and so is `'null'::jsonb > '[]'::jsonb`.
  v18's source carries a comment on it — *"There should be an "else" here, to
  prevent us from overriding the above, but we can't change the sort order now,
  so there is a mild anomaly that an empty top level array sorts less than
  null."* — so upstream holds the behaviour frozen.

**Proof.** `src/backend/utils/adt/jsonb_util.c` carries
`compareJsonbContainers`, `compareJsonbScalarValue`,
`lengthCompareJsonbString`, `lengthCompareJsonbPair` and
`uniqueifyJsonbObject`; `src/include/utils/jsonb.h` carries the `JsonbValue`
type numbering quoted above. The kind-order fallback is one line, reached from
both branches of the walk:

```c
			/* Type-defined order */
			res = (va.type > vb.type) ? 1 : -1;
```

The last-duplicate-wins rule is two facts together: `lengthCompareJsonbPair`
breaks a key tie on *descending* insertion order (`res = (pa->order >
pb->order) ? -1 : 1`, under the comment *"Unique algorithm will prefer first
element as value"*), and `uniqueifyJsonbObject` then keeps the first of each
run. `src/backend/utils/adt/jsonb.c`'s `JsonbToCStringWorker` is the output
walk — `numeric_out` for a number, `escape_json` for a string —
`src/backend/utils/adt/json.c` carries `escape_json`, and
`src/common/jsonapi.c` carries `json_lex_number` and `json_lex_string`.

**Observed**, on `postgres:13.23-trixie`, `postgres:16.15-trixie` and
`postgres:18.6-trixie`, all three answering identically: `'1' > '[]'`,
`'null' > '[]'`, `'1' < '[1]'`, `'1' < '[1,2]'`, `'1' < '{}'`, `'[]' < '{}'`,
`'"a"' < '1'`, `'true' > '1'`, `'null' < '"a"'`, `'[1,2]' > '[3]'`,
`'{"b":1}' < '{"a":1,"c":2}'`, `'{"z":1}' > '{"a":2}'` and
`'{"z":1,"aa":2}' > '{"y":3,"zz":4}'` all true — the last being the pair that
separates storage order from alphabetical, since sorted the other way it
answers false. Output and input on the same containers: `'{"z":1,"aa":2}'`
prints `{"z": 1, "aa": 2}`, `'{"a":1,"a":2}'` prints `{"a": 2}`, `'1e2'` prints
`100`, `'-0.0'` prints `0.0`, and `01`, `+1`, `.5`, `1.`, `[1,]`, `{a:1}`,
`NaN`, `1 2`, `"\x41"`, `"\ud83d"`, `"\u0000"` and a string holding a raw
newline are each refused.

The behavioural half is committed and reaches every branch of the order.
`fixtures/<13–18>/oracle/comparisons.tsv` holds the server's own answer for all
225 ordered pairs of the `jsonb` case list, at each of the six majors, over both booleans, a string, a number, JSON `null`, both empty containers,
an array, five one-pair objects and two two-pair ones. That is where the kind
numbering, `false < true`, a container's size deciding before any member,
storage order differing from alphabetical, and the raw-scalar anomaly
(`'1' > '[]'`, `'null' > '[]'`, `'1' < '[1, 2]'`) are each pinned.
`literals.tsv` carries the output and input half over the same values:
`{"z": 1, "aa": 2}` is its own `output`, unsorted; `{"a":1,"a":2}` prints
`{"a": 2}`; `1e2` prints `100` and `-0.0` prints `0.0`; `{` and `01` are
refused. The four ordering operators of every one of those cells are asserted
against this build's comparison ([`decisions.md`](decisions.md), "D71").

**Scope limit.** The *output* form and the input grammar, not the wider
question of what a `json` value looks like: `json` stores its input verbatim
and normalizes nothing, so none of the output half applies to it, and
PostgreSQL defines no comparison for `json` at all. Says nothing about the
containment and existence operators (`@>`, `?`), which are not an order.
`varstr_cmp` is called with `DEFAULT_COLLATION_OID`, so every string leaf and
object key is ordered by the **database's** collation — which a plain dump
records only under `--create` (I32), so this entry supports a claim of agreement
for a document with a string anywhere in it only where that collation is stated
and bytewise (I43, I114).

**Verified against.** v13.23, v14.24, v15.19, v16.15, v17.11 and v18.6.
`compareJsonbContainers` is byte-identical across all six but for v18's added
comment, quoted above, which changes no code. `compareJsonbScalarValue` differs
only in its two parameter names (`aScalar`/`bScalar` → `a`/`b`, at v16).
`uniqueifyJsonbObject` gained `unique_keys` and `skip_nulls` parameters at v16
for the SQL/JSON object constructors; `jsonb_in` passes neither, so the sort
and the duplicate rule are unchanged. `escape_json`'s body moved into an
`escape_json_char` helper at v18 with every arm identical.
`lengthCompareJsonbString` and `lengthCompareJsonbPair` are byte-identical
across all six. `json_lex_number` gained the incremental-parser branch at v17,
which `jsonb_in` does not enter.

**Relied on by.** `key/order.rs`'s `CompareKind::Jsonb` arm and `value/json.rs`'s
`Jsonb`, `JsonCursor` — whose `number`, `string` and `unicode_escape` refuse
what the input bullet says `jsonb_in` refuses, as `unicode_escape_read` does
for `JsonWalk`, a strict parse's walk — `jsonb_unread`, which refuses
what `json_in` refuses (I72), the grammar being one, and `storage_order`; and
`value/json/order.rs`'s `jsonb_field_order`, which orders a filter's field by
the rank, length and storage order above, a duplicate key's last pair kept,
and its `JSONB_KEY_FACTOR`, which charges no number's digits past its text
because the output bullet writes no exponent —
[`decisions.md`](decisions.md), "D55", where
this is the row that agrees about structure and diverges at a string.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^compareJsonbContainers/,/^}/' src/backend/utils/adt/jsonb_util.c
awk '/^compareJsonbScalarValue/,/^}/' src/backend/utils/adt/jsonb_util.c
awk '/^lengthCompareJsonbPair/,/^}/' src/backend/utils/adt/jsonb_util.c
awk '/^uniqueifyJsonbObject/,/^}/' src/backend/utils/adt/jsonb_util.c
sed -n '/typedef enum jbvType/,/} jbvType;/p' src/include/utils/jsonb.h
```

and the behaviour, against a throwaway container of the major in question —
the only way to reach the raw-scalar anomaly, which no `fixtures/` case
constructs. The SQL arrives on stdin rather than inside the `sh -c` string:

```sh
sudo nerdctl run --rm -i -m 512m -e POSTGRES_HOST_AUTH_METHOD=trust \
  docker.io/library/postgres:<N>-trixie sh -c 'docker-entrypoint.sh postgres >/tmp/pg.log 2>&1 &
    for i in $(seq 60); do pg_isready -q && break; sleep 1; done
    cat > /tmp/q.sql; psql -U postgres -X -q -f /tmp/q.sql' <<'SQL'
SELECT '1'::jsonb > '[]'::jsonb    AS scalar_gt_empty_array,
       '1'::jsonb < '[1]'::jsonb   AS scalar_lt_one_elem_array,
       'true'::jsonb > '1'::jsonb  AS bool_gt_number,
       '"a"'::jsonb < '1'::jsonb   AS string_lt_number,
       '{"z":1,"aa":2}'::jsonb     AS storage_order_out;
SQL
```

and, from the repo root, the committed cells the source predicts:

```sh
grep -P '^jsonb\t' fixtures/16/oracle/comparisons.tsv
grep -P '^jsonb\t' fixtures/16/oracle/literals.tsv
```

---

## I42 — A plain dump carries a user-defined collation's provider, locale and determinism, and never its version

**Claim.** `pg_dump` writes a user-defined collation as `CREATE COLLATION
<name> (provider = …[, deterministic = false][, locale = …| , lc_collate = …,
lc_ctype = …][, rules = …]);`. Three parts of that are load-bearing:

- **`deterministic = false` is emitted unconditionally** wherever the collation
  is non-deterministic — it is not gated on any dump option — so an ordinary
  plain dump *does* state that `texteq`/`bpchareq` on a column of that
  collation is not a byte comparison.
- **`version =` is emitted only under `--binary-upgrade`.** An ordinary plain
  dump carries a collation's *name and definition* and never the
  `pg_collation.collversion` the server computed for it, which is the libc or
  ICU version verbatim.
- **A non-deterministic collation is always ICU.** The server refuses
  `deterministic = false` for any other provider, so this shape never appears
  with `provider = libc`.

Together those say what a dump can and cannot settle about a stated collation:
it settles determinism, and therefore whether `=` is bytewise; it does not
settle the *order*, because that is what the provider version supplies.
Collations `initdb` created in `pg_catalog` — `en_US.utf8`, `ucs_basic`,
`und-x-icu` — are not dumped at all, so for those the file carries only the
name a `COLLATE` clause spells (I37).

**Proof.** `dumpCollation` in `pg_dump.c`. The determinism append sits before
every provider branch and is guarded only on the catalog value:

```c
if (strcmp(PQgetvalue(res, 0, i_collisdeterministic), "f") == 0)
    appendPQExpBufferStr(q, ", deterministic = false");
```

while the version append is inside `if (dopt->binary_upgrade)`, under the
comment *"For binary upgrade, carry over the collation version. For normal
dump/restore, omit the version, so that it is computed upon restore."* The
provider restriction is the backend's, in `collationcmds.c`'s
`DefineCollation`:

```c
if (!collisdeterministic && collprovider != COLLPROVIDER_ICU)
    ereport(ERROR,
            (errcode(ERRCODE_FEATURE_NOT_SUPPORTED),
             errmsg("nondeterministic collations not supported with this provider")));
```

Verified in the v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 and master
worktrees. What *does* differ across them is only how the ICU locale is read —
v15+ takes `colliculocale`, earlier majors take `collcollate` — and both emit
the same `, locale = '…'` text.

**Scope limit.** This is about a **user-defined** collation, which is the only
kind `pg_dump` emits a definition for. It claims nothing *for* the
`--binary-upgrade` output beyond the version being there — that flag set is
where the version append is observed, below — and nothing about the database's
own collation, which needs `--create` (I32).

**Observed, at all three claims.** `fixtures/<13-18>/types/` carries two
user-defined collations, and between them they pin every part of the shape:

```
CREATE COLLATION public.c_collation (provider = libc, locale = 'C');
CREATE COLLATION public.nd_collation (provider = icu, deterministic = false, locale = 'und');
```

Both lines are byte-identical at every major, option order included — provider,
determinism, locale, which is `dumpCollation`'s own append order. The first has
no determinism clause, which is the unconditional emission's other side: the
absence is the catalog's `true`. The second is the emission itself, and it is
`provider = icu` because the server refuses `deterministic = false` under any
other provider. `tests/preamble.rs`'s
`the_types_schema_declares_one_deterministic_and_one_non_deterministic_collation`
reads both back.

**`version =` is observed by its absence and by its presence under
`--binary-upgrade` alone.** Neither
line above carries one, in `default.sql` or in `data-only.sql`; the same
`nd_collation` in `fixtures/<13-18>/types/binary-upgrade.sql` reads `…, locale
= 'und', version = '153.128');`, as `emitters`' ICU collation does in its own. That is
the only ICU release number in the tree and it moves when the base images move, which is the drift that keeps ICU
out of the comparison columns and out of the oracle. Both halves of this
paragraph are asserted by `tests/preamble.rs`'s
`the_icu_collversion_reaches_binary_upgrade_alone_and_agrees_across_majors`:
the flag-set claim exactly as written, and the version itself by six-way
agreement without naming the value, so an image bump is a regeneration and a
*split* between majors is a fault ([`decisions.md`](decisions.md),
"D69" and "D71").

**Consequence.** Equality's divergence is knowable per column wherever the
collation is user-defined and the dump says `deterministic = false`, and
a database's collation is never one (I114); one the dump names and does not define may
be one, and is announced under `=` as one is: `-t` leaves its definition out, `-n` where it is in another schema, and a
whole dump where it is an extension's member (`selectDumpableObject`, `checkExtensionMembership`),
each seen on v16. `pg_catalog`'s are never defined and are deterministic, every one
`initdb` creates. For ordering, the clause names the collation but not the order,
so a comparison per named collation would agree with *a* server rather than
with the server — which keeps `KD7`'s fix conditional on a provider version
rather than absolute.

**Relied on by.** The comparison register's `NonDeterministicCollation` and
`UndefinedCollation` verdicts and `DatabaseMetadata::collations`, the `CREATE COLLATION` parse that feeds it
([`decisions.md`](decisions.md), "D36" and "D40") — the determinism half is
the first verdict and what the second finds missing, the version half why it is a divergence rather than a
comparison. Also `KD7`'s claim about what its fix can close, and
`oracle_register.py`'s exemption for the arm, which rests on a
non-deterministic collation being ICU-only.

**Re-verify.**

```sh
grep -n -A3 'collisdeterministic' \
  "$POSTGRES_<N>_SOURCE_DIR"/src/bin/pg_dump/pg_dump.c
grep -n -B4 -A6 'carry over the collation version' \
  "$POSTGRES_<N>_SOURCE_DIR"/src/bin/pg_dump/pg_dump.c
grep -n -B2 -A4 'nondeterministic collations not supported' \
  "$POSTGRES_<N>_SOURCE_DIR"/src/backend/commands/collationcmds.c

# And against the committed bytes: two lines per major with no version, one
# with it, and the same option order everywhere.
grep -h 'CREATE COLLATION' fixtures/*/types/default.sql | sort | uniq -c
grep -h 'CREATE COLLATION public.nd_collation' fixtures/*/types/binary-upgrade.sql \
  | sort | uniq -c
python3 scripts/release.py run -- cargo test -p pgdt-query --test preamble the_icu_collversion
```

---

## I43 — Three collations order by `memcmp` on every server, whatever the provider version

**Claim.** `varstr_cmp` — the one function all text ordering funnels through —
short-circuits to `memcmp` (then shorter-first) whenever the collation's
`collate_is_c` flag is set, without consulting libc or ICU at all. Three
collation shapes set it, and their ordering is therefore **independent of the
server's libc version, ICU version, platform and major**:

- **The libc provider with `collcollate` exactly `C` or `POSIX`.** Not
  `C.UTF-8`, which is a locale name like any other and goes through
  `strcoll_l`.
- **The builtin provider, unconditionally** (PG 17+). `C`, `C.UTF-8` and
  `PG_UNICODE_FAST` (PG 18) differ from each other only in *ctype*; all three
  order by code point.
- **`pg_catalog."ucs_basic"`**, in every supported major — by two different
  routes across the range, per the table below.

This is the **forward** direction only: these order bytewise. It makes no claim
that nothing else does — glibc's `C.UTF-8` happens to sort by code point too,
and that is a fact about one libc, not a guarantee (see the scope limit).

**Proof.** The short-circuit is `varstr_cmp` in
`src/backend/utils/adt/varlena.c`:

```c
if (mylocale->collate_is_c)
{
    result = memcmp(arg1, arg2, Min(len1, len2));
    if ((result == 0) && (len1 != len2))
        result = (len1 < len2) ? -1 : 1;
}
```

The flag is set in one place per provider. In v18 it is
`src/backend/utils/adt/pg_locale_libc.c`'s `create_pg_locale_libc`:

```c
result->collate_is_c = (strcmp(collate, "C") == 0) ||
    (strcmp(collate, "POSIX") == 0);
```

and `pg_locale_builtin.c`'s `create_pg_locale_builtin`, which does not test the
locale at all:

```c
result->provider = COLLPROVIDER_BUILTIN;
result->deterministic = true;
result->collate_is_c = true;
result->ctype_is_c = (strcmp(locstr, "C") == 0);
```

Through v17 both live in one `pg_locale.c`, in `lookup_collation_cache`, with
the same tests: a `COLLPROVIDER_BUILTIN` branch setting `collate_is_c = true`
(v17 only — the provider does not exist before it), a `COLLPROVIDER_LIBC`
branch testing `C`/`POSIX`, and an `else` setting it false. v13 and v14 do not
branch on provider at all and apply the `C`/`POSIX` test to `collcollate`
directly.

`ucs_basic` is created two ways across the range, and both are `C`:

| majors | where | how |
|---|---|---|
| 13, 14, 15 | `src/bin/initdb/initdb.c` | an `INSERT` into `pg_collation` with `'C', 'C'` as `collcollate`/`collctype` |
| 16 | `src/include/catalog/pg_collation.dat` | `collprovider => 'c', collcollate => 'C', collctype => 'C'` |
| 17, 18 | `src/include/catalog/pg_collation.dat` | `collprovider => 'b', colllocale => 'C'` |

Verified in the v13.23, v14.24, v15.19, v16.15, v17.11 and v18.6 worktrees.

**Scope limit.** Ordering only, and of the bytes in the **database's encoding**: the
UTF-8 of a dump taken with `-E UTF8` from a database in another orders as that
database does only where the encoding orders by code point, which of the
server's encodings `UTF8`, `LATIN1` and `SQL_ASCII` alone do, the last converting
nothing. Through v16's own conversions, every other one holds characters
the two order oppositely: WIN1251's `ё` is below `а` and UTF-8's above it.
`MULE_INTERNAL` has no conversion to UTF-8, so no such dump. A `jsonb` object's keys
are stored by their length in bytes first (I41), so `LATIN1`, one byte to a character,
walks them in another order: `{"é":1,"ab":0} < {"ac":1,"b":0}` is false there and true
under `UTF8`. Two encodings also write one character two ways, which the conversion
makes one: `EUC_TW` 5,864 of them, its first plane in two bytes or four, and `EUC_JP`
22, so `=` tells apart there what the dump does not. **Only a `CREATE DATABASE` states
the encoding** (`ENCODING = '…'`, I114), `SET client_encoding` being the client's: the
database's own unless `-E` or `PGCLIENTENCODING` named another, which is what a dump
not stating it is taken for (`KD238`).

`ctype_is_c` is a separate flag and the builtin
provider's three locales differ precisely there, so nothing here licenses a
claim about `upper`/`lower`/`initcap` or pattern matching. It says nothing
about *equality* either, which for a deterministic collation never consults the
collation at all and for a non-deterministic one does (I42) — and the builtin
and libc providers are always deterministic, so no shape named here is
affected. And it is not a claim that a collation absent from this list is
non-bytewise: glibc 2.41's `C.UTF-8` orders by code point in fact, which pgdt
must not act on, because it is a property of that libc and the file names only
the collation.

**Consequence.** These are the collations pgdt can order **without knowing
anything about the server that wrote the dump** but that its database's
encoding orders as UTF-8 does, taken so where none is stated (`KD238`) — no libc
version, no ICU version, no platform. That is what the comparison register's *Agrees, on every
server* verdict means and the only thing that earns it; every other collation's
order is a function of the source server's provider version, which no plain
dump carries (I32, I42). The register reaches the verdict from the collation's
**name** rather than from this invariant, and so under-claims it (`KD7`).

**Relied on by.** The comparison register's *Agrees* verdict for `COLLATE "C"`,
`COLLATE "POSIX"` and a bare `name` column
([`decisions.md`](decisions.md), "D40"), and for text and a `jsonb`'s strings on
a database's collation stated as either, under libc or the built-in provider
([`decisions.md`](decisions.md), "D301"); the
scope limit, in the same entry's `DatabaseEncoding` and `JsonbStringEncoding`; and
I37's "a bare `name` column is bytewise on every server", which asserts this
without proving it. The roadmap's Future item "Collation-aware comparison"
names this set as the half that needs no environment.

**Re-verify.**

```sh
grep -n -A6 'collate_is_c' \
  "$POSTGRES_<N>_SOURCE_DIR"/src/backend/utils/adt/varlena.c
# v18+: two files; v17 and earlier: pg_locale.c's lookup_collation_cache
grep -rn 'collate_is_c = ' \
  "$POSTGRES_<N>_SOURCE_DIR"/src/backend/utils/adt/
grep -rn -A2 'ucs_basic' \
  "$POSTGRES_<N>_SOURCE_DIR"/src/include/catalog/pg_collation.dat \
  "$POSTGRES_<N>_SOURCE_DIR"/src/bin/initdb/initdb.c
```

---

## I44 — The four container `*_in` grammars are supersets of their `*_out` forms, and they disagree with each other

**Claim.** For each container form, the input function accepts strictly more
than the matching output function writes (I20's scope limit), and the four
supersets are **not one grammar wearing four hats**. They disagree on
whitespace, on where quoting and escapes may appear, on how SQL NULL is
spelled, and on whether arity is checked at all:

| Form | Whitespace around a part | Escapes / quotes outside where `*_out` puts them | SQL NULL | Arity |
|---|---|---|---|---|
| `array_in` | **dropped** — leading and trailing, per element | `\` anywhere, `"` around all of an element or none of it | bare `NULL`, matched case-insensitively, only where the element carries no quote and no escape | not checked; dimensionality is deduced from the braces or declared |
| `record_in` | **kept, byte for byte** | `\` anywhere, `"` may open and close mid-field | nothing at all between separators; `""` is the empty string | **checked** — exactly the composite's declared field count |
| `range_in` | **kept, byte for byte** inside a bound; skipped outside the brackets | the same as `record_in` | not applicable — a bound is never NULL, and nothing at all is *unbounded* | fixed at two bounds |
| `multirange_in` | dropped between members; a member is a substring, so its own blanks survive | delegated — the member text goes to `range_in` unchanged | not applicable | any number of members |

Four consequences:

- **`( 1 , a )` and `{ 1 , a }` do not mean the same thing.** The composite
  keeps both fields' blanks and force-quotes them back on output as
  `(1," a ")` — the `1` loses its blanks to `int4in`, not to `record_in` — while
  the array canonicalizes to `{1,2}`. A parser written once against the array
  rules and reused for the other two eats a composite field's blanks and
  matches nothing.
- **Whitespace is the same six characters in all four**: space, `\t`, `\n`,
  `\r`, `\v`, `\f`. `array_isspace` (through v16), `scanner_isspace` (v17+) and
  the C locale's `isspace` (record, range, multirange) agree exactly, so one
  predicate serves the family.
- **An array's dimension decoration takes forms `array_out` never writes**:
  `[n]` as well as `[m:n]`, a sign on either bound, whitespace between items
  and after the `=`, and an all-1 decoration that the output function drops
  (`[1:2]={1,2}` is `{1,2}`). A dimension with `ub < lb` is `2202E`
  (`array_subscript_error`), not `22P02`.
- **`empty` is case-insensitive**, may carry whitespace on either side, and is
  accepted as a `multirange_in` member — where it is silently dropped, though
  `multirange_out` never writes one.

The one place two supported majors disagree is `array_in`, additively: 13–16
parse with `ArrayCount` + `ReadArrayStr` and reject a right brace terminating
an **empty sub-array**, while 17–18's single-pass `ReadArrayStr` +
`ReadArrayToken` accepts it — `{{},{}}` is `22P02` on 13–16 and the empty array
`{}` on 17–18. Every other difference is presentational (which
`errdetail` is produced). `record_in`, `range_parse`/`range_parse_bound` and
`multirange_in` are character-for-character unchanged across the range, apart
from the soft-error (`escontext`) plumbing.

**What the grammar cannot see.** Two server refusals are not grammar refusals
and no parser can reproduce them without the subtype's own order:
`int4range '[10,1)'` is `22000` from `range_serialize`'s bound comparison, and
`multirange_in` sorts, coalesces and empty-drops its members
(`{[5,6),[1,2)}` → `{[1,2),[5,6)}`, `{[1,3),[2,5)}` → `{[1,5)}`, `{[1,1)}` →
`{}`). A discrete range also canonicalizes its bounds — `int4range '[1,10]'` is
`[1,11)` — through the subtype's successor function. All three are I46, and
`value/nested/key.rs` reproduces them over the decoded bound *keys* after this
grammar has done what it can.

**Proof.** `array_in`/`ArrayCount`/`ReadArrayStr` in
`src/backend/utils/adt/arrayfuncs.c` through v16, and
`array_in`/`ReadArrayDimensions`/`ReadDimensionInt`/`ReadArrayStr`/`ReadArrayToken`
in the same file from v17; `record_in` in `rowtypes.c`; `range_parse` and
`range_parse_bound` in `rangetypes.c`; `multirange_in` in
`multirangetypes.c`. The whitespace claim is `array_isspace` in `arrayfuncs.c`,
`scanner_isspace` in `src/backend/parser/scansup.c`, and the C-locale `isspace`
the other three call.

**Observed.** Every row above answers as stated on `postgres:16.15-trixie` and
`postgres:18.6-trixie`, through the probe below. The committed evidence is the
acceptance walk in
`crates/pgdt-query/tests/nested.rs` (`oracle::the_input_grammars_accept_exactly_what_the_server_accepted`),
which asserts every nested row of `fixtures/<13-18>/oracle/literals.tsv`
against the parsers — 397 literals over six majors.

**Scope limit.** The *container* grammar only. What each element, field or
bound means is the element type's own `*_in`, which is wider than its `*_out`
in its own ways and is not covered here — so a literal this invariant says is
well-formed can still be refused by the type underneath it, and an element's
spelling can still differ from what `*_out` would write for the same value.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source);
observed on 16.15 and 18.6.

**Relied on by:** [`decisions.md`](decisions.md), "D45" — `ArrayWalk::byte`/`RecordWalk::byte`/`RangeWalk::byte`/`MultirangeWalk::byte`, the walks `parse_*` collect and a strict parse walks ("D143"), and which
implement the **newest** grammar unconditionally, per the union rule.

**Re-verify.** Read the functions:

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n -A40 '^ReadArrayToken' src/backend/utils/adt/arrayfuncs.c   # v17+
grep -n -A60 '^ArrayCount' src/backend/utils/adt/arrayfuncs.c       # through v16
grep -n -A30 'Check for null: completely empty input' src/backend/utils/adt/rowtypes.c
grep -n -A40 '^range_parse_bound' src/backend/utils/adt/rangetypes.c
grep -n -A40 'MULTIRANGE_BEFORE_RANGE' src/backend/utils/adt/multirangetypes.c
```

And ask a server, which is a minute per major:

```sh
docker run -d --rm --name pgdt-i44 -e POSTGRES_HOST_AUTH_METHOD=trust docker.io/library/postgres:<N>-trixie
docker exec -i pgdt-i44 psql -qtA -U postgres <<'SQL'
CREATE TYPE point2d AS (x integer, y text);
CREATE FUNCTION probe(typ text, lit text) RETURNS text LANGUAGE plpgsql AS $$
DECLARE out text;
BEGIN
  EXECUTE format('SELECT textin(%s($1::%s))',
                 (SELECT typoutput::text FROM pg_type WHERE oid = typ::regtype), typ)
    INTO out USING lit;
  RETURN coalesce(out, '<null>');
EXCEPTION WHEN others THEN RETURN 'E' || SQLSTATE;
END $$;
SELECT t.typ, t.lit, probe(t.typ, t.lit) FROM (VALUES
  ('integer[]', '{{},{}}'), ('integer[]', '[2]={1,2}'), ('integer[]', '[1:2] = {1,2}'),
  ('text[]', '{ a , b }'), ('text[]', '{"a"b}'), ('text[]', '{N\ULL}'),
  ('point2d', '( 1 , a )'), ('point2d', '()'), ('point2d', '(1,a,b)'),
  ('int4range', '[ 1 , 10 )'), ('int4range', 'EMPTY'), ('int4range', '[10,1)'),
  ('int4multirange', '{empty}'), ('int4multirange', '{[5,6),[1,2)}')
) AS t(typ, lit);
SQL
docker rm -f pgdt-i44
```

Confirm `{{},{}}` is the only cell that moves between 16 and 18, and that
`( 1 , a )` still keeps its blanks where `{ a , b }` drops them.

---

## I45 — A container's order is its parts' order, with one NULL rule; an array reaches its shape only after its elements

**Claim.** Three statements, all of them about `array_cmp` and `record_cmp`:

- **The NULL rule is one rule, at every position and in both functions.** Two
  NULLs are equal; a NULL is **greater** than a not-NULL. So a container
  comparison is two-valued throughout — it never yields SQL `UNKNOWN`, and only
  the whole field being NULL makes a term unknown.
- **An array compares its elements before anything about its shape**, up to the
  *shorter* array's element count, and falls back — only when those agree — to
  element count, then dimension count, then the dimensions, then the lower
  bounds, in that order. `array_eq` goes the other way round, `memcmp`ing
  dimensions and lower bounds before it looks at an element; the two agree on
  *equality* and only `array_cmp` defines an order, so the ordering rule is
  `array_cmp`'s.
- **A composite compares field-wise in declaration order**, which is also the
  order `record_out` writes them in (I23), so a positional walk over the
  literal is the server's comparison and no field name is consulted.

A container inherits comparability from its parts, and a missing part is an
error rather than a fallback: both functions look up the element or field
type's `cmp_proc_finfo` and `ereport(ERROR, ERRCODE_UNDEFINED_FUNCTION)` when
there is none — so a `json[]` column, and a composite with a `json` field, have
no `<` and no `=` on the server either.

**Proof.** `array_cmp` in `src/backend/utils/adt/arrayfuncs.c` (v18.6, and
unchanged in shape since v13):

```c
    /* We consider two NULLs equal; NULL > not-NULL. */
    if (isnull1 && isnull2)
        continue;
    if (isnull1) { result = 1; break; }
    if (isnull2) { result = -1; break; }
```

and, after the element loop over `min_nitems`:

```c
    if (result == 0)
    {
        if (nitems1 != nitems2)
            result = (nitems1 < nitems2) ? -1 : 1;
        else if (ndims1 != ndims2)
            result = (ndims1 < ndims2) ? -1 : 1;
        else
        {
            for (i = 0; i < ndims1; i++) { ... dims1[i] vs dims2[i] ... }
            if (result == 0)
            {
                for (i = 0; i < ndims1; i++) { ... lbound1[i] vs lbound2[i] ... }
            }
        }
    }
```

The comment above it is the server's own account of why the order of those
four is what it is: *"The relative significance of the different bits of
information is historical; mainly we just care that we don't say 'equal' for
arrays of different dimensionality."*

`array_eq`, in the same file, is the contrast:

```c
    /* fast path if the arrays do not have the same dimensionality */
    if (ndims1 != ndims2 ||
        memcmp(dims1, dims2, ndims1 * sizeof(int)) != 0 ||
        memcmp(lbs1, lbs2, ndims1 * sizeof(int)) != 0)
        result = false;
```

`record_cmp` in `src/backend/utils/adt/rowtypes.c` carries the NULL sentence
verbatim — `/* We consider two NULLs equal; NULL > not-NULL. */` — and walks
the two tuples' columns in logical order, raising
`could not identify a comparison function for type %s` where a column type has
no `cmp` proc.

**Observed.** `fixtures/<13-18>/oracle/comparisons.tsv` carries the shape
tie-break as committed answers: `integer[]`'s `{1,2}` is **above**
`[0:1]={1,2}` (equal elements, equal counts, lower bound 1 above 0) and
**below** `{{1,2},{3,4}}` (the two elements it has agree, and it has fewer). A
shape-first order would answer the first the other way round.

**Scope limit.** Ordering and equality of *array* and *composite* values.
Ranges and multiranges have their own comparisons and their own canonical
storage form, which are I46. Nor is the *collation* an element comparison runs under: that is
the element's own question, one level down, and I32/I37/I43 are where it lives.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source);
observed in the committed oracle at all six, and the probe below run against
16.15 and 18.6.

**Relied on by:** `value/nested/key.rs`'s `compare_nested`, and
`value/nested/key/field.rs`'s walk ordering a field as it does, and `compare.rs`'s
`NestedCompare`, whose `Uncomparable` position is the inheritance rule.

**Re-verify.** Read the functions:

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n -A150 '^array_cmp(FunctionCallInfo' src/backend/utils/adt/arrayfuncs.c
grep -n -A40  '^array_eq' src/backend/utils/adt/arrayfuncs.c
grep -n -B5 -A40 'We consider two NULLs equal' src/backend/utils/adt/rowtypes.c
```

And ask a server, which is a minute per major:

```sh
docker run -d --rm --name pgdt-i45 -e POSTGRES_HOST_AUTH_METHOD=trust docker.io/library/postgres:<N>-trixie
docker exec -i pgdt-i45 psql -qtA -U postgres <<'SQL'
CREATE TYPE point2d AS (x integer, y text);
SELECT '{1,2}'::int[]        > '[0:1]={1,2}'::int[]   AS lower_bound_last,
       '{1,2}'::int[]        < '{{1,2},{3,4}}'::int[] AS fewer_elements_below,
       '{{1,2,3,4}}'::int[]  < '{{1,2},{3,4}}'::int[] AS dims_before_lbs,
       '{NULL}'::int[]       > '{2147483647}'::int[]  AS null_element_above,
       ROW(NULL,'a')::point2d > ROW(1,'a')::point2d   AS null_field_above;
SELECT '{}'::json[] < '{}'::json[];   -- 42883: no operator, no cmp proc
SQL
docker rm -f pgdt-i45
```

Every column of the first query is `t` at every supported major, and the second
statement is an error at every one.

---

## I46 — A range is stored in a canonical form, and its order is bound-wise with `empty` below everything

**Claim.** Four statements, all about `rangetypes.c` and `multirangetypes.c`:

- **`range_in` never stores the literal it was given.** It hands the parsed
  bounds to `make_range`, which is `range_serialize` — three
  type-independent rules — followed, for a range type that has one, by the
  *canonical function*, after which `range_serialize` runs again. The three
  rules: a lower bound whose value is above its upper is
  `ERRCODE_DATA_EXCEPTION` (`22000`); bounds whose values are equal without
  *both* ends including the point make the range `empty`; and an absent
  ("infinite") bound is never inclusive.
- **Three built-in range types canonicalize and three do not.**
  `int4range`, `int8range` and `daterange` carry `int4range_canonical` /
  `int8range_canonical` / `daterange_canonical`; `numrange`, `tsrange` and
  `tstzrange` carry none, and neither does a user-defined range unless its
  `CREATE TYPE … AS RANGE` declares `canonical = …`. All three built-in
  functions are the same rewriting — an exclusive lower bound becomes
  inclusive at the successor, an inclusive upper becomes exclusive at the
  successor — differing only in where they raise "out of range": on a
  successor past `int4`'s or `int8`'s maximum, or past `5874897-12-31`, the
  last date `IS_VALID_DATE` admits.
  **`daterange_canonical` additionally skips any bound that is
  `DATE_NOT_FINITE`**, so `[2020-01-01,infinity]` keeps its inclusive upper
  while `[-infinity,2020-01-01]` still becomes `[-infinity,2020-01-02)`.
- **`range_cmp` sorts `empty` below every other value**, then compares lower
  bound against lower and upper against upper. `range_cmp_bounds` settles an
  infinite bound before it looks at a value — an infinite *lower* is the
  minimum, an infinite *upper* the maximum — and settles inclusivity only
  when the two values are equal, where an exclusive **lower** ranks above an
  inclusive one and an exclusive **upper** below.
- **`multirange_in` normalizes before it stores.**
  `multirange_canonicalize` sorts the members by `range_cmp`, drops every
  empty one, and merges any adjacent or overlapping pair, so no stored
  multirange has an empty member or two members that meet. `multirange_cmp`
  is then member-wise, with a shorter multirange below a longer one whose
  members agree. Whether two members are *adjacent* is decided by
  `bounds_adjacent`, which asks whether the range **between** them — the two
  bounds relabelled and their inclusivity flipped — comes out empty, and
  answers `false` outright for a range type with no canonical function.

**Proof.** `src/backend/utils/adt/rangetypes.c` (v18.6, and unchanged in shape
since v13). `make_range`:

```c
	range = range_serialize(typcache, lower, upper, empty, escontext);
	...
	/* no need to call canonical on empty ranges ... */
	if (OidIsValid(typcache->rng_canonical_finfo.fn_oid) &&
		!RangeIsEmpty(range))
```

`range_serialize`'s three rules:

```c
		/* error check: if lower bound value is above upper, it's wrong */
		if (cmp > 0)
			ereturn(escontext, NULL,
					(errcode(ERRCODE_DATA_EXCEPTION), ...
		/* if bounds are equal, and not both inclusive, range is empty */
		if (cmp == 0 && !(lower->inclusive && upper->inclusive))
			flags |= RANGE_EMPTY;
		else
		{
			/* infinite boundaries are never inclusive */
```

`daterange_canonical`'s guard is the one place the three differ:

```c
	if (!lower.infinite && !DATE_NOT_FINITE(DatumGetDateADT(lower.val)) &&
		!lower.inclusive)
```

The out-of-range point is the successor's own check: from v16 each function
tests the bound inline (`bnd == PG_INT32_MAX`, `PG_INT64_MAX`, or
`!IS_VALID_DATE(bnd)` after `bnd++`), and before it calls `int4pl`, `int8pl`
or `date_pli`, which raise the same message at the same value.
`IS_VALID_DATE` (`src/include/datatype/timestamp.h`) is `d < DATE_END_JULIAN -
POSTGRES_EPOCH_JDATE`, `DATE_END_JULIAN` being `date2j(5874898, 1, 1)`.

`range_cmp` puts `empty` first (`/* For b-tree use, empty ranges sort before
all else */`) and then calls `range_cmp_bounds` twice;
`range_cmp_bounds` handles `b1->infinite`/`b2->infinite` before invoking the
subtype's comparison proc, and falls through to the inclusivity block only
when that proc returns zero. `multirange_canonicalize` and `multirange_cmp`
are in `src/backend/utils/adt/multirangetypes.c`; `bounds_adjacent`,
`range_before_internal` and `range_union_internal` are back in
`rangetypes.c`.

**Observed.** `fixtures/<13-18>/oracle/literals.tsv` carries the rewriting as
committed answers — `int4range '[1,10]'` is written `[1,11)`, `'(0,10)'` is
`[1,10)`, `daterange '[2020-01-01,2020-01-01]'` is `[2020-01-01,2020-01-02)`
while `'[2020-01-01,infinity]'` is unchanged, `numrange '[1,10]'` is
unchanged, and `'[10,1)'` is `E22000` — and `comparisons.tsv` carries the
order, `empty` below every other `int4range` value at all six majors. The
probe below answers identically on `postgres:16.15-trixie` and
`postgres:18.6-trixie`.

**Scope limit.** Ranges and multiranges. Arrays and composites are I45. The
*collation* a `text`-bounded range's comparison runs under is I95's.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source);
observed in the committed oracle at all six, and the probe below run against
16.15 and 18.6, its out-of-range lines against 13.23 too.

**Relied on by:** `value/nested/key.rs`'s `make_range`, `serialize_range`, `compare_range`,
`compare_bounds` and `canonical_multirange`, and `compare.rs`'s
`NestedCompare::Range`/`Multirange` and the `Discrete` value `pgtype.rs`'s
`builtin_range_subtype` sets. The first claim is also what makes a
user-declared `canonical` function (I10) a refusal rather than a divergence:
the rewriting happens before the value is stored *or* compared, so it is not
an operator this build could route around.

**Re-verify.** Read the functions:

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n -A40 '^range_serialize(TypeCacheEntry' src/backend/utils/adt/rangetypes.c
grep -n -A20 '^make_range(TypeCacheEntry'      src/backend/utils/adt/rangetypes.c
grep -n -A45 '^daterange_canonical'            src/backend/utils/adt/rangetypes.c
grep -n -A60 '^range_cmp_bounds(TypeCacheEntry' src/backend/utils/adt/rangetypes.c
grep -n -A50 '^multirange_canonicalize'        src/backend/utils/adt/multirangetypes.c
```

And ask a server, which is a minute per major:

```sh
docker run -d --name pgdt-i46 -e POSTGRES_HOST_AUTH_METHOD=trust docker.io/library/postgres:<N>-trixie
docker exec -i pgdt-i46 psql -qtA -U postgres <<'SQL'
SELECT 'empty'::int4range < '(,)'::int4range   AS empty_below_unbounded,
       '(,5)'::int4range < '[1,10)'::int4range AS unbounded_lower_first,
       '[1,10)'::int4range < '[1,)'::int4range AS unbounded_upper_last,
       '(1,10)'::numrange > '[1,10)'::numrange AS excl_lower_above_incl,
       '[1,10)'::numrange < '[1,10]'::numrange AS excl_upper_below_incl,
       '{}'::int4multirange < '{[1,10)}'::int4multirange AS shorter_below;
SELECT '[1,10]'::int4range::text, '(0,10)'::int4range::text, '(1,2)'::int4range::text,
       '[1,1)'::numrange::text,   '[1,10]'::numrange::text,
       '[2020-01-01,infinity]'::daterange::text,
       '[-infinity,2020-01-01]'::daterange::text;
SELECT '{[1,5),[5,10)}'::int4multirange::text, '{[5,10),[1,5)}'::int4multirange::text,
       '{[1,1),[1,10)}'::int4multirange::text, '{[1,5),[6,10)}'::int4multirange::text,
       '{[1,5],[6,10)}'::int4multirange::text, '{[1,5),[6,10)}'::nummultirange::text,
       '{[1,3),[2,5)}'::int4multirange::text,  '{[1,5),(5,10)}'::nummultirange::text;
SELECT '[1,9223372036854775807]'::int8range;   -- bigint out of range
SELECT '[1,2147483647]'::int4range;            -- integer out of range
SELECT '(5874897-12-31,)'::daterange;          -- date out of range
DO $$ BEGIN PERFORM '[10,1)'::int4range;
      EXCEPTION WHEN OTHERS THEN RAISE NOTICE 'out of order: %', SQLSTATE; END $$;
SQL
docker rm -f pgdt-i46
```

Every column of the first query is `t`. The second answers `[1,11)`,
`[1,10)`, `empty`, `empty`, `[1,10]`, `[2020-01-01,infinity]`,
`[-infinity,2020-01-02)`; the third `{[1,10)}`, `{[1,10)}`, `{[1,10)}`,
`{[1,5),[6,10)}`, `{[1,10)}`, `{[1,5),[6,10)}`, `{[1,5)}`,
`{[1,5),(5,10)}`. The last four statements are three errors and a `22000`
notice.
The multirange lines need v14 or later (I10).

---

## I47 — `int2vector` writes space-separated `int16`s, takes a wider input, and compares as an array of `smallint`

**Claim.** Four statements about the one `pg_catalog` type whose text form is a
container and whose name is not spelled like one:

- **`int2vectorout` writes each element's decimal spelling separated by a
  single space, and nothing else.** No wrapper, no quoting, no escaping, and
  the **empty string** for a zero-element vector. An element is `pg_itoa`'s
  output, so it never carries a `+`, a leading zero or a `-0`.
- **There is no NULL element.** The struct sets `dataoffset = 0` — the comment
  in `int2vectorin` says *never any nulls* — so a value of this type cannot
  hold one and the output form needs no spelling for one.
- **`int2vectorin` accepts a strict superset of that.** Before each element it
  skips any run of `isspace`; the element itself goes to `strtol` base 10, so a
  leading `+` and leading zeros are taken; the result is refused with `22003`
  outside `SHRT_MIN`…`SHRT_MAX`; and the byte *after* a number must be a space
  or the terminator, so `1\t2` is `22P02` while `\t1 2` is accepted.
- **The type names no operator or cast of its own, and its comparisons resolve
  through `anyarray`.** `pg_operator` and `pg_cast` have zero rows mentioning
  it; `typlen = -1` with `typelem = int2` is what makes `get_element_type`
  answer, so `<` resolves to `array_lt` and `=` to `array_eq` — I45's
  comparison, over `smallint` elements. `int2vectorin` sets `ndim = 1`,
  `dim1 = n` and `lbound1 = 0` unconditionally, the empty vector included, so
  `array_cmp`'s dimension and lower-bound tie-breaks are constant between two
  values of this type and only the elements and the element *count* can decide.

**Proof.** `src/backend/utils/adt/int.c` (v18.6, unchanged in shape since
v13). `int2vectorout`:

```c
	/* assumes sign, 5 digits, ' ' */
	rp = result = (char *) palloc(nnums * 7 + 1);
	for (num = 0; num < nnums; num++)
	{
		if (num != 0)
			*rp++ = ' ';
		rp += pg_itoa(int2Array->values[num], rp);
	}
```

`int2vectorin`'s loop is the input half, and its three refusals are the three
`ereturn`s:

```c
		while (*intString && isspace((unsigned char) *intString))
			intString++;
		if (*intString == '\0')
			break;
		...
		l = strtol(intString, &endp, 10);
		if (intString == endp)
			ereturn(... ERRCODE_INVALID_TEXT_REPRESENTATION ...
		if (errno == ERANGE || l < SHRT_MIN || l > SHRT_MAX)
			ereturn(... ERRCODE_NUMERIC_VALUE_OUT_OF_RANGE ...
		if (*endp && *endp != ' ')
			ereturn(... ERRCODE_INVALID_TEXT_REPRESENTATION ...
```

and its tail is the shape claim:

```c
	result->ndim = 1;
	result->dataoffset = 0;		/* never any nulls */
	result->elemtype = INT2OID;
	result->dim1 = n;
	result->lbound1 = 0;
```

`src/include/catalog/pg_type.dat` carries the polymorphism's premise —
`typname => 'int2vector', typlen => '-1', ..., typelem => 'int2'` — and
`array_lt`/`array_eq` are declared over `anyarray` in `pg_operator.dat`.

**Observed.** `fixtures/<13-18>/oracle/` carries all four claims as committed
answers: `literals.tsv` has the empty vector's `output` as the empty string,
`  1   2  ` canonicalizing to `1 2` and `+1 01` to `1 1`, and `32768`,
`1,2`, `1\t2` and `{1,2}` as `E22003`/`E22P02`; `comparisons.tsv` has
`'2' < '10'` true — element-wise, where a byte comparison of the same two
strings is false — and `'1 2' < '1 2 3'` true, which is the element *count*
deciding after an equal prefix. `fixtures/<13-18>/types/default.sql`'s
`public.t_int2vector` carries the output form in real `pg_dump` bytes,
including the empty field beside a `\N`.

**Scope limit.** `int2vector` only. **`oidvector` shares every one of these
properties** — same shape, same `anyarray` resolution, `oidvectorout` writing
space-separated `Oid`s — and is not covered here because nothing maps it: the
ADBC floor answers `arrow.opaque` for it, so it sits in the opaque tail
(`decisions.md`, "D38"), and no committed fixture or oracle case exercises
it.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source);
observed in the committed oracle and the `types` fixture at all six, and the
probe below run against 16.15.

**Relied on by:** [`decisions.md`](decisions.md), "Type resolution and decoders" (the
`List<Int16>` mapping and `NestedPlan::Int2Vector`), "D45"
(`value/nested/output.rs`'s `decode_int2vector`/`render_int2vector`, `value/nested/input/int2vector.rs`'s `Int2VectorWalk::byte`, the walk `parse_int2vector` collects) and
"D55" (`NestedCompare::Int2Vector`, and the
constant `dims`/`lower_bounds` `nested_key` builds and `order_int2vector` reads).

**Re-verify.** Read the two functions:

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
sed -n '/^int2vectorin/,/^}/p'  src/backend/utils/adt/int.c
sed -n '/^int2vectorout/,/^}/p' src/backend/utils/adt/int.c
grep -n -A6 "typname => 'int2vector'" src/include/catalog/pg_type.dat
```

And ask a server:

```sh
docker run -d --name pgdt-i47 -e POSTGRES_HOST_AUTH_METHOD=trust docker.io/library/postgres:<N>-trixie
docker exec -i pgdt-i47 psql -qtA -U postgres <<'SQL'
SELECT 'ops', count(*) FROM pg_operator WHERE 'int2vector'::regtype IN (oprleft, oprright);
SELECT 'casts', count(*) FROM pg_cast WHERE 'int2vector'::regtype IN (castsource, casttarget);
SELECT 'type', typcategory, typelem::regtype::text, typlen FROM pg_type WHERE typname='int2vector';
SELECT 'out', quote_literal(v::text)
  FROM (VALUES ('1 2 3'::int2vector), (''), ('0'), ('-32768 32767')) t(v);
SELECT 'in', quote_literal('  +1   02  '::int2vector::text);
SELECT 'dims', array_dims('1 2 3'::int2vector::int2[]);
CREATE TEMP TABLE v (a int2vector, b int2vector);
INSERT INTO v VALUES ('2','10'), ('1 2','1 2 3'), ('','0');
SELECT 'cmp', a::text, b::text, a<b, a=b FROM v;
DO $$ BEGIN PERFORM E'1\t2'::int2vector;
      EXCEPTION WHEN OTHERS THEN RAISE NOTICE 'tab between: %', SQLSTATE; END $$;
DO $$ BEGIN PERFORM '32768'::int2vector;
      EXCEPTION WHEN OTHERS THEN RAISE NOTICE 'range: %', SQLSTATE; END $$;
DO $$ BEGIN PERFORM '{1,2}'::int2vector;
      EXCEPTION WHEN OTHERS THEN RAISE NOTICE 'braces: %', SQLSTATE; END $$;
SQL
docker rm -f pgdt-i47
```

`ops` and `casts` are both `0`; `type` is `A|smallint|-1`; the four `out` rows
are `'1 2 3'`, `''`, `'0'` and `'-32768 32767'`; `in` is `'1 2'`; `dims` is
`[0:2]`; all three `cmp` rows answer `t|f`; and the three notices are `22P02`,
`22003` and `22P02`.

---

## I48 — A `timestamptz` is written in its session's one zone, so within a table its text is a function of its instant

**Claim.** Every `timestamptz` value one `pg_dump` connection writes is
rendered in that connection's `TimeZone`, which nothing `pg_dump` runs
changes. The ISO text carries the wall-clock time in that zone and the zone's
offset at that instant, so the text fixes the instant and the instant, in one
zone, fixes the text: **two values of one table are one text exactly when they
are one instant**, however each was written in. Only the offsets vary with the
zone's own rules (DST), never with how a value was entered.

**Proof.** `timestamptz_out` in `src/backend/utils/adt/timestamp.c` calls
`timestamp2tm(dt, &tz, tm, &fsec, &tzn, NULL)`, and `timestamp2tm` takes a
`NULL` zone to mean `session_timezone`; `EncodeDateTime` then writes the
fields and `EncodeTimezone` the offset — hours, then minutes and seconds
wherever they are not zero. `pg_dump`'s `setup_connection` pins `DATESTYLE`,
`INTERVALSTYLE` and `extra_float_digits` and never `TimeZone` (I4), and no
source file of `src/bin/pg_dump/` sets one: the word appears only in
`pg_backup_archiver.c`'s comment on reading an archive's own creation date.
The infinities have one spelling each (I34).

**Observed.** `fixtures/<13–18>/statistics/*.sql`'s `public.spans.stamp` is
inserted from `2026-01-01 00:00:00+00` and `2026-01-01 05:00:00+05`, one
instant, and `2026-07-01 12:00:00-07`: every major writes two texts, the first
two as `2026-01-01 00:00:00+00` (`crates/pgdt-mapping/tests/statistics_fixture.rs`
asserts the count).

**Scope limit.** **Per connection, so per database.** `pg_dumpall` runs one
`pg_dump` a database, and an `ALTER DATABASE … SET timezone` makes two
databases' zones differ — which no table spans. A directory-format dump's
workers each open a connection, set up alike from one environment; a
`timezone` set on the role or database between two of them opening is outside
this claim. A zone whose offset has seconds (`LMT`) is still one text an
instant.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 — all six
carry `timestamptz_out`'s `timestamp2tm(..., NULL)` call and
`timestamp2tm`'s `session_timezone` fallback, and none sets a time zone in
`src/bin/pg_dump/`; observed in the `statistics` fixture at all six.

**Relied on by:** [`decisions.md`](decisions.md), "D89" — a distinct count
read off a `timestamptz` column's dictionary is its distinct instants, and so
its distinct Arrow values (`summary.rs`, `ColumnSummary::distinct`).

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^timestamptz_out\(PG_FUNCTION_ARGS\)/,/^}/' src/backend/utils/adt/timestamp.c | grep -n timestamp2tm
awk '/^timestamp2tm\(/,/^}/' src/backend/utils/adt/timestamp.c | grep -n session_timezone
grep -rniE 'SET +(TIME +ZONE|timezone)|PGTZ' src/bin/pg_dump/*.c
```

The first two print one line each; the third prints nothing.

## I49 — A `timestamp` is an `int64` of microseconds from 2000-01-01, and every value the server admits fits one

**Claim.** `timestamp` and `timestamptz` are stored as a signed 64-bit count
of microseconds from PostgreSQL's epoch, `2000-01-01 00:00:00` (UTC for
`timestamptz`), and every finite value the server accepts lies in
`[MIN_TIMESTAMP, END_TIMESTAMP)` of that count — `4714-11-24 00:00:00 BC` to
`294276-12-31 23:59:59.999999`. So a key of `i64` microseconds from that epoch
orders every finite value a dump can hold, where one counted from 1970, as
Arrow's `Timestamp(Microsecond)` counts, overflows over the last three decades
PostgreSQL admits. The infinities are `int64`'s two extremes, spelled apart
(I34).

**Proof.** `src/include/datatype/timestamp.h`: `typedef int64 Timestamp;`,
`typedef int64 TimestampTz;`, `POSTGRES_EPOCH_JDATE` `== date2j(2000, 1, 1)`,
`MIN_TIMESTAMP` and `END_TIMESTAMP` defined as the day bounds less
`POSTGRES_EPOCH_JDATE` times `USECS_PER_DAY`, and `IS_VALID_TIMESTAMP(t)` as
`MIN_TIMESTAMP <= t && t < END_TIMESTAMP`. `tm2timestamp` in
`src/backend/utils/adt/timestamp.c` subtracts `POSTGRES_EPOCH_JDATE` and
fails where `!IS_VALID_TIMESTAMP`, and `timestamp_in` and `timestamptz_in`
raise `timestamp out of range` on that failure, so no stored value lies
outside it.

**Observed.** `fixtures/<13–18>/types/default.sql`'s `t_timestamp` `id` 7
and `t_extremes`' timestamps hold `294276-12-31 23:59:59.999999`, and
`crates/pgdt-query/tests/ordering.rs`,
`a_timestamp_past_i64_is_ordered_by_the_refuse_mode_s_filter`, orders it.

**Scope limit.** Integer datetimes, which every supported major is built
with unconditionally: `src/include/c.h` defines `HAVE_INT64_TIMESTAMP` for
backward compatibility with no alternative left to select.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 — all six
carry both typedefs and the same two limits.

**Relied on by:** [`decisions.md`](decisions.md), "D97" and "D99" — a
timestamp's comparison key (`key/order.rs`, `order_key`, through
`value::datetime::timestamp_postgres_micros`), so every value's view bounds such a
value and the refuse mode's filter orders it.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -nE 'typedef int64 Timestamp(Tz)?;|^#define (MIN|END)_TIMESTAMP|^#define POSTGRES_EPOCH_JDATE' src/include/datatype/timestamp.h
awk '/^tm2timestamp\(/,/^}/' src/backend/utils/adt/timestamp.c | grep -n 'POSTGRES_EPOCH_JDATE\|IS_VALID_TIMESTAMP'
```

The first prints five lines, `MIN_TIMESTAMP` `-211813488000000000` and
`END_TIMESTAMP` `9223371331200000000`; the second two.

---

## I50 — A plain dump states `standard_conforming_strings` before its first literal, and a literal it writes under `off` lexes alike under `on`

**Claim.** Plain-format `pg_dump` output writes
`SET standard_conforming_strings = on;` or `= off;` on a line of its own,
carrying the dumped session's setting, ahead of every statement that can hold
a literal, and again after each `\connect` it writes; `pg_dumpall` writes the
same line in its own header. Every literal `pg_dump` writes, and every one the
server's deparser hands it, doubles each `'` and, under `off`, each backslash,
and neither uses `E''` — so under `off` a literal ends at the same byte whether
a backslash is read as escaping or not, while under `on` only `on` reads it
right. A lexer that has not seen the line is therefore right to assume `on`.

**Proof.** `_doSetFixedOutputState()` in `pg_backup_archiver.c` prints
`"SET standard_conforming_strings = %s;\n"` from `AH->public.std_strings`, which
`pg_dump.c` takes from the connection's `standard_conforming_strings` parameter
status; `RestoreArchive()` calls it after the banner, `\restrict` and version
lines and before any entry, and `_reconnectToDB()` calls it again after each
`\connect`. `pg_dumpall.c` prints the same line, from the same parameter,
after `SET client_encoding`. `appendStringLiteral()` in
`src/fe_utils/string_utils.c` (behind `appendStringLiteralAH`) doubles a byte
where `SQL_STR_DOUBLE(c, !std_strings)`, which `src/include/c.h` defines as `'`
always and `\` when its second argument is true; `simple_quote_literal()` in
`ruleutils.c`, which deparses a constant into a view, default, constraint or
index definition, applies the same macro under the session's own setting and
says it never uses `E''`. psql lexes a plain literal as `xe` under `off` and
`xq` under `on` (`src/fe_utils/psqlscan.l`, `{xqstart}`), so the setting
governs every line after the `SET` executes.

**Observed.** Every plain fixture at all six routine versions carries
`SET standard_conforming_strings = on;`, but
`emitters/standard-conforming-strings-off.sql`, which carries `= off;`, and
`crates/pgdt-mapping/tests/scan.rs`,
`a_dollar_inside_a_literal_identifier_or_comment_opens_no_body`, reads a
hand-written `off` file whose `'it\'s $$ here'` ends where `off` says.

**Scope limit.** Text the dump did not quote itself: a hand-written file under
`off` holding `\'` in a plain literal lexes right only past its `SET` line, so
a scan resumed past it lexes right only under the setting stated there, which
`Scanner::resume` takes from its caller: the map's frontier for the mapping
pass's resume (D176), a run's tag for a reader resuming in it (D179), a run
piece's entry for a piece entered inside a run (`Scanner::enter_run`), the
entries before for an archive's definition (I107), the scanner's own where a
chunked scanner skips bytes read elsewhere, and `on` for a reader of `COPY`
rows alone.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 — all six
print both lines, call `_doSetFixedOutputState(AH)` at the same three sites and
quote with the same two macro calls.

**Relied on by:** [`decisions.md`](decisions.md), "D23" — the lexer outside a
`COPY` block (`crates/pgdt-dump/src/lex.rs`), which the scanner's and each
`INSERT` run reader's `StatementScan` read the setting into, "D176" — the setting the
map records at its frontier, and "D179" — the setting a run's tag records.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'SET standard_conforming_strings = %s;' src/bin/pg_dump/pg_backup_archiver.c src/bin/pg_dump/pg_dumpall.c
grep -c '_doSetFixedOutputState(AH);' src/bin/pg_dump/pg_backup_archiver.c
grep -n 'SQL_STR_DOUBLE(c, !std_strings)' src/fe_utils/string_utils.c
grep -n 'SQL_STR_DOUBLE(ch, !standard_conforming_strings)\|never use E' src/backend/utils/adt/ruleutils.c
```

The first prints two lines, the second `3`, the third one and the fourth two.

---

## I51 — A typmod'd `numeric` is written with exactly `max(s, 0)` fractional digits, holds at most `p` digits unscaled, and at a negative scale zero is `0`

**Claim.** A value of a `numeric(p,s)` column is written by `numeric_out`
with exactly `s` digits after a decimal point where `s > 0`, and with none
where `s <= 0`. At a negative scale (PostgreSQL 15 and later) every value is
a multiple of `10^-s`, so every value but zero ends in at least `-s` zeros,
and zero is written `0`, never with the scale's zeros, and never `-0`. A
decoder that divides the scale's zeros out of a digit string must therefore
take a short all-zero one as zero. Every value, unscaled at `s`, has at
most `p` digits, so a scale past the precision (PostgreSQL 15 and later)
holds only values below `10^(p-s)`, written with leading fractional zeros.
A field `COPY` reads into one is rounded to `s` places, half away from zero,
before that bound is checked, so the rounding can carry it past.

**Proof.** `apply_typmod()` in `src/backend/utils/adt/numeric.c` calls
`round_var(var, scale)`, which sets `var->dscale` to the scale and rounds the
value to it — on the magnitude, rounding up where the first digit dropped
is 5 or more ("first extra digit is >= 5") — then clamps a negative `dscale`
to 0 (v15 onward; v13 and v14's
`numerictypmodin` refuses a scale outside `0..precision`). `numeric_out`
prints a finite value with `get_str_from_var`, which writes the integer
digits — `0` alone where there are none — and then exactly `dscale`
fractional digits; `round_var` makes a zero result positive. After rounding,
`apply_typmod` raises *numeric field overflow* for a value whose integer
digits exceed `maxdigits = precision - scale`, so a value's magnitude is
below `10^(p-s)`.

**Observed.** On the koji replica, v16.15, `COPY … FROM stdin` into
`numeric(10,2)`, `numeric(2,5)`, `numeric(3,-2)` and `numeric(100,2)` stores
`1.005`, `0.000125`, `1250` and `1.005` as `1.01`, `0.00013`, `1300` and
`1.01`, `-0.004` and `-0.005` at scale 2 as `0.00` and `-0.01`, and refuses
`99999999.995` in `numeric(10,2)`, the rounding carrying it past the
precision; and
`copy (select 0::numeric(3,-2), (-0.0)::numeric(3,-2), 1234::numeric(5,-2), 0::numeric(40,-5)) to stdout`
writes `0	0	1200	0`; `0.00012::numeric(2,5)` writes `0.00012`,
`0::numeric(2,5)` writes `0.00000`, and `5e-200::numeric(1,200)` writes 199
zeros after the point, then `5`. No fixture holds a negative-scale column;
`crates/pgdt-query/tests/decode.rs`,
`a_negative_scale_zero_reads_as_zero_in_every_mode`, reads a hand-built one,
and `a_scale_past_the_precision_or_arrows_reach_reads_every_value` one past
the precision.

**Scope limit.** `NaN` bypasses the typmod and is spelled `NaN` (I34).

**Verified against:** v15.19, v16.15, v17.11, v18.6 for the negative-scale clamp;
v13.23 and v14.24 refuse a negative scale at `numerictypmodin`; the
`maxdigits` check at all six.

**Relied on by:** `decode::typmod_unscaled_digits` and `value::numeric::typmod_round`,
which put a field through its typmod, rounding half away from zero and
refusing past the precision; `decode::decimal_unscaled_digits`, which takes a filter literal to an
unscaled integer at the column's scale exactly, and `decode::render_decimal`,
which takes one back to text; `pgtype::map_numeric`, which widens the precision to a
scale past it, and `pgtype::NestedPlan::Decimal`, which carries the precision
that widening loses.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^apply_typmod\(/,/^}/' src/backend/utils/adt/numeric.c | grep -n 'round_var(var, scale)\|dscale < 0\|dscale = 0\|maxdigits = precision - scale'
grep -n 'scale %d must be between' src/backend/utils/adt/numeric.c
```

The first prints four lines from v15 on; the second names `%d and %d`
(-1000 and 1000) from v15 on, and `0 and precision %d` before.

---

## I52 — `pg_dump` 18 writes a `--binary-upgrade` inherited not-null fix-up by column number only against an older server

**Claim.** Under `--binary-upgrade`, `pg_dump` 18 resets an inherited
not-null constraint's `conislocal` by name, `… contype = 'n' AND conrelid =
… AND conname IN (…)`, and writes the by-number form, `… AND conkey IN
('{<attnum>}')`, only for a constraint whose name it holds as empty — which
it does only when the server it dumps is older than 18. A fixture, taken
from a server of its own `pg_dump`'s major (D69), never holds the second.

**Proof.** `getTableAttrs`'s per-column pass in `src/bin/pg_dump/pg_dump.c`
sets `notnull_constrs[j]` to `""` for every not-null column when
`fout->remoteVersion < 180000` ("< 18 doesn't have not-null names"); from 18
on it keeps the server's name wherever `binary_upgrade && !ispartition &&
!notnull_islocal[j]`, which is every inherited not-null constraint
`dumpTableSchema`'s fix-up visits. `dumpTableSchema` appends `conkey IN (` to
its `extra` buffer only in the branch for `notnull_constrs[j][0] == '\0'`.

**Scope limit.** A dump `pg_dump` 18 takes of a 13–17 server holds it; the
generator takes none (`scripts/generate_fixtures.py`, `ROUTINE_VERSIONS`).

**Verified against:** v18.6. Majors 13–17 write neither form's `contype =
'n'`.

**Relied on by:** `scripts/emitter_register.py`'s exemption of the literal,
`EXEMPTIONS`.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n "doesn't have not-null names" src/bin/pg_dump/pg_dump.c
awk '/^dumpTableSchema\(/,/^}/' src/bin/pg_dump/pg_dump.c | grep -n "conkey IN (\|notnull_constrs\[j\]\[0\] != '\\\\0'"
```

The first prints one line; the second prints the branch test and, below it,
the `conkey IN (` append.

## I53 — A `CREATE TABLE` element opening with a reserved keyword is no column, and only `EXCLUDE` among a constraint's opening words is unreserved

**Claim.** In a `CREATE TABLE` list, a column definition opens with its name,
a `ColId`, which is an identifier, an unreserved keyword or a column-name
keyword; a table constraint opens with `CONSTRAINT`, `CHECK`, `UNIQUE`,
`PRIMARY`, `FOREIGN`, `EXCLUDE` or, from 18, `NOT` (`NOT NULL <column>`), and a
`LIKE` clause with `LIKE`. All of these but `EXCLUDE` are reserved (`LIKE` a
type-or-function-name keyword), so none can be a column's name written bare,
and `pg_dump` quotes a column so named. `EXCLUDE` is unreserved, so `exclude`
is a column `pg_dump` writes bare; as a constraint it is followed by `USING`,
which is reserved, or by `(`, which opens no type.

**Proof.** `src/backend/parser/gram.y`: `TableElement` is `columnDef |
TableLikeClause | TableConstraint`, `columnDef` opens with `ColId`, and `ColId`
is `IDENT | unreserved_keyword | col_name_keyword`; `ConstraintElem`'s arms
open `CHECK`, `UNIQUE`, `PRIMARY KEY`, `EXCLUDE access_method_clause '('`,
`FOREIGN KEY` and, at 18, `NOT NULL_P ColId`. `src/include/parser/kwlist.h`
gives each word's category. `fmtIdEnc` in `src/fe_utils/string_utils.c` quotes
any keyword whose category is not `UNRESERVED_KEYWORD`. `dumpTableSchema` at
18 writes `NOT NULL %s`, after `CONSTRAINT %s ` for a named one, as list
elements for an inherited column carrying a local not-null constraint; from
18.7 the name goes through `fmtId`, and 18.0 to 18.6 write it bare.

**Scope limit.** The `CREATE TABLE` list only; a composite's attribute list
holds no constraint.

**Verified against:** v13.23, v18.6 and v18.7 (categories and `ColId` identical);
`fixtures/18/emitters/default.sql`'s `emitters.child` holds `NOT NULL label`.

**Relied on by:** `ddl/table.rs`'s `parse_table_element`.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -E '^PG_KEYWORD\("(constraint|check|unique|primary|foreign|exclude|like|not|using)"' src/include/parser/kwlist.h
grep -n "^ColId:" -A3 src/backend/parser/gram.y
awk '/^ConstraintElem:/,/^\t\t;/' src/backend/parser/gram.y | grep -E "^\t\t\t(\| )?[A-Z]" | cut -c1-40
```

The first prints `exclude` alone as `UNRESERVED_KEYWORD`; the third prints
`ConstraintElem`'s arms, the first being `CHECK`, and none opening with a word
the claim does not name.

---

## I54 — A table is written `CREATE TABLE`, `CREATE UNLOGGED TABLE` or `CREATE FOREIGN TABLE`, its list and `INHERITS` alike in each

**Claim.** `dumpTableSchema` opens every table's definition with `CREATE
%s%s %s`: `UNLOGGED ` or nothing, then `TABLE` or `FOREIGN TABLE`, then the
name. Whatever follows — `OF`, the column list, `INHERITS` — is written the
same for all three; a foreign table adds `SERVER <name>` and its `OPTIONS`
after them. No foreign table is unlogged, and from 18 a partitioned table is
never written `UNLOGGED`.

**Proof.** `src/bin/pg_dump/pg_dump.c`, `dumpTableSchema`: the
`RELKIND_FOREIGN_TABLE` arm sets `reltypename = "FOREIGN TABLE"` and the
default arm `"TABLE"`, and one `appendPQExpBuffer(q, "CREATE %s%s %s", …)`
writes `"UNLOGGED "` where `relpersistence` is `RELPERSISTENCE_UNLOGGED`; the
`SERVER` clause is appended after the `INHERITS` clause.

**Scope limit.** Tables only; a sequence's `CREATE UNLOGGED SEQUENCE` and a
materialized view are other emitters.

**Verified against:** v13.23 and v18.6 (source);
`fixtures/<version>/emitters/default.sql`'s `emitters.scratch` and
`emitters.external`, and `objects/include-foreign-data.sql`'s
`objects.imported`, at all six majors.

**Relied on by:** `ddl.rs`'s `classify_create`.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'CREATE %s%s %s\|reltypename = "FOREIGN TABLE"' src/bin/pg_dump/pg_dump.c
```

Both still print, the first inside `dumpTableSchema`.

---

## I55 — A `\connect` names its database bare, quoted, or as a connection string `dbname='…'`

**Claim.** Every `\connect` `pg_dump` writes is `appendPsqlMetaConnect`'s: a
name of `[A-Za-z0-9_.]` alone is written `\connect` and the name as `fmtId`
spells it; any other is written `\encoding SQL_ASCII`, then `\connect
-reuse-previous=on` and the connection string `dbname='<name>'` as one
identifier, the name's `'` and `\` escaped by `\` inside it and its `"`
doubled around it. `pg_dumpall` writes `\connect <name>` itself only for
`template1` and `postgres`, both bare. No name holds a newline: both refuse
one.

**Proof.** `src/fe_utils/string_utils.c`, `appendPsqlMetaConnect` and
`appendConnStrVal`, identical at 13.23 through 18.6;
`src/bin/pg_dump/pg_backup_archiver.c`'s `_reconnectToDB` is its one caller in
`pg_dump`, and `pg_dumpall.c`'s `fprintf(OPF, "\\connect %s\n\n", dbname)` is
guarded by the `template1`/`postgres` test.

**Scope limit.** What `pg_dump` and `pg_dumpall` write; a hand-written
`\connect` may carry other connection-string keys, which read as no boundary.

**Verified against:** v13.23 through v18.6 (source);
`fixtures/<version>/emitters/dumpall.sql`'s `pgdt-emitters` at all six
majors.

**Relied on by:** `ddl.rs`'s `parse_connect`.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^appendPsqlMetaConnect\(/,/^}$/' src/fe_utils/string_utils.c
awk '/^appendConnStrVal\(/,/^}$/' src/fe_utils/string_utils.c
grep -n 'appendPsqlMetaConnect\|\\\\connect' src/bin/pg_dump/*.c
```

The first two still write the forms above; the third names only
`_reconnectToDB`'s call and `pg_dumpall`'s guarded `fprintf`.

---

## I56 — A `bytea` is written `\x` and hex pairs, or in `escape` form, which never opens `\x`

**Claim.** `byteaout` writes a value in one of two forms, chosen by the
session's `bytea_output`, which `pg_dump` leaves to the server, database or
role (I4). `hex` is `\x` followed by two lowercase hex digits a byte.
`escape` writes each byte from `0x20` to `0x7E` as itself but `\`, which is
`\\`, and every other byte as `\` and three octal digits, the first `0`–`3`;
the empty value is the empty text. So a backslash in `escape` form is always
followed by a backslash or a digit, never by `x`, and **no text is a value's
spelling in both forms**: a field opening `\x` is `hex`, any other `escape`.
Each form is one spelling per value.

**Proof.** `byteaout` in `src/backend/utils/adt/varlena.c` (`bytea.c` on
master): the `BYTEA_OUTPUT_HEX` branch writes a backslash, `x` and
`hex_encode`'s lowercase pairs; the `BYTEA_OUTPUT_ESCAPE` branch writes two
backslashes for a backslash, a backslash and three `DIG`-built octal digits
for a byte below `0x20` or above `0x7e`, and the byte itself otherwise. No
`pg_dump` source sets `bytea_output`.

**Observed.** The koji replica, v16.15: `set bytea_output = escape; select
'\x005c7f41'::bytea` prints `\000\\\177A`. `fixtures/<major>/types/bytea-output-escape.sql`
holds `t_bytea` in `escape` form at all six majors.

**Scope limit.** What `byteaout` writes; `byteain` reads wider (`\101` for
`A`), which a dump never holds and a filter literal is refused for (D55).

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source;
both branches identical bar v17's overflow check).

**Relied on by:** `decode::decode_bytea`, which tells the forms apart by the
prefix; `key/equality.rs`'s `Spellings`, an equality literal rendered in both;
`gather::bounds::Canonical::of`, which puts an `escape` value's head in `hex`.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^byteaout\(/,/^}/' src/backend/utils/adt/varlena.c src/backend/utils/adt/bytea.c
grep -n 'bytea_output' src/bin/pg_dump/*.c
```

The first still prints the two branches above; the second prints nothing.

---

## I57 — A `real` or `double precision` is written in digits only when it is finite

**Claim.** `float4out` and `float8out` write an infinity as `Infinity` or
`-Infinity` and a NaN as `NaN`, and every other value in digits. At
`extra_float_digits` above zero the digits are the shortest that read back
exactly (I14); at zero or below they are `%.<n>g` with `n` = `FLT_DIG` or
`DBL_DIG` plus the setting, bounded below at one, which `pg_dump
--extra-float-digits` reaches down to `-15`. That rounding can carry the
largest finite value past it — `DBL_MAX` is `1.79769313486232e+308` at
fifteen digits, `FLT_MAX` `3.403e+38` at four — so **a spelling in digits that
overflows the type is that largest value of its sign**, the nearest finite
value to the text.

**Proof.** `float4out` and `float8out_internal` in
`src/backend/utils/adt/float.c` call `pg_strfromd(ascii, 32, ndig, num)` with
`ndig = FLT_DIG/DBL_DIG + extra_float_digits` when the setting is not above
zero; `pg_strfromd` in `src/port/snprintf.c` clamps the precision to `[1,
32]`, writes `NaN` for a NaN and `Infinity` for an infinity, signed, and
formats anything else with `%g`'s rule. `pg_dump.c` bounds
`--extra-float-digits` to `-15..3`.

**Observed.** `fixtures/<major>/types/extra-float-digits-0.sql`'s
`t_extremes.v_double` holds `1.79769313486232e+308` beside `Infinity` at all
six majors, and the value oracle reads the first as `DBL_MAX`'s bits.

**Scope limit.** What `*_out` writes. `float8in` refuses the overflowing
spelling as out of range — on a quoted literal and an unquoted constant alike,
`numeric_float8` going through it — so the table's `COPY` fails and a restore
loses all its rows. The value is reachable only by an explicit
`--extra-float-digits` of zero or below, `pg_dump` otherwise setting `3`. pgdt
refuses it as the server does (I59), field and literal alike (`roadmap.md`, "A
literal is guaranteed in `*_out`'s form and never read past `*_in`'s").

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** the `types` fixtures' `pgdt_fixtures::REFUSED_FIELDS` row, which
holds that a data-level parse of a `pg_dump` output fails on the spelling
`value::float::float_in` refuses (I59) — no decoder reading it as a value but under
`ignore`.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'pg_strfromd(ascii, 32, ndig, num)' src/backend/utils/adt/float.c
awk '/^pg_strfromd\(/,/^}/' src/port/snprintf.c | grep -n 'Infinity\|NaN\|precision'
grep -n 'extra.float.digits' src/bin/pg_dump/pg_dump.c
```

The first prints both output functions; the second the two special spellings
and the `[1, 32]` clamp; the third the `-15..3` bound.

---

## I58 — One `pg_dump` invocation `\connect`s only the database it dumps, and only ahead of its first data entry

**Claim.** Under `--create`, a plain-format `pg_dump` writes `\connect
<database>` after its `DATABASE` entry and again after its `DATABASE
PROPERTIES` entry, when it has one — a setting, a template flag, any
`--binary-upgrade` — and both name the database being dumped. Both entries
are the archive's first after the encoding, `standard_conforming_strings` and
`search_path` ones, so **every `\connect` one invocation writes precedes all
its data**, and a second one names the database the first did. A `\connect`
to another database, or one following data, belongs to another invocation.

**Proof.** `RestoreArchive()` in `src/bin/pg_dump/pg_backup_archiver.c`
calls `_reconnectToDB(AH, te->tag)` for an entry whose `desc` is `DATABASE`
or `DATABASE PROPERTIES` and for nothing else, and `_reconnectToDB` is
`appendPsqlMetaConnect`'s one caller there (I55). `dumpDatabase()` in
`pg_dump.c` makes both entries with `.tag = datname` in `SECTION_PRE_DATA`,
and `main()` calls it ahead of every `dumpDumpableObject`, so both precede
every `TABLE DATA` entry in the archive's order and in its main restore pass.

**Observed.** `fixtures/<major>/emitters/dumpall-binary-upgrade.sql`
reconnects to each `--create` database, and `emitters/dumpall-clean.sql` to
`template1`, at all six majors, each before that database's first `COPY`.

**Scope limit.** One invocation's output. `pg_dumpall` concatenates one per
database, each invocation's output opening with its own version-header pair
(I9), and writes `\connect template1` and `\connect postgres` itself ahead of
those two's, unless `--clean` makes them `--create` invocations too; a hand
concatenation of two dumps of one database names it twice across two
invocations.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `ddl::dump_metadata_from_spans`, which continues the
current database at a `\connect` naming it when no header pair is staged and
no block has been read, and folds into each database the `CREATE DATABASE`
ahead of the `\connect` opening it, and `ddl::Invocations`, which follows the
first alike (`decisions.md`, "D328").

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"/src/bin/pg_dump
grep -n '_reconnectToDB(AH, te->tag)\|object_is_db\|desc, "DATABASE' pg_backup_archiver.c
grep -n '"DATABASE PROPERTIES"' -B4 -A2 pg_dump.c | grep 'tag\|section'
grep -n 'outputCreateDB)' -A5 pg_dump.c
```

The first prints one `_reconnectToDB` call, under the `DATABASE` and
`DATABASE PROPERTIES` tests directly or through `object_is_db`; the second
`.tag = datname` and `SECTION_PRE_DATA`; the third `dumpDatabase(fout)` ahead
of the `dumpDumpableObject` loop.

---

## I59 — `float4in` and `float8in` refuse a value past the type's range, and read a subnormal

**Claim.** A `real` or `double precision` input whose correctly rounded value
is an infinity while it is spelled in digits, or zero while a digit of it is
not, is refused as out of range — `1e400`, `1e-400`, I57's
`1.79769313486232e+308` as `double precision` and `3.403e+38` as `real`. A
value that rounds to a subnormal is read as it, and so is a zero spelled in
zeros, whatever its exponent. `Infinity`, `inf` and `NaN` are words, not
digits, and are read.

**Proof.** `float4in_internal` and `float8in_internal` in
`src/backend/utils/adt/float.c` call `strtof` and `strtod`, and on `ERANGE`
raise "is out of range for type real" or "double precision" when the result is
`0.0` or at least `HUGE_VALF`/`HUGE_VAL` in magnitude, and keep it otherwise —
the subnormal case, for which glibc sets `ERANGE` too. glibc rounds correctly
to the type in the current rounding mode, and sets `ERANGE` on a zero only when
the text was not one.

**Observed.** `fixtures/<major>/oracle/literals.tsv` refuses `1e400`,
`1e-400` and `1.79769313486232e+308` as `double precision` and `1e400`,
`1e-400` and `3.403e+38` as `real`, `E22003`, and reads `1e-310` and `1e-45`
respectively, at all six majors.

**Scope limit.** The rounding is the C library's; on glibc it is correct, which
is what lets a correctly rounding parser tell the same values apart. A
platform whose `strtod` does not set `ERANGE` on underflow reads the zero.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `value::float::float_in`, which refuses a field or a filter
literal of either type on the same two conditions, a parse keying the field
failing on it.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'val == 0.0 ||\|HUGE_VAL\|is out of range for type \(real\|double\)' src/backend/utils/adt/float.c
```

It prints the `0.0` and `HUGE_VAL` tests of both input functions beside their
two messages.

---

## I60 — `int2in`, `int4in` and `int8in` refuse a value past the type's width

**Claim.** A `smallint`, `integer` or `bigint` input whose value lies outside
the type's two's-complement range — `32768` or `-32769` as `smallint`,
`2147483648` as `integer`, `9223372036854775808` as `bigint` — is refused as
out of range, `22003`. Every value inside it is read, a leading `+` and
leading zeros included.

**Proof.** `int2in`, `int4in` and `int8in` (`src/backend/utils/adt/int.c`,
`int8.c`) call `pg_strtoint16`, `pg_strtoint32` and `pg_strtoint64`
(`src/backend/utils/adt/numutils.c`; `scanint8` in `int8.c` for `bigint`
before v15), each accumulating the digits and raising "value \"%s\" is out of
range for type smallint", "integer" or "bigint" once they pass the width.

**Observed.** `fixtures/<major>/oracle/literals.tsv` refuses `32768` as
`smallint`, `2147483648` as `integer` and `9223372036854775808` as `bigint`,
`E22003`, at all six majors; the koji replica (PG16) refuses `-32769`,
`-2147483649`, `-9223372036854775809`, `'{1,70000}'::smallint[]` and
`'[1,2147483648)'::int4range`, and reads `+0032767` as `32767`.

**Scope limit.** The width only. What else each function reads — a blank
around the number, an underscore between digits and a `0x`, `0o` or `0b`
prefix from v16 — is a spelling, not a range (I80).

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `value::int::int_in`, which refuses a field or a filter
literal of any of the three types past its column's width, a parse keying the
field failing on it.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n -A1 'is out of range for type %s' src/backend/utils/adt/numutils.c src/backend/utils/adt/int8.c
```

It prints each out-of-range message beside the type it names: `smallint`,
`integer` and `bigint` all appear.

---

## I61 — `date_in`, `time_in`, `timetz_in` and the timestamp inputs refuse a part, or a value, past `datetime.c`'s bounds

**Claim.** Each of the five refuses, `22008` or `22009`: a date whose year is
zero (with or without `BC`), whose month is outside 1–12, or whose day is
outside 1 to its month's length in the proleptic Gregorian calendar, 1 BC
leap; a time of day whose minute passes 59 or second 60, or whose whole
passes `24:00:00`; a numeric zone whose hour passes 15 or minute or second 59;
a `date` outside `4714-11-24 BC` to `5874897-12-31`; and a timestamp whose
instant, the zone applied, lies outside I49's range. `23:59:60` and
`24:00:00` are read, a timestamp's carrying into the next day.

**Proof.** `src/backend/utils/adt/datetime.c`: `ValidateDate` refuses the year,
month and day (`day_tab[isleap(tm->tm_year)]`); `DecodeTime`
(`DecodeTimeCommon` from v16) refuses the minute and second, and
`DecodeDateTime` and `DecodeTimeOnly` call `time_overflows`
(`src/backend/utils/adt/date.c`) after it, refusing an hour past 24 and a whole
past `USECS_PER_DAY`; `DecodeTimezone` refuses the zone past
`MAX_TZDISP_HOUR`. `date_in` raises `date out of range` past
`IS_VALID_JULIAN` and `IS_VALID_DATE`, and `tm2timestamp`
(`src/backend/utils/adt/timestamp.c`) fails past `IS_VALID_TIMESTAMP` after
`dt2local` has applied the zone (`src/include/datatype/timestamp.h` for the
limits). `ParseDateTime` splits a field at a sign, which opens a zone, so
`12:-5:00` is 12:00 at zone `-5`, not a negative minute.

**Observed.** The koji replica (PG16) refuses `2020-02-30`, `2019-02-29`,
`2020-13-01`, `0000-01-01`, `4714-11-23 BC` and `5874898-01-01` as `date`;
`12:60:00`, `12:05:61`, `24:00:00.000001` and `23:59:60.5` as `time`;
`12:00:00+16`, `+05:60` and `+05:30:60` as `timetz`; `2020-01-01 24:00:01`,
`4714-11-23 23:59:59.999999 BC` and `294277-01-01 00:00:00` as `timestamp`; and
`4714-11-24 00:00:00+01 BC` and `294276-12-31 23:00:00-02` as `timestamptz`.
It reads `4714-11-23 23:00:00-02 BC` as a `timestamptz`, `23:59:60` as
`24:00:00`, and `12:-5:00` as `12:00:00` (`time`) and `12:00:00-05`
(`timetz`). `fixtures/<major>/oracle/literals.tsv` refuses `2024-13-01`,
`25:00:00` and `294277-01-01 00:00:00` at all six majors.

**Scope limit.** The bounds of the ISO form `pg_dump` writes under `DateStyle
= ISO` (I4). The other spellings each function reads — a textual month, a
two-digit year read by `DateOrder`, a day of the year, a run-together zone, a
named zone — are spellings, not bounds.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `value::datetime::civil_days`, `value::datetime::date_days`,
`value::datetime::parse_time_of_day`, `value::datetime::extract_offset` and
`value::datetime::timestamp_micros_wide`, which refuse a filter literal of any of the
five types so spelled, and a field where `value::datetime::grammar::datetime_reads` reads
it at no major too (I83), a parse keying the field failing on it.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'tm_mday > day_tab\[isleap\|hr > MAX_TZDISP_HOUR\|min >= MINS_PER_HOUR\|sec >= SECS_PER_MINUTE\|time_overflows(tm->' src/backend/utils/adt/datetime.c
grep -n -A3 '^time_overflows' src/backend/utils/adt/date.c
grep -n '^#define \(MAX_TZDISP_HOUR\|DATE_END_JULIAN\|MIN_TIMESTAMP\|END_TIMESTAMP\)' src/include/datatype/timestamp.h
```

The first prints the day check, the three zone checks and the two
`time_overflows` calls; the second its hour, minute and second bounds; the
third the four limits, `15`, `2147483494`, `-211813488000000000` and
`9223371331200000000`.

---

## I62 — `interval_in` refuses a minute or second past its bound, a count past `int32`, a time past `int64` microseconds and a unit given twice

**Claim.** `interval_in` refuses, `22007`, `22008` or `22015`: a time part whose
minute passes 59 or second 60; a year, month or day count outside `int32`,
and years times twelve plus months outside it; a time part whose magnitude
passes `int64` microseconds, `2562047788:00:54.775807`; and a unit written
twice, `1 day 1 day` or `1 mon 1 mons`. `00:59:60` is read as `01:00:00`.
The units may come in any order.

**Proof.** `src/backend/utils/adt/datetime.c`: `DecodeTime` (`DecodeTimeCommon`
from v16) refuses the minute and second; `DecodeInterval` refuses a unit whose
`tmask` its `fmask` already holds, and from v15 `AdjustYears`, `AdjustMonths`
and `AdjustDays` refuse a count past `int32` and `DecodeTimeForInterval` a
time past `int64` by `int64_multiply_add`. `itmin2interval`
(`tm2interval` before v15, `src/backend/utils/adt/timestamp.c`) refuses the
month total past `INT_MAX` or below `INT_MIN`. Before v15 each count and the
hour are read by `strtoint`, so an hour past `INT_MAX` is refused too, which
is under the `int64` bound: the newest bound is the union's (I35).

**Observed.** The koji replica (PG16) refuses `00:90:00`, `00:59:61`,
`2147483648 days`, `-2147483649 days`, `2147483648 mons`,
`178956970 years 8 mons`, `-178956970 years -9 mons`,
`2562047788:00:54.775808`, `-2562047788:00:54.775808`, `1 day 1 day`,
`1 mon 1 mons` and `1 year 1 mon 1 day 1 year`; it reads `00:59:60`,
`-2147483648 days`, `178956970 years 7 mons`, `178956971 years -12 mons`,
`±2562047788:00:54.775807` and `1 day 1 year`.

**Scope limit.** The bounds of `interval_out`'s form under `IntervalStyle =
postgres` (I4, I40). The other spellings `interval_in` reads — a named unit, a
fraction of a unit, ISO 8601, a time before a count — are spellings, not
bounds.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `value::datetime::interval_parts` and `value::datetime::interval_time_micros`,
which refuse a filter literal so spelled, and a field where
`value::datetime::grammar::interval_reads` reads it at no major too (I84).

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'tm_min > MINS_PER_HOUR - 1\|AdjustDays(val, 1\|int64_multiply_add(itm.tm_hour' src/backend/utils/adt/datetime.c
grep -n 'total_months > INT_MAX' src/backend/utils/adt/timestamp.c
```

The first prints the minute check, and from v15 the day and time overflow
checks; the second the month total's.

---

## I63 — `numeric_in` with no typmod refuses a display scale past 16383 digits or more than 131072 integer digits; with one it rounds first

**Claim.** `numeric_in` given no typmod refuses, `22003` "value overflows
numeric format", a number whose display scale — every digit written after the
point, trailing zeros counting, less any exponent, floored at zero — passes
16383, or whose first non-zero digit stands more than 131072 digits before the
point; a zero has no such digit. In an exponent it refuses a magnitude past
`PG_INT32_MAX / 2`, 1073741823. Given a typmod it rounds to the scale and
refuses past the precision first (I51), so neither bound is reached. A literal
compared with a `numeric(p,s)` column is coerced with no typmod
([`roadmap.md`](roadmap.md), "A literal is guaranteed in `*_out`'s form and
never read past `*_in`'s"), a `COPY` field with the column's, and `jsonb_in`
reads a number with none.

**Proof.** `src/backend/utils/adt/numeric.c`: `set_var_from_str` counts
`dscale` over the digits after the point and subtracts the exponent, flooring
it at zero, and `strip_var` drops leading zero base-10000 digits from the
weight; `make_result_opt_error` refuses a `dscale` past `NUMERIC_DSCALE_MASK`,
`0x3FFF`, or a weight outside the `int16` `n_weight`, so `NUMERIC_WEIGHT_MAX`,
`PG_INT16_MAX`, base-10000 digits past the first. `numeric_in` calls
`apply_typmod`, whose `round_var` sets `dscale` to the scale, before
`make_result_opt_error`. From v16 the exponent is refused past
`PG_INT32_MAX / 2`; before, at `INT_MAX / 2` or beyond, one less: the newest
bound is the union's (I35). `jsonb_in_scalar`
(`src/backend/utils/adt/jsonb.c`) reads a number through `numeric_in` with
typmod `-1`.

**Observed.** The koji replica (PG16) refuses `1.` and 16384 zeros, `0.` and
16384 zeros, `-1.` and 16384 zeros, `1` and 131072 zeros, and the first in a
`numeric[]` and against a `numeric(10,2)` column; it reads `1.` and 16383
zeros, `1` and 131071 zeros, and 200000 zeros then `1.5`. As `numeric(10,2)`
and `numeric(100,2)`, by `numeric_in` with the typmod and by `COPY`, it reads
`1.` and 16384 zeros as `1.00`. As `jsonb` it refuses `1e131072`, `10e131071`,
`0.001e131075`, `1.5e-16383`, `1.50e-16382`, `0e1073741824`, `0e-16384` and
`[1e131072]`, and reads `1e131071`, `10e131070`, `0.001e131074`, `1e100000`,
`1.5e-16382`, `0e1073741823` and `-0e-16383`.

**Scope limit.** The bounds of a value `numeric_in` reads, however spelled;
which spellings it reads is I82.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `value::numeric::numeric_in_stores`, which `key/order.rs` applies to
a bare `numeric`'s field and to every `numeric` literal in PostgreSQL's
semantics, `value::numeric::NumericSpelling::stored`, which bounds a field spelled
otherwise, and `numeric_stores`, by which `JsonCursor::number` and `JsonWalk` refuse a `jsonb` number so
spelled, field and literal alike, and pgdt-dump's `insert::number::assign`, which refuses an `INSERT`'s bare
number past either, a constant but an `int8` going through `numeric_in`.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'define NUMERIC_DSCALE_MASK\|define NUMERIC_WEIGHT_MAX\|NUMERIC_WEIGHT(result) != weight\|exponent > PG_INT32_MAX / 2\|exponent >= INT_MAX / 2' src/backend/utils/adt/numeric.c
awk '/^numeric_in\(/,/^}/' src/backend/utils/adt/numeric.c | grep -n 'apply_typmod(&value\|make_result\(_opt_error\)\?(&value'
```

The first prints the mask `0x3FFF`, `PG_INT16_MAX`, the overflow check and the
exponent's bound, `PG_INT32_MAX / 2` from v16 and `INT_MAX / 2` before; the
second `apply_typmod` ahead of `make_result`, `make_result_opt_error` from
v16.

---

## I64 — `uuid_in` takes a hyphen only after a group of four digits, and the whole in braces

**Claim.** `uuid_in` reads 32 hex digits in either case, each group of four
but the last optionally followed by one hyphen, the whole optionally enclosed
in `{`…`}`, and refuses, `22P02`, anything else: a hyphen leading, trailing,
doubled or inside a group of four, an unmatched brace, and any whitespace.

**Proof.** `src/backend/utils/adt/uuid.c`, `string_to_uuid`: an opening `{`
sets `braces`; each of the 16 bytes is two `isxdigit` characters, after which
a `-` is skipped only when the byte's index is odd and below `UUID_LEN - 1`;
then a closing `}` is required where `braces` is set, and the end of the
string. The function differs between v13 and v18.6 only in returning its error
through `escontext` from v16.

**Observed.** The koji replica (PG16) reads
`a0eebc999c0b4ef8bb6d6bb9bd380a11`,
`a0ee-bc99-9c0b-4ef8-bb6d-6bb9-bd38-0a11`, the canonical form in braces with
and without hyphens, and the canonical form in upper case; it refuses the
canonical form with a hyphen leading, trailing, doubled, after seven digits or
before the last digit, with a hyphen inside its braces at either end, with one
brace, two of each, or a space at either end.

**Scope limit.** The grammar of a `uuid`'s text, field and literal alike.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `decode::decode_uuid`, which reads a field and a filter
literal by this grammar.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^string_to_uuid\(/,/^}/' src/backend/utils/adt/uuid.c | grep -n "'{'\|'-' && (i % 2) == 1\|'}'"
```

It prints the opening brace's test, the hyphen's and the closing brace's.

---

## I65 — `boolin` reads a prefix of `true`, `false`, `yes`, `no`, `on` or `off`, or `1` or `0`, and nothing else

**Claim.** `boolin` strips C `isspace` blanks from both ends and reads, in
either case, any prefix of `true`, `false`, `yes` or `no`, a prefix of `on` or
`off` at least two letters long, or `1` or `0` alone; it refuses everything
else, `22P02`, an empty text and `o` among them.

**Proof.** `src/backend/utils/adt/bool.c`: `boolin` trims with `isspace` and
calls `parse_bool_with_len`, which switches on the first letter and compares
by `pg_strncasecmp` over the trimmed length, at least two for `o`.

**Observed.** The koji replica (PG16) reads `tr`, `YE`, `of`, `fals`,
`  t  ` and `\vf\f`, and refuses `o`, `10`, `truex`, `tru e`, `yess`, `+1`
and `t` followed by a no-break space; `fixtures/<major>/oracle/literals.tsv`
reads `yes` and refuses `maybe` at all six majors.

**Scope limit.** A byte past `0x7F` is no blank and folds to no letter, which
holds in a UTF-8 locale under glibc.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `value::bool::bool_unread`, which refuses a field and a filter
literal so spelled.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^parse_bool_with_len\(/,/^}/' src/backend/utils/adt/bool.c | grep -n 'pg_strncasecmp\|len == 1'
```

It prints the six prefix comparisons, `on` and `off` at `len > 2 ? len : 2`,
and the two single-digit tests.

---

## I66 — `oidin` reads `strtoul`'s base 10 before v16 and base 0 from it, a negative value as its wrap where it fits an `int`

**Claim.** `oidin` reads blanks, a sign and digits, and blanks after them, and
refuses, `22P02` or `22003`, anything else and a value outside `0` to
`4294967295` that is not `-2147483648` to `-1` (read wrapped) or within
`2^31` of `2^64` (read truncated). Before v16 the digits are decimal; from
v16 a `0x` prefix reads hex and a leading `0` octal, so `08` is read before
v16 and refused from it, `010` is 10 before and 8 from it, and a glibc
with C23 `strtoul` (Debian trixie's) reads a `0b` prefix too.

**Proof.** `oidin_subr` (`src/backend/utils/adt/oid.c`) calls `strtoul(s,
&endptr, 10)` to v15; `uint32in_subr` (`src/backend/utils/adt/numutils.c`)
calls `strtoul(s, &endptr, 0)` from v16. Both refuse no digits, `ERANGE` and
a non-blank after the digits, then a `cvt` matching the result under neither
unsigned nor signed extension.

**Observed.** The koji replica (PG16) reads `010` as 8, `0x1F` as 31, `0b101`
as 5, ` -1 ` as 4294967295, `18446744071562067968` as 2147483648 and
`-0x80000000`, and refuses `08`, `0x`, `0b2`, `-2147483649`, `4294967296` and
`18446744071562067967`; a `postgres:15.19-trixie` container reads `010` as
10 and `08` as 8 and refuses `0x1F` and `0b101`.

**Scope limit.** glibc's `strtoul`; the `0b` prefix depends on the glibc the
server was built against.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `value::int::oid_in`, through which `value::int::oid_unread`
refuses a field and a filter literal every major refuses.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'cvt = strtoul' src/backend/utils/adt/oid.c src/backend/utils/adt/numutils.c
```

It prints base `10` in `oid.c` before v16 and base `0` in `numutils.c` from it.

---

## I67 — `network_in` reads `inet_net_pton.c`'s grammar, a `cidr` an abbreviated IPv4 network besides

**Claim.** `inet_in` and `cidr_in` read IPv6 wherever the text holds a `:`,
and refuse, `22P02`, whatever `pg_inet_net_pton` refuses, a netmask past the
family's width and, for a `cidr`, a bit set below the netmask. An `inet`'s
IPv4 address is dotted decimal, its octets `0` to `255` with leading zeros
read, all four written unless a netmask's whole bytes leave some out, a
trailing dot read. A `cidr`'s IPv4 network may be abbreviated or hex, a
missing netmask its class's widened to the octets written. An IPv6 value
takes at most four hex digits a group, one `::`, an IPv4 tail of at most four
octets with no leading zero, and a netmask with none. No blank is read. The
netmask is accumulated in an `int` that wraps, the server being built with
`-fwrapv`.

**Proof.** `src/backend/utils/adt/network.c`, `network_in`, and
`src/backend/utils/adt/inet_net_pton.c`: `inet_net_pton_ipv4` for an `inet`,
`inet_cidr_pton_ipv4` for a `cidr`, `inet_cidr_pton_ipv6` for both, with
`getbits` and `getv4`; `addressOK` for the bit below the netmask.

**Observed.** The koji replica (PG16) reads `10.1.2/24`, `010.1.2.3`,
`1.2.3.4.`, `::1.2.3`, `::1..2.3` (`::1.0.2.3`), `1.2.3.4/4294967304` (a
`/8`) and `10/8` as `inet`, and `10`, `224` (`/4`), `0xa` (`160.0.0.0/16`)
and `010` as `cidr`; it refuses `10`, `::1/08`, `::01.2.3.4`, `1.2.3.4 `,
`1.2.3.4/` and `1:2:3:4:5:6:7:1.2.3.4` as `inet` and `0x0a0b0c0d0e` and
`10.0.0.1/8` as `cidr`.

**Scope limit.** The grammar, field and literal alike. `pgdt` keys the value
the port gives, by I40's order.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source;
`inet_net_pton.c` differs only in an `#include`, `network_in` only in v16's
soft errors).

**Relied on by:** `value::network::network_in`, which reads a field and a filter
literal of either type by this grammar.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
diff "$POSTGRES_18_SOURCE_DIR"/src/backend/utils/adt/inet_net_pton.c src/backend/utils/adt/inet_net_pton.c
awk '/^network_in\(/,/^}/' src/backend/utils/adt/network.c | grep -n "strchr(src, ':')\|bits > ip_maxbits\|addressOK"
```

The first prints nothing but an `#include` line where the port, taken from
v18.6, still holds; the second the family test and the two refusals after it.

---

## I68 — `macaddr_in` reads six octets in seven `sscanf` layouts, `macaddr8_in` six or eight hex pairs

**Claim.** `macaddr_in` reads the first of seven `sscanf` layouts to take six
`%x` fields with nothing after them but blanks — `:`- or `-`-separated
unbounded runs, or two-digit runs grouped `xxxxxx:xxxxxx`, `xxxxxx-xxxxxx`,
`xxxx.xxxx.xxxx`, `xxxx-xxxx-xxxx` or `xxxxxxxxxxxx` — and refuses, `22P02`
or `22003`, a text none takes or whose octets that layout reads past `255`.
`macaddr8_in` reads blanks, then six or eight hex pairs each followed by at
most one of `:`, `-` or `.`, the same one throughout, then blanks, and
refuses, `22P02`, anything else; a single character after the sixth or
eighth pair is ignored.

**Proof.** `src/backend/utils/adt/mac.c`, `macaddr_in`'s seven `sscanf`
calls and its octet check; `src/backend/utils/adt/mac8.c`, `macaddr8_in` and
`hex2_to_uchar`.

**Observed.** The koji replica (PG16) reads `08002b01020` and `8:0:2b:1:2:3`
as `macaddr`, `08:00:2b:01:02:100000000ff` as `…:ff` (truncated), and `+3`,
`-0` and `0x3` as an octet, and refuses `08:00:2b:01:02:100`, `08 :00:…`,
`08002b0102030`, `08:00-2b:…` and `08:00:2b:01:02:-1`; it reads
`08002b0102031`, `08:00:2b:01:02:03:` and `08:00:2b:01:02:03\t` as
`macaddr8`, and refuses `08:00:2b:01:02:03:04`, `08::00:…` and
`08:00:2b:01:02 03`.

**Scope limit.** glibc's `sscanf`; `value::network::macaddr_unread` leaves a run
opening with a sign or a `0x` to it, refusing no text holding one.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source;
both differ only in v16's soft errors).

**Relied on by:** `value::network::macaddr_unread` and `value::network::macaddr8_in`, which
refuse a field and a filter literal so spelled.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'sscanf(str' src/backend/utils/adt/mac.c
awk '/^macaddr8_in\(/,/^}/' src/backend/utils/adt/mac8.c | grep -n "spacer\|count == 6\|isspace"
```

The first prints the seven layouts; the second the separator rule and the
trailing-blank rule.

---

## I69 — `byteain` reads hex pairs separated by blanks after `\x`, and otherwise any byte but a backslash not escaping one or three octal digits

**Claim.** `byteain` reads a text opening `\x` as hex digits of either case in
pairs, a space, newline, tab or carriage return allowed between pairs and not
inside one, and refuses, `22023`, any other byte or an odd digit. Any other
text is the `escape` form: each byte is itself but a backslash, which must
open `\\` or `\` and three octal digits the first `0`–`3`; anything else is
refused, `22P02`.

**Proof.** `src/backend/utils/adt/varlena.c`, `byteain`;
`src/backend/utils/adt/encode.c`, `hex_decode_safe` (`hex_decode` before v16)
and `get_hex`.

**Observed.** The koji replica (PG16) reads `\x ab \n\tcd\r`, `\xAB`, `\101`,
`é` and a tab as themselves, and refuses `\x a b`, `\x0`, `\xab c`, `\X41`,
`\400`, `\08`, `\1` and a trailing `\`; `fixtures/<major>/oracle/literals.tsv`
refuses `\xgg` at all six majors.

**Scope limit.** The grammar of a field and a filter literal alike.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `value::bytea::ByteaFold::byte`, by which `bytea_unread` and a strict
parse's walk refuse a field and a filter literal so spelled.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^byteain\(/,/^}/' src/backend/utils/adt/varlena.c | grep -n "'x'\|'0' && tp\[1\] <= '3'\|tp\[1\] == '\\\\\\\\'"
grep -n "\*s == ' ' || \*s == '\\\\n'" src/backend/utils/adt/encode.c
```

The first prints the hex test and the two escapes; the second the blanks
skipped between pairs.

---

## I70 — `enum_in` reads a label of its type byte for byte, and refuses any other text

**Claim.** `enum_in` reads a text only where it is, byte for byte, a label
the type holds in `pg_enum` when the value is read — no blank trimmed, no case
folded — and refuses, `22P02`, every other text, the empty one and one of
`NAMEDATALEN` bytes or more among them. The labels are those `CREATE TYPE …
AS ENUM` declared, as `ALTER TYPE … ADD VALUE` and `RENAME VALUE` have
changed them since.

**Proof.** `src/backend/utils/adt/enum.c`, `enum_in`: a length check against
`NAMEDATALEN`, then `SearchSysCache2(ENUMTYPOIDNAME, …)` on the type's oid
and the text, either failing with `ERRCODE_INVALID_TEXT_REPRESENTATION`.

**Observed.** The koji replica (PG16), in a rolled-back transaction over a
type of `'sad'` and `'ok'`, reads `ok` and refuses ` ok`, `OK` and the empty
text; after `RENAME VALUE 'ok' TO 'fine'` it reads `fine` and refuses `ok`;
`COPY` refuses `furious` as `COPY t, line 3, column a: "furious"`.

**Scope limit.** A label `ADD VALUE` added in the transaction reading it is
refused besides (`check_safe_enum_use`), which a restore in one transaction
meets; no field is refused here for it.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `key/order.rs`'s `field_key`, which refuses a field naming
no label of a type whose labels the preamble holds exactly
(`TypeKind::Enum`'s `exact`), and one of `NAMEDATALEN` bytes or more whatever
it holds; `grammar::input::text_grammar`, whose `TextGrammar::RefusesAll` refuses
every field of an enum whose labels are exactly none.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^enum_in\(/,/^}/' src/backend/utils/adt/enum.c | grep -n 'NAMEDATALEN\|ENUMTYPOIDNAME\|ERRCODE'
```

It prints the length check, the cache lookup and the two error codes.

## I71 — a `COPY` text line, terminator included, is at most `MaxAllocSize − 1` bytes both ways

**Claim.** `COPY TO` assembles each row, its `\n` included, in one
`StringInfo` before sending it, and `COPY FROM` collects each line, its
terminator (`\n`, `\r` or `\r\n`) included, in one `StringInfo` before
stripping the terminator and splitting it. A `StringInfo` grows only while
its length stays at most `MaxAllocSize − 1` (`0x3FFFFFFE`, 1 GiB − 2 bytes),
so the longest line `pg_dump` writes and the longest a restore reads are the
same, measured with the terminator: a longer row fails `COPY TO` and a longer
line fails `COPY FROM`, both with "string buffer exceeds maximum allowed
length". A row's stored size is no bound — up to 1600 columns of up to 1 GB
each — so a table can hold a row `pg_dump` cannot write.

**Proof.** `src/common/stringinfo.c` (`src/backend/lib/stringinfo.c` in 13),
`enlargeStringInfo`: refuses `needed >= MaxAllocSize - str->len`, the
`+ 1` after it being the NUL. `MaxAllocSize` is `0x3fffffff` in
`src/include/utils/memutils.h`. `COPY TO`: `copyto.c` (`copy.c` in 13),
`cstate->fe_msgbuf = makeStringInfo()`, every attribute appended to it and
`CopySendEndOfRow` appending `\n` for a frontend destination before sending
and resetting it. `COPY FROM`: `copyfromparse.c` (`copy.c` in 13),
`CopyReadLine` appends through the terminator into `line_buf` and only then
decrements `line_buf.len` past it.

**Scope limit.** The bound is on the bytes in the server's buffer. `COPY TO`
converts each attribute to the client encoding before appending it, so
`pg_dump`'s bound is on the file's bytes. `COPY FROM` from v14 converts
`input_buf` before the line reaches `line_buf`, so a restore into a database
of another encoding bounds the converted line; v13 bounds the raw one and
converts after. Under a matching encoding both are the file's bytes. A field's
own input function may refuse a value of a line under the bound (an array
whose binary form passes `MaxAllocSize`); that is the field's ceiling, not
the line's. `COPY_FILE` on Windows writes `\r\n`; `pg_dump` never uses it.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6, master
of 2026-08-21 (source).

**Relied on by:** [`decisions.md`](decisions.md), "D164": `LINE_BOUND`,
in `pgdt-core`'s `copy.rs`, is this bound, every line held to it.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'MaxAllocSize - (Size) str->len' src/common/stringinfo.c src/backend/lib/stringinfo.c 2>/dev/null
grep -n 'define MaxAllocSize' src/include/utils/memutils.h
grep -n 'fe_msgbuf = makeStringInfo\|initStringInfo(&cstate->line_buf)\|line_buf.len -= 2' src/backend/commands/copy*.c
```

It prints the growth check, the 1 GiB − 1 constant, the per-row buffer
`COPY TO` builds, and `COPY FROM`'s line buffer and its terminator stripped
after the fact.

---

## I72 — `json_in` reads RFC 8259's grammar and checks nothing a `\u` escape names

**Claim.** `json_in` reads one JSON value with `' '`, `\t`, `\n` or `\r`
around any token, and stores the text as written. It refuses, `22P02`, every
other text: a number outside `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?`,
a word but `true`, `false` and `null`, a string holding a byte below `0x20`
or an escape but `\"`, `\\`, `\/`, `\b`, `\f`, `\n`, `\r`, `\t` and `\u` with
four hex digits, and any misplaced or missing token. **What a `\u` escape
names is not checked**, so `\u0000` and a lone surrogate half, which
`jsonb_in` refuses (I41), are read, and a number is not bounded.

**Proof.** `src/backend/utils/adt/json.c`, `json_in`: `makeJsonLexContext`
with `need_escapes` false, then `pg_parse_json` with `nullSemAction`.
`src/common/jsonapi.c`: `json_lex`, `json_lex_number` and `json_lex_string`,
whose surrogate pairing and `\u0000` refusal sit under `if (lex->strval !=
NULL)` (`lex->need_escapes` at v18), so they never run here; `parse_object`
and `parse_array` recurse under `check_stack_depth()`.

**Observed.** The koji replica (PG16), by `pg_input_is_valid(…, 'json')`,
reads `"\u0000"`, `"\ud800"`, `"\udc00"`, `1e100000000`, `-0`,
`{"a":1,"a":2}` and ten thousand nested arrays, and refuses `[1,]`, `01`,
`-01`, the empty text, `"\x41"`, a leading `\v`, `truex`, `tru`, `1x`, `1é`,
`-`, `1.`, `.5`, `+1`, `NaN`, `1e+`, `1_0`, a raw tab in a string, `1 2`,
`{a:1}`, `"\U0041"`, `"\u004"`, `[1]]` and `[1}`;
`fixtures/<major>/oracle/literals.tsv` refuses `{a:1}` at all six majors.

**Scope limit.** The depth the parser recurses to is bounded by the restoring
server's `max_stack_depth`, a setting, not by the grammar: twenty thousand
nested arrays fail the replica's 2 MB with "stack depth limit exceeded", and
no depth is refused here.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).
v17's incremental parser and its `JSON_TD_MAX_STACK` are not entered by
`json_in`.

**Relied on by:** `value::json::JsonWalk::byte`, the walk `json_in` reads by and a
strict parse checks a `json` field by.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^json_in\(/,/^}/' src/backend/utils/adt/json.c | grep -n 'makeJsonLexContext\|pg_parse_json'
grep -n -B4 'Combine surrogate pairs' src/common/jsonapi.c | grep 'if (lex'
grep -n 'strchr("\\"\\\\/bfnrt", \*s) == NULL' src/common/jsonapi.c
```

The first prints the lexer made without escapes and the parse with no
semantic actions; the second the guard the surrogate and `\u0000` checks sit
under; the third the escape letters taken when not de-escaping.

---

## I73 — `bit_in` and `varbit_in` read binary or hex digits, held to the column's typmod

**Claim.** `bit_in` and `varbit_in` read a text as hex digits of four bits
each after a leading `x` or `X`, and otherwise as binary digits, after a
leading `b` or `B` if there is one; nothing is trimmed, and the empty text,
`b` and `x` are a bit string of no bits. They refuse any other digit, `22P02`,
and a hex spelling of more than `VARBITMAXLEN / 4` digits. **The column's
typmod is handed to them by `COPY`**, through an array's elements, a
composite's fields and a domain: `bit(n)` refuses a string not of exactly `n`
bits, `22026`, and `bit varying(n)` one of more than `n`, `22001`; with no
typmod any length is read. A column declared `bit` alone is `bit(1)`, and one
of the type with no length is written `"bit"` (I8).

**Proof.** `src/backend/utils/adt/varbit.c`, `bit_in` and `varbit_in`: the
prefix test, the `VARBITMAXLEN / 4` check on hex input alone, the
`atttypmod <= 0` test, then `bitlen != atttypmod` and `bitlen > atttypmod`
respectively, and the digit loops. `src/include/utils/varbit.h`,
`VARBITMAXLEN`. The two functions differ only in that comparison and its error
code at every supported major; v13 to v15 raise with `ereport` where v16 on
use `ereturn`.

**Observed.** The koji replica (PG16), by `pg_input_is_valid`: `bit(3)` reads
`101`, `B101` and `b101` and refuses `10`, `1010`, `x5`, `102`, ` 101`,
`101 ` and the empty text; `bit(4)` reads `x5` and `XA` and refuses `xg`;
`bit` reads `1` and refuses `11`; `"bit"` reads `11`, the empty text, `b`,
`B`, `x` and `xFfA0` and refuses `xFfA0g`, `2`, `bb1`, `bx1`, `xx1` and `é`;
`varbit(3)` reads `10` and the empty text and refuses `1010`; `varbit(4)`
reads `xA` and refuses `xAB`; `varbit` refuses `1_0`, `+1`, `0x1` and `b 1`.
`bit(3)[]` refuses `{101,10}`, a composite field of `bit(3)` and a domain over
it each refuse `10`, and `COPY` refuses `10` into a `bit(3)` column and `101`
into a `bit varying(2)` one. `format_type` names columns declared `bit`,
`"bit"` and `bit varying` `bit(1)`, `"bit"` and `bit varying`.

**Scope limit.** A hex spelling past `VARBITMAXLEN / 4` digits is a field of
512 MiB; no fixture or test reaches it.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `value::bit::BitWalk::end`, which a strict parse checks a
`bit` or `bit varying` field by, through `grammar::input::text_grammar`, and
pgdt-dump's `insert::transcode::bit_in`, which refuses an `INSERT`'s bit-string
constant `bit_in` refuses as a field (I103).

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^(bit_in|varbit_in)\(PG_FUNCTION_ARGS\)/,/^}/' src/backend/utils/adt/varbit.c | grep -n "== 'b'\|== 'x'\|VARBITMAXLEN / 4\|atttypmod <= 0\|bitlen [!>]= atttypmod\|bitlen > atttypmod"
grep -n 'define VARBITMAXLEN' src/include/utils/varbit.h
```

It prints, for each function, the two prefix tests, the hex length check, the
no-typmod test and the length comparison; then the maximum length.

---

## I74 — The geometric types' input functions read points of `float8in` numbers, and v13 builds a `line` by other arithmetic

**Claim.** `point_in`, `lseg_in`, `box_in`, `path_in`, `poly_in`,
`circle_in` and `line_in` read each number by `float8in_internal` asked for its
stopping point — the blanks around it skipped, the number whatever the
server's `strtod` reads in the C locale (on glibc a hexadecimal one too, and
`nan(…)`), refused where nothing is read or `strtod` sets `ERANGE` with an
infinite or zero result — and read the points around them by `pair_decode` and
`path_decode`: a point `x,y` optionally in `(…)`; two or more in `[…]` (where
the type allows an open path), in a `(…)` that is the first of two or the last
`(` in the text, or bare; a path's and a polygon's count fixed beforehand by
`pair_count`, half their commas rounded up and refused where the commas are
even, and refused where the value would pass `MaxAllocSize`. `box` and
`polygon` refuse `[`. `circle_in` reads a center and a radius in `<…>`, `(…)`
or bare, refusing a negative radius and reading a NaN. `line_in` reads
`{A,B,C}`, refusing `A` and `B` both within `EPSILON` of zero, or two points,
refusing two within `EPSILON` of each other and any overflow or underflow
building the line. **That construction differs at v13**: `point_sl` returns
`DBL_MAX` for a vertical line, `line_construct` tests `m == DBL_MAX` and has
no horizontal case, and `float8_div` raises an underflow dividing by an
infinity — so v13 reads a line whose computed slope is exactly `DBL_MAX` that
v14 on refuse, and refuses one whose run is infinite that v14 on read. Every
other refusal is the same at every supported major.

**Proof.** `src/backend/utils/adt/geo_ops.c`: `single_decode`, `pair_decode`,
`path_decode`, `pair_count`, the seven `*_in` functions, `line_decode`,
`point_sl`, `point_eq_point` and `line_construct`;
`src/backend/utils/adt/float.c`, `float8in_internal`;
`src/include/utils/float.h`, `float8_mi`, `float8_mul`, `float8_div`;
`src/include/utils/geo_decls.h`, `EPSILON`, `PATH` and `POLYGON`;
`src/include/utils/memutils.h`, `MaxAllocSize`. Compared function by function
across the six releases: v13–v15 raise with `ereport` where v16 on use
`ereturn`, and v13's `point_sl`, `line_construct` and `float8_div` are the
differences named above; v14–v18 are otherwise identical.

**Observed.** 152 cases cast on PostgreSQL 13.23 and 18.6 (the pinned
`-trixie` images) and on the koji replica (16.15), each through a `plpgsql`
cast trapping the error, which also catches `line_in`'s hard overflow: every
case agrees across the three but `line '[(2,0),(3,1.7976931348623157e308)]'`,
read by 13 alone, and `line '[(Infinity,1),(0,2)]'`, refused by 13 alone. The
cases are `value/geometric/tests.rs`'s
`a_geometric_field_is_refused_only_where_every_major_refuses_it`; `box[]`'s
and `point[]`'s are `grammar/check/tests.rs`'s. Hexadecimal reading was checked against
glibc's `strtod` over 595,823 generated spellings, with no difference.

**Scope limit.** A server whose `strtod` reads no hexadecimal number refuses
one read here. A path or polygon past `MaxAllocSize` is a field of hundreds
of megabytes; only arithmetic reaches it.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source);
13.23, 16.15 and 18.6 (observed).

**Relied on by:** `value::geometric::GeometricWalk::end`, `point_in`'s, `line_in`'s, `lseg_in`'s,
`box_in`'s, `path_in`'s, `poly_in`'s and `circle_in`'s grammars in one walk, which a strict parse checks
a geometric field by, through `grammar::input::text_grammar`; `line_in`'s refusing only where every
supported major refuses.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^(point_sl|line_construct|point_eq_point)\(/,/^}/' src/backend/utils/adt/geo_ops.c
grep -n -A14 '^float8_div' src/include/utils/float.h
for f in single_decode pair_decode path_decode pair_count box_in line_decode line_in path_in point_in lseg_in poly_in circle_in; do awk -v f="$f" '$0 ~ "^"f"\\(" {p=1} p {print} p && /^}/ {p=0}' src/backend/utils/adt/geo_ops.c; done
```

The first two print the line construction and the division whose v13 forms
differ; the third prints the grammar, to be diffed against the previous
major's with `ereport`/`ereturn` aside.

---

## I75 — `varchar_input` and `bpchar_input` refuse a value past the typmod's length with anything but a blank past it

**Claim.** `COPY` hands a `character varying(n)` or `character(n)` field its
column's typmod, through an array's elements, a composite's fields and a
domain, and `varchar_input` and `bpchar_input` refuse, `22001`, a value of
more than `n` characters — counted in the server encoding — any of whose
bytes past the `n`th character is not `0x20`; one longer only by such blanks
is read, clipped to `n` characters. Neither trims anything else, a tab or a
newline being a value byte. With no typmod any length is read. A column
declared `character` alone is `character(1)`, and one of the type with no
length is written `bpchar` (I8); a literal compared with such a column is
coerced with no typmod, so no length refuses it.

**Proof.** `src/backend/utils/adt/varchar.c`, `bpchar_input` and
`varchar_input`: the `atttypmod < (int32) VARHDRSZ` test, `maxlen =
atttypmod - VARHDRSZ`, `pg_mbcharcliplen` and the loop refusing any
`s[j] != ' '` past the clip. The two functions are identical at every
supported major but that v13 to v15 raise with `ereport` where v16 on use
`ereturn`. `src/backend/parser/gram.y`, `CharacterWithoutLength`, which
gives `char` and `character` a typmod of 1 and `varchar` none.

**Observed.** The koji replica (PG16), by `pg_input_is_valid`: under both
`character varying(3)` and `character(3)`, `abc`, `a`, the empty text,
`abc   `, `ab    `, `ééé` and `ééé  ` are read, and `abcd`, `abc` followed by
a tab or a newline, ` abc`, `éééé`, `éééx` and `éééé ` refused; `character`
refuses `ab` and reads `a `; `bpchar` reads `abcdef`; `varchar(2)[]` refuses
`{abc}` and reads `{"ab  "}`, a composite field of `varchar(2)` refuses
`(abc)`, a domain over it refuses `abc`, and `COPY` refuses `abc` into a
`varchar(2)` column. `format_type` names columns declared `char` and
`varchar(2)[]` `character(1)` and `character varying(2)[]`.

**Scope limit.** Characters are counted in UTF-8, the one encoding a dump is
read in here ([`pg-dump-compatibility.md`](pg-dump-compatibility.md)); a
dump in another server encoding counts them otherwise.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source);
16.15 (observed).

**Relied on by:** `value::text::char_typmod_refuses`, which a parse keying, a
query decoding and a strict parse checking such a field whole read it by, and
`TextRead::typmod_refuses`, which a strict parse walking one reads it by, through
`CompareKind::Text`'s and `CompareKind::PaddedText`'s `length` and
`NestedPlan::Text`.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^(bpchar_input|varchar_input)\(/,/^}/' src/backend/utils/adt/varchar.c | grep -n "atttypmod\|pg_mbcharcliplen\|!= ' '"
grep -n -A12 '^CharacterWithoutLength' src/backend/parser/gram.y
```

It prints, for each function, the typmod test, the clip and the blank test;
then the grammar's default length.

## I76 — `COPY` refuses a NULL where the column's declaration makes it `NOT NULL`, which `pg_dump` writes before the data

**Claim.** A `COPY` row holding `\N` in a column that is `NOT NULL` fails the
table's `COPY` (`23502`), as does one in a column whose type is a domain
declaring `NOT NULL`, or a domain over such a domain (`23502`, from
`domain_in`). A column is `NOT NULL` where its `CREATE TABLE` says so — the
column's `NOT NULL` or `CONSTRAINT <name> NOT NULL`, an inline `PRIMARY KEY`,
`GENERATED … AS IDENTITY` or a `serial` type, a table-level `[CONSTRAINT
<name>] NOT NULL <column>` (18) or `PRIMARY KEY (<column>, …)`, a typed
table's column option — or an `ALTER TABLE … ALTER COLUMN … SET NOT NULL`
says so, or a parent it inherits the column from holds it `NOT NULL`: before
18 a child always takes it, and from 18 it takes every one but `NO INHERIT`'s.
`pg_dump` writes every such `NOT NULL` in the table's pre-data entry: `NOT
NULL` on a column it prints, suppressed where the child inherits it; before 18
`ALTER TABLE ONLY <t> ALTER COLUMN <c> SET NOT NULL;` for a column it does not
print whose `NOT NULL` is not inherited, and from 18 the table-level element,
` CONSTRAINT %s NOT NULL` for a named one and ` NO INHERIT` after either. The
exceptions are post-data, and bind no `COPY`: 18's `NOT VALID` not-null
constraints, and a primary key `pg_dump` adds after the data. A domain's is
` NOT NULL`, or from 17 ` CONSTRAINT %s NOT NULL` for a named one. `array_in`
and `record_in` hand a NULL element or field to its type's input function, so
a NULL element of an array, or field of a composite, of a `NOT NULL` domain is
refused too, beneath any container; an array of such a domain may itself be
NULL, and `range_in` hands an infinite bound to no input function, so a range
over such a domain may be unbounded.

**Proof.** `src/backend/commands/copyfromparse.c`, `NextCopyFrom`: every field,
NULL included, through `InputFunctionCallSafe`;
`src/backend/utils/adt/domains.c`, `domain_in`'s `domain_check_input(value,
(string == NULL), …)`; `src/backend/executor/execMain.c`, `ExecConstraints`'
`attnotnull && slot_attisnull`. `src/bin/pg_dump/pg_dump.c`,
`dumpTableSchema`'s `print_notnull` and, 13–17, its `ALTER COLUMN %s SET NOT
NULL`, 18 its `NOT NULL %s` after `CONSTRAINT %s ` for a named one, and
`determineNotNullFlags`' invalid constraints; `dumpDomain`'s `typnotnull`.
`src/backend/commands/tablecmds.c`, `MergeAttributes`' `def->is_not_null |=
attribute->attnotnull` (13–17); `src/backend/parser/parse_utilcmd.c`,
`transformColumnDefinition`, which sets `is_not_null` for `PRIMARY KEY`,
`serial` and an identity (by `need_notnull` at 18).
`src/backend/utils/adt/arrayfuncs.c`, `ReadArrayStr`'s input call handed
`NULL` for a NULL element, and `rowtypes.c`, `record_in`'s for a NULL field;
`rangetypes.c`, `range_in`'s input calls under `RANGE_HAS_LBOUND` and
`RANGE_HAS_UBOUND` alone.

**Observed.** The koji replica (PG16), in a rolled-back transaction: `COPY`
refuses `\N` into a child's column inherited from a `NOT NULL` parent column
(the child's `attnotnull` is `t`), into a domain over a `NOT NULL` domain
(`domain over_nn does not allow null values`), into an inline `PRIMARY KEY`, a
`serial` and an identity column, and `{1,NULL}` into an array of the `NOT
NULL` domain; it reads `\N` into that array column. It refuses `(,1)` into a
composite whose first field is the domain, `()` into a one-field composite of
one, `{"(,1)"}` into an array of the first and `{{1,2},{3,NULL}}` into a
two-dimensional array of the domain, and reads `(,5)` and `{(,5),[7,)}` into a
range over the domain and its multirange.
`fixtures/<13–17>/emitters/default.sql` holds `ALTER TABLE ONLY
emitters.child ALTER COLUMN label SET NOT NULL;`,
`fixtures/18/emitters/default.sql` `NOT NULL label,` and
`fixtures/18/types/default.sql` `CONSTRAINT t_v18_named_present NOT NULL` and
`NOT NULL NO INHERIT`.

**Scope limit.** A `CHECK`, and a `NOT NULL` a statement this build does not
read adds (`ALTER DOMAIN … SET NOT NULL`, an `ALTER TABLE` naming several
subcommands), are not followed; no `pg_dump` writes the latter.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source);
16.15 (observed).

**Relied on by:** `DatabaseMetadata::column_not_null` and
`declared::domain_not_null`, through `ResolvedColumn::not_null`, which a parse
keying, a query reading or filtering on and a strict parse checking a column
refuse a NULL by, and through `pgtype::Position::not_null`, which a query
reading or comparing a nested column, a filter literal and a strict parse
refuse a NULL element or field by, and which a range's bound does not carry.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'print_notnull\|SET NOT NULL;\|"NOT NULL %s"\|NOT NULL %s",\|" NO INHERIT"' src/bin/pg_dump/pg_dump.c
grep -n -A3 'typnotnull\[0\] ==' src/bin/pg_dump/pg_dump.c
grep -n 'domain_check_input(value, (string == NULL)' src/backend/utils/adt/domains.c
grep -n -A1 'InputFunctionCall[A-Za-z]*(inputproc' src/backend/utils/adt/arrayfuncs.c
grep -n -A1 'InputFunctionCall[A-Za-z]*(&column_info->proc' src/backend/utils/adt/rowtypes.c
grep -n -B1 'InputFunctionCall[A-Za-z]*(&cache->typioproc' src/backend/utils/adt/rangetypes.c
grep -n 'is_not_null = true\|need_notnull = true' src/backend/parser/parse_utilcmd.c
```

It prints `dumpTableSchema`'s not-null emissions, `dumpDomain`'s, the NULL
`domain_in` checks, the input calls `array_in` and `record_in` hand a NULL
element or field, the bound tests `range_in` makes before its own, and where
a column's definition is made `NOT NULL`.

## I77 — `COPY` evaluates a table's `CHECK`s and a domain's, which `pg_dump` writes before the data unless it holds one apart

**Claim.** A `COPY` row fails the table's `COPY` (`23514`) where a `CHECK`
constraint of the table evaluates false — its own, or one a parent passes
on, which every parent does but for a `NO INHERIT` one — and a field fails
it where a `CHECK` of its column's domain, or of a domain beneath it as an
array element, composite field or range bound, evaluates false, `domain_in`
running the expression. Both are arbitrary SQL. `pg_dump` writes a table's
`CHECK` in its `CREATE TABLE` as `CONSTRAINT <name> <condef>`, omitting one
an inheritance child inherits but writing it for a partition, and under
`--binary-upgrade` writes the inherited one as `ALTER TABLE ONLY <t> ADD
CONSTRAINT <name> <condef>;` in the same pre-data entry; a domain's in its
`CREATE DOMAIN` as `CONSTRAINT <name> <condef>`. One it holds apart — `NOT
VALID`, or split out of a dependency loop — is post-data, `ALTER TABLE …
ADD CONSTRAINT` or `ALTER DOMAIN … ADD CONSTRAINT`, and binds no `COPY`.

**Proof.** `src/backend/commands/copyfrom.c` (`copy.c` at 13), `CopyFrom`'s
`ExecConstraints`; `src/backend/executor/execMain.c`, `ExecConstraints`'
`ExecRelCheck`; `src/backend/utils/adt/domains.c`, `domain_check_input`'s
`DOM_CONSTRAINT_CHECK`; `src/backend/commands/tablecmds.c`,
`MergeAttributes`' inherited constraints and `connoinherit`.
`src/bin/pg_dump/pg_dump.c`, `dumpTableSchema`'s `CONSTRAINT %s ` (skipping
`!conislocal && !ispartition`) and binary-upgrade `ALTER %sTABLE ONLY %s ADD
CONSTRAINT %s %s;`, `dumpDomain`'s `\n\tCONSTRAINT %s %s`, `dumpConstraint`'s
post-data `    ADD CONSTRAINT %s %s;`; `getConstraints`' and
`getDomainConstraints`' `separate = !validated`; `pg_dump_sort.c`'s
`repair*ConstraintMultiLoop`.

**Observed.** `fixtures/<13–18>/emitters/default.sql` holds
`CONSTRAINT parent_id_positive CHECK ((id > 0))` in `emitters.parent` and
none in `emitters.child`, and `CONSTRAINT positive_check CHECK ((VALUE >
0))` in `emitters.positive`; `binary-upgrade.sql` adds `ALTER TABLE ONLY
emitters.child ADD CONSTRAINT parent_id_positive CHECK ((id > 0));`.

**Scope limit.** A post-data `CHECK` is not followed: a restore checks it
once the data has loaded, as it does every post-data constraint. Nor is an
`ALTER DOMAIN … ADD CONSTRAINT` before the data, which no `pg_dump` writes.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source);
the fixtures at every major (observed).

**Relied on by:** `DatabaseMetadata::table_checks` and
`TypeKind::Domain`'s `check`, through `strict_unchecked`, which names each as
what a strict parse does not check.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'ExecConstraints(resultRelInfo' src/backend/commands/copyfrom.c src/backend/commands/copy.c
grep -n 'case DOM_CONSTRAINT_CHECK' src/backend/utils/adt/domains.c
grep -n '"CONSTRAINT %s "\|ADD CONSTRAINT %s %s;\\n"\|"\\n\\tCONSTRAINT %s %s"' src/bin/pg_dump/pg_dump.c
grep -n -A1 '!constr->conislocal && !tbinfo->ispartition' src/bin/pg_dump/pg_dump.c
grep -n 'separate = !validated' src/bin/pg_dump/pg_dump.c
```

It prints the `COPY`'s constraint check, the domain's, every form
`pg_dump` writes a `CHECK` in, the partition exception and what it holds
apart.

---

## I78 — Seven internal types' input functions refuse every value

**Claim.** `pg_node_tree_in`, `pg_ndistinct_in`, `pg_dependencies_in`,
`pg_mcv_list_in`, `brin_bloom_summary_in`, `brin_minmax_multi_summary_in`
and `gtsvectorin` raise an error (`0A000`) whatever text they are handed, so
a `COPY` field of `pg_node_tree`, `pg_ndistinct`, `pg_dependencies`,
`pg_mcv_list`, `pg_brin_bloom_summary`, `pg_brin_minmax_multi_summary` or
`gtsvector` fails the restore unless it is `\N`. Each type has an output
function, so a table holding one — `CREATE TABLE … AS SELECT` from a catalog
— dumps values no server reads back. The two `pg_brin_*` types exist from v14.

**Proof.** `src/backend/utils/adt/pseudotypes.c`,
`PSEUDOTYPE_DUMMY_INPUT_FUNC(pg_node_tree)`; `src/backend/statistics/`
`mvdistinct.c`, `dependencies.c` and `mcv.c`; `src/backend/access/brin/`
`brin_bloom.c` and `brin_minmax_multi.c` (v14 on);
`src/backend/utils/adt/tsgistidx.c`, `gtsvectorin`, which says `gtsvector_in
not implemented` to v15 and `cannot accept a value of type gtsvector` from v16.
Each body is one `ereport(ERROR, …)`.

**Observed.** Nothing was asked of a server.

**Scope limit.** The supported majors; a later one may give a type an input
function, as statistics import may.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `grammar::input::text_grammar`, whose `TextGrammar::RefusesAll`
refuses every non-NULL field of these types.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'DUMMY_INPUT_FUNC(pg_node_tree)' src/backend/utils/adt/pseudotypes.c
grep -n -A8 '^pg_ndistinct_in\|^pg_dependencies_in\|^pg_mcv_list_in\|^brin_bloom_summary_in\|^brin_minmax_multi_summary_in\|^gtsvectorin' -r src/backend | grep -c 'ereport(ERROR'
```

It prints the dummy input function, and `6` (`4` before v14): one error per
function, each its body's first statement.

---

## I79 — `charin` and `textin` refuse nothing, nor `xidin`, `xid8in` and `cidin` before v16

**Claim.** `charin` (`"char"`) takes the first byte of its text, or from v15
a `\ooo` octal escape, and refuses nothing; `refcursor`'s input function is
`textin`, which refuses nothing. On v13 to v15 `xidin`, `xid8in` and `cidin`
take `strtoul` or `strtou64` of the text, base 0, with no end pointer and no
error check, so they refuse nothing either: `abc` is `0`. v16 to v18 read
them through `uint32in_subr` and `uint64in_subr`, as `oidin` (I66), refusing
trailing garbage and a value past the width.

**Proof.** `src/backend/utils/adt/char.c`, `charin`; `pg_type.dat`'s
`refcursor` row (`typinput => 'textin'`) and `varlena.c`'s `textin`;
`src/backend/utils/adt/xid.c`, `xidin`, `xid8in` and `cidin`, compared at
v15.19 and v16.15. The change is upstream `eb8312a22a8` ("Detect bad input
for types xid, xid8, and cid", 2022-12-27), absent from v13.23 to v15.19.

**Observed.** On the koji replica (16), `'abc'::xid` is refused as invalid
input syntax and `'4294967296'::cid` as out of range; `' 0x10 '::cid` reads
`16`. No v13 to v15 server was asked.

**Scope limit.** Encoding validity, which `COPY` checks of every field before
any input function, is not an input function's refusal.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `grammar::input::text_grammar`, whose `TextGrammar::RefusesNothing`
reads a field of these types and refuses none, a field being refused only
where every supported major refuses it.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
sed -n '/^charin/,/^}/p' src/backend/utils/adt/char.c
grep -n -A1 "typname => 'refcursor'" src/include/catalog/pg_type.dat
sed -n '/^xidin/,/^}/p;/^xid8in/,/^}/p;/^cidin/,/^}/p' src/backend/utils/adt/xid.c
```

It prints `charin` with no error, `refcursor`'s `textin`, and the three
functions — passing `NULL` as the end pointer and checking nothing to v15,
calling `uint32in_subr`/`uint64in_subr` from v16.

---

## I80 — `int2in`, `int4in` and `int8in` read a signed decimal between blanks, and from v16 a prefixed or underscored one

**Claim.** v13 to v15 read, between runs of blanks, an optional sign and one
or more decimal digits, and refuse every other text. From v16 they read every
text those did, and also a `0x`, `0o` or `0b` prefix after the sign, with at
least one digit of its radix, and an underscore between two digits — after a
prefix too, but never opening a decimal. A value past the width is refused
(I60), as syntax before v16 where it is prefixed.

**Proof.** `pg_strtoint16`, `pg_strtoint32` (`src/backend/utils/adt/numutils.c`)
and `scanint8` (`int8.c`, before v15) or `pg_strtoint64`: `isspace`, a sign,
`isdigit` at least once, `isspace`, end. From v16 `pg_strtoint16_safe`,
`32` and `64`, whose slow path reads the prefixes and underscores; v17 and
v18 differ from v16 in how they negate alone.

**Observed.** Every integer case of `key/tests.rs`'s
`a_field_no_reader_reads_is_refused_only_where_every_major_refuses_it`, put to
each of the three types in a `postgres:<major>-trixie` container at all six
majors: `0x1F`, `0x_1F`, `0_1` and ` -0x1_F ` are read from v16 only; `_1`,
`1_`, `1__000`, `0x`, `0x1F_` and `0x__1` at none; `\v12` and `\f12\r` at all.

**Scope limit.** `isspace` is the server's locale's; this build takes C's six
blanks, which every locale a server runs in agrees on below `0x80`.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source
and server).

**Relied on by:** `value::int::int_unread`, which refuses a field of the three
types its reader does not read where v16's grammar or the width refuses it,
so only where every major does.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^pg_strtoint32(_safe)?\(/,/^}/' src/backend/utils/adt/numutils.c | grep -n "isspace\|'_'\|'x'\|'o'\|'b'"
```

It prints the two blank skips, and from v16 the three prefixes and the
underscore checks.

---

## I81 — `float4in` and `float8in` read what glibc's `strtof` and `strtod` read between blanks

**Claim.** Each skips blanks, refuses an empty remainder, and hands the rest
to the C library; what that converts, followed by nothing but blanks, is read,
subject to I59's range. glibc in the C numeric locale converts a sign and then
a decimal (digits with at most one point among them, at least one digit, an
`e` exponent only where a digit follows it), a hexadecimal number (`0x`, the
same shape in hex digits, a `p` exponent), `inf` or `infinity`, or `nan` with
an optional parenthesized tag of letters, digits and `_`, all in either case.
`0x` with no digit after it converts as `0`. Every other text is refused.

**Proof.** `float4in_internal` and `float8in_internal`
(`src/backend/utils/adt/float.c`): `isspace`, the empty check, `strtof` or
`strtod`, its own spellings of `NaN` and the infinities only where the library
converts nothing, then `isspace` and end. The backend keeps `LC_NUMERIC` at
`C` (`src/backend/main/main.c`), so the point is `.`. The grammar is the same
at every major; v13 also corrects a Solaris `strtod`.

**Observed.** Every float case of `key/tests.rs`'s
`a_field_no_reader_reads_is_refused_only_where_every_major_refuses_it`, put to
both types in a `postgres:<major>-trixie` container (glibc 2.41) at all six
majors, alike at each: `0x1.8p1`, `0x.8`, `nan(abc_1)` and `\t-1.5e3\n` are
read; `1e`, `0x`, `0x1p`, `nan(a-b)`, `infinit`, `1_0` and `.e1` refused;
`0x1.fffffffffffff8p1023` and `0x1p-1075` refused as out of range and
`0x1.0000000000001p-1075` read as `double precision` alone.

**Scope limit.** glibc's. Another C library may convert less — a
hexadecimal number or a tagged `nan` — or round a hexadecimal number
otherwise.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source
and server).

**Relied on by:** `value::float::float_unread`, which refuses a field or a filter
literal of either type its reader does not read where this grammar or I59's
range refuses it.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^float8in_internal/,/^}/' src/backend/utils/adt/float.c | grep -n 'isspace\|strtod\|endptr != .\\0.'
```

It prints the leading blank skip, the `strtod` call, the trailing skip and
the end check.

---

## I82 — `numeric_in` reads a decimal with an exponent between blanks, and v16 reads an exponent otherwise than v13 to v15

**Claim.** Between blanks, every major reads `NaN` in either case with no
sign, and an optional sign, then digits with at most one point among them,
at least one digit after an opening point, then an `e` exponent; v14 and
later read `Infinity` and `inf` in either case after an optional sign as
well. v13 to v15 read the exponent by `strtol`: blanks, a sign, at least one
digit, refusing a magnitude of `INT_MAX / 2` or more. v16 reads it as a sign
and at least one digit with no blank, an underscore between two digits,
refusing a magnitude past `PG_INT32_MAX / 2`; and an underscore between any
two digits of the number, never beside its point, and a `0x`, `0o` or `0b`
integer, the underscore allowed after the prefix. So `1e 5` and `1e -5` are
read before v16 and refused from it, and `0e1073741823` the other way: no
major's grammar holds every other's.

**Proof.** `numeric_in` and `set_var_from_str`
(`src/backend/utils/adt/numeric.c`) at v13.23, v14.24 (the infinities) and
v16.15 (`set_var_from_non_decimal_integer_str`, the exponent loop); v15
differs from v14 only in a negative scale's typmod, and v17 and v18 from v16
in nothing these functions do.

**Observed.** Every `numeric` case of `key/order/tests.rs`'s
`a_field_no_reader_reads_is_refused_only_where_every_major_refuses_it`, put to
`numeric_in` with no typmod, with `numeric(10,2)`'s and from v15 with
`numeric(3,-2)`'s, in a `postgres:<major>-trixie` container at all six
majors: `1e 5`, `1e\t5` and `1e -5` read by v13 to v15 alone; `0e1073741823`,
`1_000.000_1`, `0x_1F` and `1e1_0` by v16 to v18 alone; `1e- 5`, `-NaN`,
`1._5` and `1e_10` by none. Called by a cast of a literal it is handed no
typmod, the cast applying it after, which is not how `COPY` reads a field:
`1e-16384` as `numeric(10,2)` is refused by the cast and read by `COPY`.

**Scope limit.** `isspace` is the server's locale's, as in I80.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source
and server).

**Relied on by:** `value::numeric::numeric_spelling_v14` and
`value::numeric::numeric_spelling_v16`, each reading one side of the change, so that
`value::numeric::numeric_unread` refuses a field of a `numeric` column its reader
does not read only where both sides do.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
awk '/^set_var_from_str\(/,/^}/' src/backend/utils/adt/numeric.c | grep -n "strtol\|INT_MAX / 2\|'_'"
```

It prints `strtol` and `INT_MAX / 2` before v16, and from v16
`PG_INT32_MAX / 2` and the underscore checks.

---

## I83 — `date_in`, `time_in`, `timetz_in` and the timestamp inputs read `ParseDateTime`'s fields, a word as a zone first, and v16 and v18 read less than before

**Claim.** Each input splits its text by `ParseDateTime` — into at most 25
fields within a work buffer of 129 bytes (`date`, `time`, `timetz`) or 153
(the timestamps), a byte that is no blank, digit, letter, sign or punctuation
refusing it — and reads the fields by `DecodeDateTime` (`date`, the
timestamps) or `DecodeTimeOnly` (the times), then checks its own range. What
the restoring server holds decides some texts: `DateStyle`'s field order reads
a short number; a word is looked up as a zone abbreviation before it is read
as a keyword — in the session zone's names from v18 and the
`timezone_abbreviations` file, of which only the shipped `Australia` names a
keyword, `SAT` — and, naming neither, is read by `pg_tzset` as a zone name,
as a word with punctuation (`america/new_york`, `est5edt`) is once a month
and day are read: a file under the zone directory, every hidden name skipped,
or a POSIX zone spec, whose offsets run to 167 hours; and the session zone's
offset applies where the text names none, which `TimeZone = 'FOO24'` takes
a week from UTC. The majors differ thus: to v15 a unit word (`y`, `m`, `d`,
`h`, `mm`, `s`) labels the number after it (`y2001m02d04`) and one with none
after it is ignored (`2020-01-01 y`), which v16 refuses; v15 reads a point
after the seconds with no digit; v16 adds `+infinity`; to v17 a run-together
time after `t` is read by `atoi` whatever it holds, which v18 refuses, and
v18 reads a timestamp whose time carries it across 2000-01-01 from a date
before it (`1999-12-30 995959`), which v13 to v17 refuse.

**Proof.** `src/backend/utils/adt/datetime.c` at each release: `ParseDateTime`
is alike at all six; `DecodeDateTime` and `DecodeTimeOnly` read the `ptype`
labels before v16 (upstream `5b3c5953`, "Tighten error checks in datetime
input, and remove bogus "ISO" format"); `ParseFraction` reads a bare point from v15 and
`DecodeNumberField` and `ParseFraction` refuse a non-digit from v18 (upstream
`e5d64fd6545`, "Tighten parsing of datetime input");
`DecodeTimezoneAbbrev` runs before `DecodeSpecial`, and from v18 asks
`TimeZoneAbbrevIsKnown` first. `src/timezone/pgtz.c`'s `pg_tzset`,
`pg_open_tzfile` and `scan_directory_ci`, and `localtime.c`'s `tzparse`.
`src/backend/utils/adt/timestamp.c`'s `tm2timestamp` divides back to find an
overflow to v17 and refuses a time across the epoch from a date before it;
v18 checks the arithmetic. `src/timezone/tznames/Australia` defines `SAT`;
no other shipped file and no abbreviation in the tzdata names a keyword, and
none will: tzdata's `theory.html` ("Time zone abbreviations") allows three to
six characters, alphabetic ones only "in common use among English-speakers"
and numeric (`-05`) otherwise, so its abbreviations are as closed as
PostgreSQL's files (D55).

**Observed.** A differential run of 84,000 generated texts — 252,000 cases,
each text put to every input it suits — in a `postgres:<major>-trixie`
container at all six majors, under each `DateStyle` order with `Default`,
`Australia` and a file naming each word no keyword names as a fixed
abbreviation, beside a zone file `Foo/Bar`: `value::datetime::grammar::datetime_reads`
read every case some server read and refused every case none read but those a
zone named with punctuation decides, which no file of the run named, and a
timestamp at its range's edge. `y2001m02d04`, `2020-01-01 y` and `12:00 m`
are read to v15 only, `2020-01-01 t abcd-05` to v17 only, `1999-12-30 995959`
by v18 only; `2020-01-01 mon sat` only under `Australia`; `2020-01-01 foo5`
(a POSIX spec) at every major, and `2020-01-01 foo//bar` at none; under
`TimeZone = 'FOO24'` v18 reads `4714-11-23 BC` as a `timestamptz`, and
refuses a `TimeZone` of `FOO-168`. `value/datetime/grammar/tests.rs`'s
`a_text_is_read_exactly_where_some_major_reads_it_under_some_setting` holds
a sample with the majors reading each.

**Scope limit.** Zone names are taken as open and abbreviations as closed
(D55): a word no keyword names may name a zone some tzdata holds, and a file
of the server's own making that
names another keyword is not taken to exist, so `BC` stays the era, as I61
reads it. A `double` converted to an integer is converted as x86-64 converts
one past its range, and `strtod` is glibc's (I81). A byte past `0x7F` is
classed by the server's locale, so a text holding one is taken as read.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source
and server).

**Relied on by:** `value::datetime::grammar::datetime_reads`, which refuses a field of the
five types only where no major reads it under any of these settings, a reader
in `decode` having read no value from it; and `value::datetime::date_days`,
`value::datetime::time_of_day_micros`, `value::datetime::timestamp_micros_wide` and
`key::order::timetz_key`, which refuse a text they read a value from past its
input's work buffer, a part's leading zeros running it out.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'case DTK_YEAR:\|reject consecutive unhandled units\|strspn(str, "0123456789.")\|TimeZoneAbbrevIsKnown(lowtoken' src/backend/utils/adt/datetime.c
grep -n 'char.*workbuf\[' src/backend/utils/adt/date.c src/backend/utils/adt/timestamp.c
grep -n 'define MAXDATELEN\|define MAXDATEFIELDS' src/include/utils/datetime.h
awk '/^tm2timestamp\(/,/^}/' src/backend/utils/adt/timestamp.c | grep -n 'pg_mul_s64_overflow\|date < -1'
kw=$(awk '/^static const datetkn datetktbl\[\]/,/^};/' src/backend/utils/adt/datetime.c | grep -o '{"[a-z0-9]*"' | tr -d '{"')
grep -ho '^[A-Za-z]\+' src/timezone/tznames/* | tr A-Z a-z | sort -u | grep -Fx -f <(echo "$kw")
find /usr/share/zoneinfo -type f ! -path '*/posix/*' ! -path '*/right/*' -exec zdump -v {} + 2>/dev/null | awk '{print $14}' | grep -x '[A-Za-z]*' | tr A-Z a-z | sort -u | grep -Fx -f <(echo "$kw")
```

The first prints the labelled year to v15, the unit checks from v16, the
digit check from v18 and the session zone's lookup from v18; the next two the
work buffers, `MAXDATELEN + 1` in `date.c`'s three inputs, `MAXDATELEN +
MAXDATEFIELDS` in the timestamps' and `interval_in`'s 256 (I84), over `128` and
`25`; the one after `date < -1` to v17 and the checked product from v18. The last two print each
keyword a shipped abbreviation file names, `sat` alone and matching
`value::datetime::grammar::SHADOWED_KEYWORDS`, and each the installed tzdata uses as an
abbreviation in force, none; `zdump` rather than `tzdata.zi`, whose `%s`
crossed with every rule letter spells `AT` where no zone ever used it.

---

## I84 — `interval_in` reads `DecodeInterval`'s fields, then ISO 8601; v15 bounds what v13 and v14 wrap, and v17 reads less than before

**Claim.** `interval_in` splits its text by `ParseDateTime` (a 256-byte work
buffer), reads the fields right to left by `DecodeInterval`, a number taking
the unit after it or, with none, the column's field qualifier's last field,
and `a:b` as minutes and seconds under `minute to second`, and on a bad format reads the whole text by `DecodeISO8601Interval`
(`P1Y2M3DT4H`, `P0001-02-03T04:05:06`, its numbers by `strtod`), then refuses
a month total past `int32`. `IntervalStyle = sql_standard` changes signs and
nothing read. v13 and v14 add each part into an `int`, wrapping, and a
`double` into one as x86-64 converts it, so `4294968 millennium` is 704 years
and `P-nanD` is read; v15 refuses each overflow. v17 reads `infinity`, ignores
`at` and `on` and refuses a unit with no number before it, consecutive units
and `ago` before the end, which v13 to v16 read (`1 day h`, `1 day  day`).
The qualifier's precision then rounds the time part, which v17 refuses past
`int64` and v13 to v16 wrap.

**Proof.** `src/backend/utils/adt/datetime.c`'s `DecodeInterval`,
`DecodeTimeForInterval` (`DecodeTime` before v15), `DecodeISO8601Interval`
and `ParseISO8601Number`, and `timestamp.c`'s `interval_in` and
`itmin2interval` (`tm2interval` before v15), at each release: v15's rework is
upstream `e39f9904671` ("Fix overflow hazards in interval input and output
conversions"), v17's the infinite intervals and `617f9b7d4b1` ("Tighten unit
parsing in internal values"); the qualifier's range in `DecodeInterval`'s
`switch (range)` and `DecodeTimeCommon`, its precision in
`AdjustIntervalForTypmod`.

**Observed.** I83's differential run, its 42,000 `interval` texts put to
`interval` and to each qualifier from `year` to `minute to second` under both
styles: `value::datetime::grammar::interval_reads` agreed with every server on every one.
`4294968 millennium` and `P-nanD` are read by 13 and 14 alone, `1 day h` and
`1 day  day` by 13 to 16, `1 day at` by 17 and 18, `3000000000` from 15 and
never as an `interval year`, `100:30` but as an `interval minute to second`.
A second run put 3,000 texts to each of the thirteen qualifiers, to none, and
to `interval(0)` and `interval second(0)`, each alone: `interval_reads` under
the column's qualifier agreed on all 48,000, no precision deciding one
(`runs/interval-qualifier-oracle/`, machine-local).

**Scope limit.** I83's on conversions and bytes past `0x7F`.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source
and server).

**Relied on by:** `value::datetime::grammar::interval_reads`, which refuses an `interval`
field only where no major reads it under any style and its column's
qualifier (`declared::IntervalQualifier`); and `value::datetime::interval_parts`,
which refuses a text it reads a value from past the work buffer.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'AdjustYears(val, 1000\|tm_year += val \* 1000\|parsing_unit_val = true\|"ago" is only allowed\|MINUTE TO SECOND interval' src/backend/utils/adt/datetime.c
grep -n 'pg_add_s64_overflow(interval->time,' src/backend/utils/adt/timestamp.c
```

The first prints the wrapping millennium to v14, the checked one from v15,
from v17 the unit and `ago` checks, and at every major the `mm:ss` reading;
the second the checked rounding, from v17.

---

## I85 — No role is named `public`, and `pg_default` is the default tablespace's name alone

**Claim.** A role cannot be named `public`: `gram.y`'s `RoleSpec` reads the
identifier `public`, quoted or not, as the pseudo-role, and `RoleId` refuses
it, so `CREATE ROLE` and `ALTER ROLE … RENAME TO` refuse it in either spelling.
`PUBLIC`, quoted, is an ordinary role name, which `fmtId` writes quoted. A
tablespace name with the prefix `pg_` is refused by `IsReservedName`, a
case-sensitive test, so `pg_default` names only the built-in default
tablespace while `PG_DEFAULT` is an ordinary name. A TOC header's `Owner:`
and `Tablespace:` fields hold the name raw (I18), unquoted whatever its case.

**Proof.** `src/backend/parser/gram.y`'s `RoleSpec` (`strcmp($1, "public")`)
and `RoleId` (`role name "%s" is reserved`); `src/backend/catalog/catalog.c`'s
`IsReservedName`, called by `tablespace.c`'s `CreateTableSpace` and
`RenameTableSpace`.

**Observed.** A 16.15 server refused `CREATE ROLE "public"` and `CREATE
TABLESPACE pg_x`, and created a role `"PUBLIC"` and a tablespace
`"PG_DEFAULT"`, which its `pg_dump` wrote as `Owner: PUBLIC; Tablespace:
PG_DEFAULT`, `OWNER TO "PUBLIC"`, `SET default_tablespace = "PG_DEFAULT"` and
`TO "PUBLIC"` beside the pseudo-role's bare `TO PUBLIC` — the dump
`tests/map.rs`'s
`a_role_named_public_and_a_tablespace_named_pg_default_are_kept` holds.

**Scope limit.** A superuser with `allow_system_table_mods` may create or
rename a tablespace into `pg_`; one renaming the built-in default away and
another to `pg_default` would be dropped from the inventory.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source);
v16.15 (server).

**Relied on by:** `ddl::refs::insert_role` and `ddl::refs::insert_tablespace`,
which drop exactly `public` and `pg_default` from the inventory.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'strcmp(.1, "public") == 0\|errmsg("role name \\"%s\\" is reserved",' src/backend/parser/gram.y
grep -n -A4 '^IsReservedName' src/backend/catalog/catalog.c
grep -n 'IsReservedName' src/backend/commands/tablespace.c
```

---

## I86 — `COPY` checks a partition's bound and its ancestors', and routes through a partitioned table by its partitions'; `pg_dump` writes each bound before the data

**Claim.** A `COPY` into a partition checks each row against its partition
constraint, which holds its own bound and every ancestor's that is a
partition too, refusing a row outside it (`23514`); one into a partitioned
table routes each row to the partition whose bound admits it, checking the
target's constraint first where it is itself a partition, and refuses a row
no partition admits (`23514`). A bound compares the partition key, which may
be an expression, under its operator classes and collations — nothing the
field alone decides. Every supported `pg_dump` writes a partition as a plain
`CREATE TABLE` with every column, its `NOT NULL`s and its `CHECK`s, and its
bound as `ALTER TABLE ONLY <parent> ATTACH PARTITION <partition> <bound>;`,
`<bound>` being `pg_get_expr(relpartbound)` — `FOR VALUES IN (…)`, `FROM (…)
TO (…)`, `WITH (modulus …, remainder …)` or `DEFAULT` — before any data: in
the table's own entry at v13, and in a `TABLE ATTACH` entry of the pre-data
section from v14. None writes `CREATE TABLE … PARTITION OF`.

**Proof.** `src/backend/commands/copyfrom.c` (`copy.c` at 13), `CopyFrom`'s
`ExecPartitionCheck` where the target is a partition and no route was taken,
and `ExecFindPartition` where it is partitioned;
`src/backend/executor/execPartition.c`, `ExecFindPartition`'s check of a root
that is a partition and its `no partition of relation "%s" found for row`;
`src/backend/utils/cache/partcache.c`, `generate_partition_qual`'s "Add the
parent's quals". `src/bin/pg_dump/pg_dump.c`: `dumpTableSchema`'s `ALTER
TABLE ONLY %s ATTACH PARTITION %s %s;` at v13 and `dumpTableAttach`'s from
v14 (`SECTION_PRE_DATA`), `shouldPrintColumn`'s `|| tbinfo->ispartition`, and
the `ispartition` arms printing a `NOT NULL` and a `CHECK`.

**Observed.** `fixtures/<13–18>/partitions/default.sql` holds `ALTER TABLE
ONLY public.evt ATTACH PARTITION public.evt_a FOR VALUES IN ('a');` and the
hash partitions' `FOR VALUES WITH (modulus 2, remainder 0)` before the first
`COPY`, at every major.

**Scope limit.** A `DETACH PARTITION` before the data, which no `pg_dump`
writes, is not followed. A partition declared `PARTITION OF` takes its
parent's columns, which no lookup reaches (`KD102`).

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source);
the fixtures at every major (observed).

**Relied on by:** `ddl::table::parse_alter_table_reference` and
`parse_create_table`, which read a partition's parent and bound into
`TableDef::partition_of`; `gather::strict::strict_unchecked`, which names a block's
bounds and its routing as unchecked.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'ATTACH PARTITION %s %s\|SECTION_PRE_DATA\|tbinfo->ispartition' src/bin/pg_dump/pg_dump.c
grep -n 'ExecPartitionCheck\|ExecFindPartition' src/backend/commands/copyfrom.c
grep -n 'relispartition\|found for row' src/backend/executor/execPartition.c
grep -n "Add the parent's quals" src/backend/utils/cache/partcache.c
```

## I87 — `pg_dump` leaves `pg_restore`'s `--role`, `--single-transaction` and `--transaction-size` unset in the plain output it writes

**Claim.** A plain dump is written by the archiver's `RestoreArchive` under
the `RestoreOptions` `pg_dump` builds, which never sets `use_role`,
`single_txn` or `txn_size`. So no plain dump `pg_dump` or `pg_dumpall` writes
holds `_doSetFixedOutputState`'s `SET ROLE` or `RestoreArchive`'s
`COMMIT;\nBEGIN;\n` between transaction-size batches; only `pg_restore`, given
those options, writes them.

**Proof.** `src/bin/pg_dump/pg_dump.c`, `main`: `ropt = NewRestoreOptions()`,
which `pg_malloc0`s it, then one assignment per option `pg_dump` passes on,
none of them `use_role`, `single_txn` or `txn_size`. `pg_dump --role` sets the
connection's role in `setup_connection`, which writes nothing.
`src/bin/pg_dump/pg_restore.c` alone assigns `opts->use_role`,
`opts->single_txn` and (from v17) `opts->txn_size`. `pg_dumpall` runs
`pg_dump` for each database.

**Scope limit.** A file `pg_restore -f` writes from an archive is not a
`pg_dump` plain dump, and the generator takes none.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6.

**Relied on by:** `scripts/emitter_register.py`'s exemptions of `SET ROLE `
and `COMMIT;\nBEGIN;\n`, `EXEMPTIONS`.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"/src/bin/pg_dump
grep -n 'ropt->\(use_role\|single_txn\|txn_size\) *=' pg_dump.c pg_dumpall.c
grep -n 'opts->\(use_role\|single_txn\|txn_size\)' pg_restore.c
```

The first prints nothing; the second prints `pg_restore`'s assignments.

## I88 — `pg_dump` always writes its search path, so `_selectOutputSchema` writes nothing

**Claim.** `pg_dump` sets the archive's search path before anything is
printed, and `_selectOutputSchema` returns at its first test whenever one is
set, so no plain dump holds its `SET search_path = …, pg_catalog`. The search
path a dump holds is `dumpSearchPath`'s `SELECT pg_catalog.set_config(…)`.

**Proof.** `src/bin/pg_dump/pg_dump.c`, `main`: `dumpSearchPath(fout)`
unconditionally, beside `dumpEncoding` and `dumpStdStrings`; `dumpSearchPath`
ends `AH->searchpath = pg_strdup(qry->data)` ("in case we're doing plain text
dump"). `src/bin/pg_dump/pg_backup_archiver.c`, `_selectOutputSchema`: `if
(AH->public.searchpath) return;` before its append.

**Scope limit.** An archive older than the `SEARCHPATH` entry, restored by
`pg_restore`, takes the other branch; the generator takes none.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6.

**Relied on by:** `scripts/emitter_register.py`'s exemptions of
`_selectOutputSchema`'s literals, `EXEMPTIONS`.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"/src/bin/pg_dump
awk '/^main\(/,/^}/' pg_dump.c | grep -n 'dumpSearchPath(fout)'
awk '/^dumpSearchPath\(/,/^}/' pg_dump.c | grep -n 'AH->searchpath ='
awk '/^_selectOutputSchema\(/,/^}/' pg_backup_archiver.c | grep -n 'searchpath'
```

Each prints one line; the last is the early return, above the append.

## I89 — No default ACL has initial privileges, so 13 and 14's `buildDefaultACLCommands` never records one

**Claim.** `pg_init_privs` records the initial privileges of objects an
extension script or `initdb` creates, and an `ALTER DEFAULT PRIVILEGES` entry
is never among them. So the `binary_upgrade_set_record_init_privs` calls
`buildDefaultACLCommands` writes at 13 and 14 when a default ACL has initial
privileges are written by no dump; 15 removed the branch.

**Proof.** `src/bin/pg_dump/dumputils.c` at v15.19, `buildDefaultACLCommands`:
"There's no such thing as initprivs for a default ACL, so the base ACL is
always just the object-type-specific default." At v13.23 and v14.24 the
branch is `if (strlen(initacls) != 0 || strlen(initracls) != 0)`.
`src/backend/catalog/aclchk.c`, `SetDefaultACL`, records no initial privilege.

**Scope limit.** None; the fix-up exists only at 13 and 14.

**Verified against:** v13.23, v14.24, v15.19.

**Relied on by:** `scripts/emitter_register.py`'s exemptions of the two
`binary_upgrade_set_record_init_privs` literals, `EXEMPTIONS`.

**Re-verify.**

```sh
grep -n "no such thing as initprivs for a default ACL" "$POSTGRES_15_SOURCE_DIR"/src/bin/pg_dump/dumputils.c
awk '/^SetDefaultACL\(/,/^}/' "$POSTGRES_<N>_SOURCE_DIR"/src/backend/catalog/aclchk.c | grep -c 'recordExtensionInitPriv'
```

The first prints one line; the second prints `0`.

## I90 — psql keeps a raw CR inside a quoted literal or identifier as the value's byte, and reads one outside as whitespace

**Claim.** `pg_dump` writes a value's CR and LF raw inside a literal
(`appendStringLiteral`) or a quoted identifier (`fmtId`), so a value holding a
line break spans lines of the file. psql running a file reads it line by line,
stripping the `\n` alone, so a CR before it stays in the line; its lexer keeps
every byte of a quoted literal or `"…"` identifier, a CR included, and reads a
CR between tokens as whitespace. So the value a restore holds keeps every CR
ending a line inside the literal — in a CRLF file too, where each line break
inside it becomes CR LF — and a CR ending any other line changes nothing.

**Proof.** `src/fe_utils/string_utils.c`: `appendStringLiteral` copies every
byte but the one `SQL_STR_DOUBLE` doubles, and `fmtIdEnc` doubles `"` alone.
`src/bin/psql/command.c`, `process_file`: `fopen(filename, PG_BINARY_R)`.
`src/bin/psql/input.c`, `gets_fromFile`: strips a final `\n` and nothing
else. `src/fe_utils/psqlscan.l`: `xqinside [^']+`, `xeinside [^\\']+`,
`xdinside [^"]+`, and `space` holding `\r`.

**Observed.** The koji replica (PG16) run under `psql -f` on a CRLF file reads
`'a<CR><LF>b'` as `610d0a62`, `'c<CR><CR><LF>d'` as `630d0d0a64` and the
identifier `"x<CR><LF>y"` as `780d0a79`, the statement's other CRs read as
spacing.

**Scope limit.** A file psql reads from standard input is opened in text mode,
which on Windows drops each CR before a `\n`. A CR not ending a line is
psql's `newline` too, ending a `--` comment and continuing a literal across
it; `pg_dump` writes none outside a literal, a comment's being sanitized
(I18).

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source);
v16.15 (observed).

**Relied on by:** `scan.rs`, `Scanner::next_event`, which keeps such a CR
in the line it surfaces.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n 'fopen(filename, PG_BINARY_R)' src/bin/psql/command.c
grep -n "buffer->data\[buffer->len - 1\] == '\\\\n'" src/bin/psql/input.c
grep -n '^xqinside\|^xeinside\|^xdinside\|^space\|^newline' src/fe_utils/psqlscan.l
```

The first two print one line each; the third shows the three quoted bodies
excluding only their closing byte, and `\r` in `space` and `newline`.

## I91 — A restore holds each `COPY` row to its block's first row's line ending, and psql alone reads the `\.` line

**Claim.** psql restoring a plain dump hands a `COPY` block's lines to the
server as it reads them, splitting on LF alone, and the server's
`CopyReadLineText` fixes the block's line ending from its first row — LF,
CR LF, or a bare CR, by the first raw CR or LF in it — and refuses a later row
ending otherwise: a raw CR where rows end in LF, or one not before the LF where
they end in CR LF, as `literal carriage return found in data`, and an LF
without its CR as `literal newline found in data`, naming the row by
`COPY`'s line. A backslash takes the byte after it as data, a raw CR, LF or
tab included. The `\.` line is psql's to find, at a line start as `\.` LF or
`\.` CR LF in any block: psql 13, 14 and 18 do not send it, and 15–17 send it
to a server refusing one whose ending is not the block's, `end-of-copy marker
does not match previous newline style`. A `\.` at the file's end with no LF
after it psql does not find, and the server refuses it, `end-of-copy marker
corrupt` (`… is not alone on its line` at 18), or `\.` CR there as a
mismatched marker where rows end in LF and as a corrupt one where they end in
CR LF. A block of bare-CR rows is split at each CR, and ends at `\.` CR, past
which the server discards everything psql
sends — every line up to the next it reads as `\.`, or the file's end.

**Proof.** `src/backend/commands/copyfromparse.c` (`copy.c` at v13),
`CopyReadLineText`: `eol_type` set from `EOL_UNKNOWN` at the first CR or LF,
the two `literal … found in data` refusals, and `c == '\\'` consuming the next
byte; `CopyReadLine` discards the rest of a frontend copy after `\.`.
`CopyReadAttributesText` reads `\` before any byte but an escape letter or
digit as that byte. `src/bin/psql/copy.c`, `handleCopyIn`: `fgets` per line,
and the `"\\.\n"`/`"\\.\r\n"` test, ending the copy before the line is sent at
13 and 14, after it is buffered at 15–17, and with it removed at 18.

**Observed.** The koji replica (PG16) under psql 16's `psql -f -`: a `\r\n`
row in an LF block and a bare CR inside a CR LF one are refused as a literal
carriage return at line 2, an LF row in a CR LF block as a literal newline;
`1\<CR><LF>` in an LF block reads `310d` and `2\<CR><CR><LF>` in a CR LF one
`320d`; `\.` LF ending a CR LF block and `\.` CR LF ending an LF one are
refused as a mismatched marker, and accepted in a block of no rows; `1<CR>2<CR>\.<CR><LF>`
loads two rows and discards the statement after it; `1\<LF>2` reads `310a32`
and `1\<TAB>2` as one field; a file ending `\.` with no LF is refused as a
corrupt marker, with rows or without, and one ending `\.` CR, its rows ending
in LF, as a mismatched one.

**Scope limit.** What psql reads; a restore through another client is not
covered. pgdt reads every `\.` line psql finds as the block's end, the
restoring psql's major being outside the file.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source);
v16.15 (observed).

**Relied on by:** `scan.rs`, `Scanner::next_event` and `RowEnding`;
`scan/piece.rs`, `BlockEndings` and `Unended`.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
f=src/backend/commands/copyfromparse.c; [ -f $f ] || f=src/backend/commands/copy.c
grep -n 'eol_type = EOL_\|literal carriage return found\|literal newline found\|considered an eof-of copy\|marker corrupt\|not alone on its line' $f
grep -n -A4 'memcmp(fgresult, "\\\\.\\n", 3)\|strcmp(buf, "\\\\.\\n")' src/bin/psql/copy.c
```

The first shows `eol_type` fixed as CR LF, CR and LF, the two refusals in
each form, the backslash skip and the marker refused without its line end; the second the marker test and whether the line
is dropped, buffered or removed after it.

## I92 — Two text types meet as `text` or as `bpchar`, and two containers compare only where the types beneath them are one

**Claim.** Two statements about `a < b` across two declared types:

- **A `character(n)` against a `text` or a `name` is compared as `text`**,
  the `character(n)` cast by `rtrim1`, which drops its trailing blanks, and
  the other side's kept. **Against a `character varying` it is compared as
  `bpchar`**, the `character varying` binary-coerced, so `bpcharcmp` drops
  both sides' trailing blanks (I38). A `text`, a `name` and a `character
  varying` compare as `text` among themselves.
- **Two containers compare only where the types beneath them are one.**
  `array_cmp` refuses two arrays of different element types, `record_cmp` two
  records whose columns at one position are of different types — a domain
  differing from its base — and the range and (from v14) multirange
  operators take `anyrange` and `anymultirange`, so two range types over one subtype
  resolve no operator. At the top, `record_cmp` compares two composite
  types whose column types are one, and a domain over a range is cast to
  its base. A typmod never decides: `numeric(5,1)[]` compares with
  `numeric[]`.

**Proof.** `src/include/catalog/pg_cast.dat`: `bpchar` to `text` by
`text(bpchar)`, implicit, which `pg_proc.dat` binds to `rtrim1`; `varchar` to
`bpchar` and to `text`, implicit and binary (`castmethod => 'b'`). `text` is
its category's preferred type (`pg_type.dat`, `typispreferred`), which
`func_select_candidate` (`src/backend/parser/parse_func.c`) favours where
each candidate matches one argument exactly: `bpchar < text` resolves
`text`'s operator, `bpchar < varchar` `bpchar`'s, `varchar` being no
preferred type. `src/backend/utils/adt/rowtypes.c`, `record_cmp`: `cannot
compare dissimilar column types` where `atttypid` differs;
`src/backend/utils/adt/arrayfuncs.c`, `array_cmp`: `cannot compare arrays
of different element types`; `pg_operator.dat`: `<` over `anyrange` and
`anymultirange`.

**Observed.** The koji replica (PG16) in a rolled-back transaction:
`'a'::char(3) < 'a '::text` and `< 'a '::name` are true, `= 'a '::varchar`
is true; `r1 < r2` and `r1_multirange < r2_multirange`, two ranges over
`float8`, resolve no operator; a domain over `r1` compares with `r1`;
records `(integer, integer[])` against `(integer, dint)`, `dint` a domain
over `integer[]`, and two composites each holding one of two composites of
one shape, raise `cannot compare dissimilar column types`; `c1[] < c3[]`, two
composites of one shape, resolves no operator, where `c1 < c3` compares;
`numeric(5,1)[] '{1.5}' < numeric[] '{1.50,2}'` is true.

**Scope limit.** Operators the catalog resolves without a setting; a
collation conflict between two columns is outside it (pgdt compares text
bytewise, `KD7`). A pair resolved only under `TimeZone` is no answer.

**Verified against:** v13.23, v16.15, v18.6 (source); v16.15 (observed).

**Relied on by:** `pgdt-codec`'s `key/relate.rs`, `postgres`, `NestedOrder`
and `nested`; `compare/walk.rs`, `at_position`.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n "castsource => 'bpchar', casttarget => 'text'\|castsource => 'varchar', casttarget => 'bpchar'" src/include/catalog/pg_cast.dat
grep -n -B3 "prosrc => 'rtrim1'" src/include/catalog/pg_proc.dat
grep -n 'dissimilar column types' src/backend/utils/adt/rowtypes.c
grep -n 'arrays of different element types' src/backend/utils/adt/arrayfuncs.c
grep -n "oprname => '<', oprleft => 'any\(multi\)\?range'" src/include/catalog/pg_operator.dat
```

The first shows both casts implicit, `bpchar`'s through `text(bpchar)`; the
second that function bound to `rtrim1`; the rest each refusal and the two
polymorphic operators.

---

## I93 — A partitioned table holds no row of its own, and a load-via-root header always names one

**Claim.** A partitioned table has no storage: every row loaded into it is
routed to a partition, so `SELECT … FROM ONLY <partitioned table>` answers no
row on any restore. A table with a partition attached is partitioned, and so
is the table a `--load-via-partition-root` block's header names, that being
the topmost ancestor of a partition.

**Proof.** `RELKIND_HAS_STORAGE` (`src/include/catalog/pg_class.h`) excludes
`RELKIND_PARTITIONED_TABLE`; a row inserted into one is routed by
`ExecFindPartition` (`src/backend/executor/execPartition.c`), which raises `no
partition of relation … found for row` rather than keep it. Attaching a
partition refuses a parent that is not `RELKIND_PARTITIONED_TABLE`
(`tablecmds.c`, `"%s" is not partitioned`), and a partition takes no
`INHERITS` parent nor gives one (`cannot inherit from partition`, `cannot
inherit from partitioned table`). `pg_dump` writes the header of a
load-via-root block from `getRootTableInfo`, which walks `parents[0]` while
`ispartition`, ending at a partitioned table, and writes no `TABLE DATA` for
a partitioned table (`/* Skip partitioned tables (data in partitions) */`,
I2).

**Observed.** The answers committed beside `fixtures/<major>/inheritance/`
and `partitions/` at every routine major (D130): `SELECT … FROM ONLY` of
`reading`, `reading_2020` and each `partitions` root answers no row, in every
flag set answered.

**Scope limit.** Declarative partitioning; an `INHERITS` parent holds rows of
its own and is outside it.

**Verified against:** v13.23, v18.6 (source); 13–18 (observed, the oracle).

**Relied on by:** `pgdt-query`'s `dump/descendants.rs`, `table_read`, a
partitioned table never refused read alone; `dump.rs`, `Table::read`, a
load-via-root block's rows never its header's table's own.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n -A6 'define RELKIND_HAS_STORAGE' src/include/catalog/pg_class.h
grep -n 'no partition of relation' src/backend/executor/execPartition.c
grep -n 'is not partitioned"\|cannot inherit from partition' src/backend/commands/tablecmds.c
grep -n -A15 '^getRootTableInfo' src/bin/pg_dump/pg_dump.c
grep -n -A2 'Skip partitioned tables' src/bin/pg_dump/pg_dump.c
```

The first lists no partitioned table, the second shows the refusal, the third
both checks, the fourth the walk ending at a non-partition.

## I94 — A restore's error quotes a field by its first 100 bytes, clipped to whole characters, `...` after

**Claim.** Where a `COPY` row's field is refused, the restore's error context
quotes the field's text — unescaped, as its input function was handed it —
whole up to 100 bytes, and past that its longest head of whole characters
within 100 bytes followed by `...`. A NULL is quoted as `null input`.

**Proof.** `CopyFromErrorCallback` quotes `cur_attval`, the de-escaped field
`NextCopyFrom` hands the input function, through `limit_printout_length`
(`CopyLimitPrintoutLength` from v17): `MAX_COPY_DATA_DISPLAY` 100, the string
returned whole where `strlen` is within it, else clipped by `pg_mbcliplen`,
which in a multibyte encoding takes characters while the next fits within the
limit, and `"..."` appended. `src/backend/commands/copyfrom.c` (`copy.c` at
v13); `pg_encoding_mbcliplen` in `src/backend/utils/mb/mbutils.c`.

**Observed.** postgres:13.23, 16.15 and 18.6 in a UTF-8 database: a `COPY`
into a `varchar(3)` of `\t` and 150 `é` is refused, its context quoting 102
bytes, the tab, 49 `é` and `...`.

**Scope limit.** A UTF-8 database, the only encoding pgdt reads
(`pg-dump-compatibility.md`); a single-byte encoding clips at 100 bytes.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source);
v13.23, v16.15, v18.6 (observed).

**Relied on by:** `pgdt-core`'s `copy.rs`, `printout_head`, which
`FieldRefusal::value` and so `Error::FieldRefused` and
`ColumnRefusals::first` quote by, and `printout`, its unescaped text's
counterpart, which `Error::FieldDecode` quotes by.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
f=src/backend/commands/copyfrom.c; [ -f $f ] || f=src/backend/commands/copy.c
grep -n -A20 'define MAX_COPY_DATA_DISPLAY' $f
grep -n 'PrintoutLength(cstate->cur_attval)\|printout_length(cstate->cur_attval)' $f
grep -n -A20 '^pg_encoding_mbcliplen' src/backend/utils/mb/mbutils.c
```

The first shows the limit, the fast path, the clip and `...`; the second the
field quoted through it; the third the clip ending before a character that
would pass the limit.

## I95 — A range type's `collation` parameter is written only where it differs from its subtype's, and its bounds compare under it

**Claim.** A range type over a collatable subtype has a collation of its own,
`pg_range.rngcollation`: the one its `CREATE TYPE … AS RANGE` stated, or its
subtype's `typcollation` where it stated none. `pg_dump` writes
`collation = <collation>` into the range's body exactly where the two differ,
in `fmtQualifiedDumpable`'s form, as I37's `COLLATE` clause is
(`pg_catalog."C"`). The server compares a range's bounds — and so its
multirange companion's — under that collation, whatever a column of it states,
a range type being no collatable type a column's `COLLATE` could reach.

**Proof.** `dumpRangeType` (`src/bin/pg_dump/pg_dump.c`) selects `CASE WHEN
rngcollation = st.typcollation THEN 0 ELSE rngcollation END AS collation`,
`st` the subtype's `pg_type` row, and appends `",\n    collation = %s",
fmtQualifiedDumpable(coll)` under `OidIsValid(collationOid)`. `DefineRange`
(`src/backend/commands/typecmds.c`) sets `rangeCollation =
get_typcollation(rangeSubtype)` where none was stated, and refuses one stated
over a subtype that is not collatable. `load_rangetype_info`
(`src/backend/utils/cache/typcache.c`) copies `rngcollation` into
`rng_collation`, which `range_cmp_bounds` and `range_cmp_bound_values`
(`rangetypes.c`) and the multirange comparisons (`multirangetypes.c`) pass to
the subtype's comparison proc by `FunctionCall2Coll`.

**Observed.** `fixtures/<13-18>/types/default.sql`'s `public.textrange`,
declared over `text` with `collation = pg_catalog."C"`, is written back with
that parameter at all six majors.

**Scope limit.** The parameter's value names a collation; what that collation
orders like is I42's and I43's. A domain subtype's own `COLLATE` is its
`typcollation`, so a range over it states the parameter only to override it.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 and master
(source); observed in the committed fixtures at all six.

**Relied on by:** `pgdt-dump`'s `ddl/types.rs`, `parse_create_type`, and
`TypeKind::Range::collation`; `pgdt-codec`'s `compare/walk.rs`,
`range_comparison`, which asks a range's bound under it as a column's clause.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n -A1 'rngcollation = st.typcollation' src/bin/pg_dump/pg_dump.c
grep -n -B2 -A3 'collation = %s' src/bin/pg_dump/pg_dump.c
grep -n -B3 -A12 'Identify collation to use' src/backend/commands/typecmds.c
grep -n 'rng_collation' src/backend/utils/cache/typcache.c src/backend/utils/adt/rangetypes.c
grep -n -A4 'CREATE TYPE public.textrange' fixtures/*/types/default.sql
```

The first two show the parameter suppressed where it is the subtype's and
written otherwise, the third the default taken from the subtype, the fourth
the comparison run under it; the last is run from the repo.

---

## I96 — A restore sends each statement as one query message, which the server bounds by `MaxAllocSize` less its framing

**Claim.** psql restoring a plain dump collects a statement whole before
sending it: each line read in full, the lines joined by `\n`, whitespace and
`--` comments ahead of its first token dropped, through the `;` that ends it
outside any quote or parenthesis. It sends that text as one simple-query
message, whose body is the text and a NUL. From v14 the server refuses a
message whose length word, itself counted, passes `MaxAllocSize − 1`, so the
longest statement a restore runs is `MaxAllocSize − 6` bytes (`0x3FFFFFF9`);
v13 checks no length word for a query and refuses a body past
`MaxAllocSize − 1`, a statement of `MaxAllocSize − 2`. psql's and libpq's own
buffers grow to `INT_MAX`, so the server's bound is the one met. An `INSERT`
statement `pg_dump` writes, every tuple in it, is under the bound of every
server that restores it, or the restore refuses that statement.

**Proof.** psql: `src/bin/psql/mainloop.c`, `MainLoop`, appending `\n` to
`query_buf` between source lines and sending on `PSCAN_SEMICOLON`;
`src/fe_utils/psqlscan.l`, whose `{whitespace}` rule (`--` comments included)
echoes nothing while the buffer is empty and whose `";"` rule echoes the `;`
and returns `LEXRES_SEMI` at paren depth 0; `src/bin/psql/common.c`,
`PQsendQuery` (`PQexec` in 13). libpq: `enlargePQExpBuffer` in
`src/interfaces/libpq/pqexpbuffer.c` refuses `needed >= INT_MAX - len`. The
server: `src/backend/tcop/postgres.c`, `SocketBackend`, taking a `Query`
message with `maxmsglen = PQ_LARGE_MESSAGE_LIMIT`, `MaxAllocSize − 1` in
`src/include/libpq/libpq.h` (from v14; 13 passes `0`, no limit);
`src/backend/libpq/pqcomm.c`, `pq_getmessage`, refusing `len > maxlen` on the
length word and then `enlargeStringInfo(s, len - 4)`, I71's growth check.

**Scope limit.** The bound is on the message's bytes, which are the file's:
psql sends the client-encoding bytes and the server converts after receipt.
A statement outside quotes holding a psql variable reference (`:name`) or a
backslash command is not what `pg_dump` writes. Which server a dump restores
into is the restorer's, but PostgreSQL promises a dump only to a server of its
`pg_dump`'s major or later, so a v14-or-later `pg_dump`'s statement has the
tighter bound. A field's input function may refuse less (I71's scope limit).

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** [`decisions.md`](decisions.md), "D173" — a statement, and
so a tuple, past the bound is refused as a line past I71's is; [`decisions.md`](decisions.md),
"D172" — `crates/pgdt-dump/src/insert/statement.rs`, `StatementScan`, whose
`;` is psql's, which the scanner ends a statement by and
`InsertReader::line` applies to the tokens it cuts, and whose statement in flight begins at its first token, as psql's buffer
does, but for `KD199`'s; "D33" — `crates/pgdt-dump/src/scan/run.rs`, a run starting only where
none is in flight.

**Re-verify.**

```sh
cd "$POSTGRES_<N>_SOURCE_DIR"
grep -n -A3 'insert newlines into query buffer' src/bin/psql/mainloop.c
grep -n -A10 '^{whitespace}' src/fe_utils/psqlscan.l
grep -n 'needed >= ((size_t) INT_MAX' src/interfaces/libpq/pqexpbuffer.c
grep -n 'PQ_LARGE_MESSAGE_LIMIT' src/include/libpq/libpq.h src/backend/tcop/postgres.c
grep -n -A3 'len < 4' src/backend/libpq/pqcomm.c
```

The first two show a statement collected across lines with nothing ahead of
its first token, the third psql's and libpq's buffer ceiling, the fourth the
query message's limit (absent at 13), the last the length word held to it.

---

## I97 — An escape string's `\v` is a vertical tab from v17, and a `v` before

**Claim.** In an `E''` string, and in a plain one under
`standard_conforming_strings = off`, the server's lexer reads `\v` as byte
`0x0B` from v17 and as the letter `v` at v13 to v16. Every other escape it reads
alike at all six majors. `pg_dump` writes no `\v`: it writes no `E''`, and under
`off` doubles every backslash (I50).

**Proof.** `src/backend/parser/scan.l`, `unescape_single_char`, which gained
`case 'v'` in upstream `ae6d06f0968` ("Handle \v as a whitespace character in
parsers", 2023-07-06), first released in 17 and not back-patched.

**Scope limit.** The server's lexer only: psql's (`psqlscan.l`) decides where a
literal ends, which no escape's meaning moves. Which major restores a dump is
the restorer's.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6 (source).

**Relied on by:** `crates/pgdt-dump/src/insert/transcode.rs`: `escape_string`
reads a `\v` as v17 does, and `transcode` answers `Construct::VerticalTab`
for its tuple, whose row `Written::write` keeps whole as v17 reads it, its
value being the restoring server's major's.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  echo "$v $(grep -c "case 'v':" "$v/src/backend/parser/scan.l")"
done
```

It prints `0` for 13 to 16 and `1` from 17.

## I98 — An object identifier type takes an integer as `oid` does, and reads a digit string as that OID

**Claim.** `pg_cast` reaches each of `regproc`, `regprocedure`, `regoper`,
`regoperator`, `regclass`, `regcollation`, `regtype`, `regconfig`,
`regdictionary`, `regrole` and `regnamespace` implicitly from `int4` by binary
coercion and from `int8` by `oid(int8)`, exactly as it reaches `oid`, and from
`numeric` not at all. Each one's input reads a string of decimal digits as the
OID it spells, whether or not an object has it. `regdatabase` exists from v19
alone.

**Proof.** `src/include/catalog/pg_cast.dat`, the `OID category` casts.
`src/backend/utils/adt/regproc.c`: each `reg*in` reads a string `strspn`
finds all digits through `oidin` at v13 to v15, and through `parseDashOrOid`,
`parseNumericOid`, from v16. `src/include/catalog/pg_type.dat` gains
`regdatabase` in v19.

**Scope limit.** The value assigned, not its text: each `reg*out` prints the
name the restoring server's catalog holds for the OID, `-` for zero, or the
digits where no object has it.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.7, v19.0
(source).

**Relied on by:** `crates/pgdt-codec/src/bare_number.rs`, `bare_number`, which
classes each as `BareNumber::Oid`, so `insert/number.rs`'s `assign` writes a bare
number's OID in its column.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  echo "$v $(grep -cE "castsource => 'int[48]', casttarget => 'reg" $v/src/include/catalog/pg_cast.dat)" \
    "$(grep -cE "castsource => 'numeric', casttarget => '(oid|reg)" $v/src/include/catalog/pg_cast.dat)" \
    "$(grep -cE 'strspn\(.*"0123456789"\) == strlen|parseDashOrOid\(' $v/src/backend/utils/adt/regproc.c)"
done
```

It prints `22 0 11` for 13 to 15 and `22 0 12` for 16 to 18, the third count
taking in `parseDashOrOid`'s own definition, and `24 0 13` at 19, where
`regdatabase` joins.

## I99 — An `INSERT` naming no columns fills its table's first ones, and only `DEFAULT` fills a generated one

**Claim.** `pg_dump --inserts` writes each non-dropped column in `attnum`
order, `DEFAULT` in a generated column's place; `--column-inserts` names the
non-dropped, non-generated columns in that order, the ones a `COPY` list names
(I5), and writes `DEFAULT VALUES` where none is left. The server reads a
statement naming no columns as naming its table's non-dropped columns in order,
the first as many as its values where they are fewer; it refuses more values
than that, a name the table lacks or one given twice, and any value but
`DEFAULT` in a generated column, `OVERRIDING` or not. v13 also refuses a
multi-row `VALUES` list's `DEFAULT` there, which v14 on accept, so a v13
`--rows-per-insert` above 1 over a generated column is a dump v13 does not
restore.

**Proof.** `src/bin/pg_dump/pg_dump.c`, `dumpTableData_insert`: the cursor's
column loop skips `attisdropped`, and `attgenerated` under `column_inserts`,
and the row loop writes `DEFAULT` where `attgenerated[field]`.
`src/backend/parser/parse_target.c`, `checkInsertTargets`: the default list
and the `specified more than once` checks. `src/backend/parser/analyze.c`,
`transformInsertRow`: `INSERT has more expressions than target columns`, fewer
allowed only with no column list. `src/backend/rewrite/rewriteHandler.c`,
`rewriteTargetListIU`: `attgenerated && !apply_default` raises whatever the
override; upstream `17958972fe3` ("Allow a multi-row INSERT to specify DEFAULTs
for a generated column", 2020-11-22, v14, not back-patched) adds
`findDefaultOnlyColumns`.

**Scope limit.** A `GENERATED ALWAYS` identity's value under no `OVERRIDING
SYSTEM VALUE`, also refused, is `KD186`.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.7, v19.0
(source); every generated `INSERT` set at 13 to 18 and the hand-written ones,
held to their `COPY` headers (`crates/pgdt-dump/src/insert/tests/fixtures.rs`).

**Relied on by:** `crates/pgdt-dump/src/insert/columns.rs`, `RunColumns`, which
settles a run's columns by it; `crates/pgdt-dump/src/ddl/column.rs`,
`generated`, which records the column it leaves out.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  echo "$v $(sed -n '/^dumpTableData_insert(/,/^}/p' $v/src/bin/pg_dump/pg_dump.c | grep -cE 'attgenerated\[i\] && dopt->column_inserts|archputs\("DEFAULT", fout\)')" \
    "$(sed -n '/^checkInsertTargets(/,/^}/p' $v/src/backend/parser/parse_target.c | grep -cE 'attisdropped|specified more than once')" \
    "$(grep -c 'INSERT has more expressions than target columns' $v/src/backend/parser/analyze.c)" \
    "$(grep -cE 'attgenerated && !apply_default|findDefaultOnlyColumns\(' $v/src/backend/rewrite/rewriteHandler.c)"
done
```

It prints `2 3 1 1` at 13 and `2 3 1 5` from 14, the last count taking in
`findDefaultOnlyColumns`.

## I100 — Under `--inserts` a table holding no rows is its `TABLE DATA` entry's comment and no statement

**Claim.** `pg_dump --inserts`, `--column-inserts` and their variants write a
table holding no rows as its `TABLE DATA` entry's comment block alone: no
statement follows it before the next entry's comment, only blank lines, the
entry's `-- load via partition root` marker where it has one (I2), and under
`--disable-triggers` the statements I31 names. A `COPY` dump writes the same
table as a header and `\.`.

**Proof.** `src/bin/pg_dump/pg_dump.c`, `dumpTableData_insert`: every write but
the closing `archputs("\n\n", fout)` sits inside the cursor's tuple loop or
under `if (rows_this_statement > 0)`, so a cursor returning no row writes two
newlines. `_printTocEntry` (`pg_backup_archiver.c`) writes the entry's comment
whatever its dumper writes (I3). Observed: `fixtures/<13–18>/edge_cases/inserts.sql`'s
`public.empty_table`, and the partitions of `fixtures/<13–18>/partitions/inserts.sql`'s
hash-on-enum roots the load routed no row to, `public.spread`'s one row being in one of
its two, which of them the load's OIDs decide.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.7, v19.0
(source); every generated `INSERT` set at 13 to 18, each entry holding no
statement held to its `COPY` dump's block
(`crates/pgdt-dump/src/insert/tests/fixtures.rs`, `hold_statementless`).

**Relied on by:** `decisions.md` ("D174"), a run of no rows read from such an
entry (`crates/pgdt-dump/src/scan/run.rs`, `Entry`).

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  f=$v/src/bin/pg_dump/pg_dump.c
  echo "$v $(sed -n '/^dumpTableData_insert(/,/^}/p' $f | grep -cE '^	(archputs|archprintf)')" \
    "$(sed -n '/^dumpTableData_insert(/,/^}/p' $f | grep -cE '^		(archputs|archprintf)')" \
    "$(sed -n '/^dumpTableData_insert(/,/^}/p' $f | grep -c 'if (rows_this_statement > 0)')"
done
```

It prints `1 0 2` at every major: one write at the function's own depth, the
closing newlines, and the terminators guarded by the row count.

## I101 — Under `--inserts` a partition loaded through its root lists its values in its own column order

**Claim.** Where a partition's data is loaded through its root (I2), `pg_dump
--inserts` and its variants write `INSERT INTO <root>`, the values of each row
in the **partition's** non-dropped columns' `attnum` order, `DEFAULT` in a
generated one's place, and plain `--inserts` names no columns, so a restore
reads them in the root's order (I99); `--column-inserts` names the partition's
columns, which a restore reads by name. The DDL declares a partition's every
non-dropped column in its own `attnum` order, so the map knows both orders.

**Proof.** `src/bin/pg_dump/pg_dump.c`, `dumpTableData_insert`: the cursor's
`SELECT` lists `tbinfo->attnames[i]` for `i` up to `tbinfo->numatts`, the
partition's own attributes, and the statement names `targettab`, which is
`getRootTableInfo(tbinfo)` under `load_via_partition_root ||
forcePartitionRootLoad(tbinfo)`; the column list under `column_inserts` is the
cursor's field names. `shouldPrintColumn` prints a column of a table with
`ispartition` whether or not it is local, and the partition is written as its
own `CREATE TABLE` and attached (I86). `pg_dump.sgml`'s `--inserts` says a
restore "might fail altogether if you have rearranged column order".
Observed: `fixtures/<13–18>/partitions/{inserts,rows-per-insert,on-conflict-do-nothing}.sql`,
`shuffle_z`'s values refused by their restores (`restore-error` in each
`.answers.tsv`, where a row reached it) and `swap`'s two leaves' answered with
`a` and `b` swapped.

**Scope limit.** `--binary-upgrade` prints a dropped column too; no plain
dump is written under it.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.7, v19.0
(source); every generated `INSERT` set of `partitions` at 13 to 18
(`crates/pgdt-query/tests/descendants.rs`,
`a_partition_written_through_its_root_in_another_order_is_warned_of`).

**Relied on by:** `crates/pgdt-model/src/span.rs`,
`DumpIndex::reordered_partitions`, which warns of each partition whose plain
runs a read takes in its root's order.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  f=$v/src/bin/pg_dump/pg_dump.c
  echo "$v $(sed -n '/^dumpTableData_insert(/,/^}/p' $f | grep -cE 'targettab = getRootTableInfo\(tbinfo\)|fmtId\(tbinfo->attnames\[i\]\)')" \
    "$(sed -n '/^shouldPrintColumn(/,/^}/p' $f | grep -c 'attislocal\[colno\] || tbinfo->ispartition')"
done
```

It prints `2 1` at every major.

## I102 — psql numbers a file's lines from 1, one more past each LF, a `COPY` block's data lines included

**Claim.** psql reading a dump with `-f` numbers its lines as its `psql:<file>:<line>:`
prefix names them: the first is 1, and each line read, its LF ending it, puts the next
on one more. A `COPY … FROM stdin` block's data lines, its `\.` line included, are read
from the same stream and counted alike, and `\connect` resets nothing. So the line a
byte is on is one past the LFs before it.

**Proof.** `src/bin/psql/mainloop.c`, `MainLoop`: `pset.lineno = 0` on entry, and
`pset.lineno++` once per line `gets_fromFile` returns, which reads up to an LF or the
file's end. `src/bin/psql/copy.c`, `handleCopyIn`: `pset.lineno++` once per data line
read from `pset.cur_cmd_source`, the `\.` line's included (v15 on: inside `if
(buf[buflen - 1] == '\n')`; v13 and v14: after each line's reads). `\connect` (`command.c`) reconnects within the same
`MainLoop`.

**Scope limit.** A file holding a NUL byte or a line `gets_fromFile` cannot hold is
not one `pg_dump` writes; nothing here models either.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.7, v19.0 (source);
every plain fixture's blocks, frontier and the prepass's stop held to a naive count of LFs
(`crates/pgdt-mapping/tests/lines.rs`).

**Relied on by:** `decisions.md` ("D180"): `BlockAddress::line`, `DumpIndex::line`
and `Scanner::line`, and an offset numbered from them (`pgdt_dump`'s `map/line.rs`).

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  echo "$v $(grep -c 'pset.lineno++' $v/src/bin/psql/mainloop.c)" \
    "$(grep -c 'pset.lineno++' $v/src/bin/psql/copy.c)" \
    "$(grep -c 'pset.lineno = 0' $v/src/bin/psql/mainloop.c)"
done
```

It prints `1 1 1` at every major.

## I103 — A bit-string constant is a `bit` from `bit_in`, assigned only to `bit`, `varbit` and a string-category type

**Claim.** The server's lexer reads `B'…'` and `X'…'` as one constant, its content
behind a `b` or an `x`, and `make_const` turns it into a `bit` through `bit_in`
before any column is consulted, so a digit `bit_in` refuses (I73) refuses the
statement whatever the column. An `INSERT` assigns the `bit` to its column under
`COERCION_ASSIGNMENT`, a domain read as its base type: `pg_cast` reaches `varbit`
implicitly and `bit` by its length coercion, `int4` and `int8` by an explicit cast
alone, and nothing else, and the automatic I/O cast reaches a string-category
type — `text`, `varchar`, `bpchar`, `name`, and `"char"` at 13 and 14 alone,
`'Z'` from 15 — storing `bit_out`'s digits. Every other column refuses the
statement.

**Proof.** `src/backend/parser/scan.l`, `{xbstart}` and `{xhstart}`
(`addlitchar('b')`, `addlitchar('x')`), returning `BCONST` and `XCONST`;
`src/backend/parser/parse_node.c`, `make_const`, `case T_BitString`:
`DirectFunctionCall3(bit_in, …)`, `typeid = BITOID`. `src/include/catalog/pg_cast.dat`,
the rows whose `castsource` is `bit`. `src/backend/parser/parse_coerce.c`,
`find_coercion_pathway`: base types first, then `COERCION_PATH_COERCEVIAIO` where
`ccontext >= COERCION_ASSIGNMENT` and the target's category is
`TYPCATEGORY_STRING`. `src/include/catalog/pg_type.dat`, each type's
`typcategory`.

**Scope limit.** A dump's own `CREATE CAST` from `bit` is the restoring server's
to apply (`KD185`); a type's category set by a dump's `CREATE TYPE … CATEGORY` is
not read either, so an extension's or a base type's column is our shortfall.

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6, v19.0
(source).

**Relied on by:** `crates/pgdt-codec/src/bit_string.rs`, `bit_string`, which
classes each column, and pgdt-dump's `insert::transcode::assign_bits`, which
writes `bit_out`'s digits or refuses the field by it.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  echo "$v" \
    "$(grep -A1 -E "castsource => 'bit'" $v/src/include/catalog/pg_cast.dat \
       | grep -oE "casttarget => '[a-z0-9]+'|castcontext => '.'" | grep -oE "'[a-z0-9]+'" | paste -sd' ')" \
    "$(grep -c 'DirectFunctionCall3(bit_in' $v/src/backend/parser/parse_node.c)" \
    "$(grep -c 'TypeCategory(targetTypeId) == TYPCATEGORY_STRING' $v/src/backend/parser/parse_coerce.c)" \
    "$(grep -A1 "typname => 'char'," $v/src/include/catalog/pg_type.dat | grep -oE "typcategory => '.'")"
done
```

It prints `'varbit' 'i' 'int8' 'e' 'int4' 'e' 'bit' 'i' 1 1` at every major, then
`typcategory => 'S'` for 13 and 14 and `typcategory => 'Z'` from 15.

## I104 — `information_schema`'s five domains are every supported server's, alike, and `pg_dump` dumps none of them

**Claim.** Every supported server's `information_schema` defines five domains,
alike from 13 through 19: `cardinal_number` over `integer` with a `CHECK`,
`character_data` over `character varying` `COLLATE "C"`, `sql_identifier` over
`name`, `time_stamp` over `timestamp(2) with time zone` with a default, and
`yes_or_no` over `character varying(3)` `COLLATE "C"` with a `CHECK`, none `NOT
NULL`. `pg_dump` dumps nothing of that schema, so no dump declares them, though a
table created from one of its views has columns of them, which `format_type`
writes qualified. A query's row description names a domain's column by its base
type, so `pg_dump --inserts` writes a `cardinal_number` value as a bare integer.

**Proof.** `src/backend/catalog/information_schema.sql`, each `CREATE DOMAIN`.
`src/bin/pg_dump/pg_dump.c`, `selectDumpableNamespace`:
`strcmp(nsinfo->dobj.name, "information_schema") == 0` gives
`DUMP_COMPONENT_NONE` where no `-n` or `-t` names a schema or table.
`src/backend/access/common/printtup.c`, `SendRowDescriptionMessage`:
`getBaseTypeAndTypmod`; `pg_dump.c`, `dumpTableData_insert`'s
`switch (PQftype(res, field))`, writing an integer type's value unquoted. A
`CREATE TABLE … AS SELECT` from `information_schema.columns` dumped with
`--inserts` by 17.11 was observed as the claim says.

**Scope limit.** A dump made with `-n information_schema` declares the schema's
domains itself, and the dump's own definition is read. An extension's domain is
its version's and stays unread (`KD206`).

**Verified against:** v13.23, v14.24, v15.19, v16.15, v17.11, v18.6, v19.0
(source); 17.11 observed.

**Relied on by:** `crates/pgdt-codec/src/declared.rs`, `INFORMATION_SCHEMA`,
which `find_type` falls back to where the dump declares no type of the name,
so a column of one types, compares and classes a bare number and a bit-string
constant as its base (`docs/design/decisions.md`, "D207").

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  echo "$v" \
    "$(grep -A1 '^CREATE DOMAIN' $v/src/backend/catalog/information_schema.sql | grep -v '^--' | md5sum | cut -c1-8)" \
    "$(grep -c 'strcmp(nsinfo->dobj.name, "information_schema") == 0' $v/src/bin/pg_dump/pg_dump.c)" \
    "$(grep -q 'atttypid = getBaseTypeAndTypmod' $v/src/backend/access/common/printtup.c && echo base)"
done
grep -A1 '^CREATE DOMAIN' "$POSTGRES_18_SOURCE_DIR/src/backend/catalog/information_schema.sql"
```

It prints `ee564654 1 base` at every major, the definitions being one text
throughout, then the five definitions the claim lists.

## I105 — A plain dump compressed by zstd or lz4 is one frame stating no size and no check, zstd at level 3 by default

**Claim.** `pg_dump --format=plain --compress=zstd|lz4`, from 16, writes its whole
output as one frame: zstd's writes are all `ZSTD_e_continue` and the frame ends
only as the file closes, so it states no content size, and no checksum, window
or worker parameter is set, the level 3 unless one is given and `:long` setting
only long-distance matching; lz4's preferences are zero-filled but for the
level, so its frame states no size and no check and its blocks are 64 KiB and
linked. 13 to 15 compress plain output with gzip alone.

**Proof.** `src/bin/pg_dump/pg_backup_archiver.c`, `SetOutput`: one
`InitCompressFileHandle` for the output. `src/bin/pg_dump/compress_zstd.c`,
`_ZstdCStreamParams` (`ZSTD_c_compressionLevel` and
`ZSTD_c_enableLongDistanceMatching` alone), `Zstd_write` (`ZSTD_e_continue`)
and `Zstd_close` (`ZSTD_e_end`); `src/common/compression.c`,
`ZSTD_CLEVEL_DEFAULT` as zstd's default level. `src/bin/pg_dump/compress_lz4.c`,
`InitCompressFileHandleLZ4`: `pg_malloc0` for the state, then
`prefs.compressionLevel` alone. Observed by `crates/pgdt-io`'s
`pg_dump_s_zstd_plain_dump_is_one_frame_of_the_shape_the_tests_write` and
`pg_dump_s_lz4_plain_dump_is_one_frame_of_the_shape_the_tests_write`, over
`fixtures/<16..18>/edge_cases/compress-{zstd,zstd-long,lz4}.sql.*`.

**Scope limit.** Plain format; an archive format's data entry is a frame of its
own (I112). The window a zstd frame declares is its writer's libzstd's
(RT34).

**Verified against:** v16.16, v17.12, v18.7, v19.0 (source); 16.16, 17.12,
18.7 observed.

**Relied on by:** [`decisions.md`](decisions.md), "D286" — a zstd pass's
spacing, twelve of a level-3 frame's windows being D113's spacing; the tests
that write zstd and lz4 frames as `pg_dump`'s (`crates/pgdt-io/src/test_support.rs`,
`zstd_frame`, `lz4_frame`).

**Re-verify.**

```sh
for v in "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  z=$v/src/bin/pg_dump/compress_zstd.c
  echo "$v" \
    "$(grep -c 'ZSTD_c_checksumFlag\|ZSTD_c_contentSizeFlag\|ZSTD_c_windowLog\|ZSTD_c_nbWorkers' $z)" \
    "$(sed -n '/^Zstd_write(/,/^}/p' $z | grep -c 'ZSTD_e_continue')" \
    "$(sed -n '/^Zstd_write(/,/^}/p' $z | grep -c 'ZSTD_e_end\|ZSTD_e_flush')" \
    "$(sed -n '/^Zstd_close(/,/^}/p' $z | grep -c 'ZSTD_e_end')" \
    "$(grep -A3 'case PG_COMPRESSION_ZSTD' $v/src/common/compression.c | grep -c 'ZSTD_CLEVEL_DEFAULT')" \
    "$(grep -o 'state->prefs\.[a-zA-Z]* =' $v/src/bin/pg_dump/compress_lz4.c | sort -u)"
done
python3 scripts/release.py run -- cargo nextest run -p pgdt-io pg_dump_s_
```

It prints `0 1 0 1 1 state->prefs.compressionLevel =` at every major, and the
two shape tests pass.

## I106 — A custom archive opens with its version, its method, its database and both versions

**Claim.** A `--format=custom` file opens `PGDMP`, then a byte each of the archive
version's major, minor and revision, an integer's width (4), an offset's (8) and the
format (1). 1.15 and later then state the compression method in a byte, 0 none, 1
gzip, 2 lz4, 3 zstd; 1.14 states zlib's level as an integer in its place, 0 for none
and -1 for the default. The creation time follows as seven of `struct tm`'s fields, second,
minute, hour, day, month, year and `tm_isdst`, in the writer's own time zone, which nothing names; then the
database's name, the server's version and `pg_dump`'s. v13 to v15 write 1.14, v16
1.15, v17 to v19 1.16. An integer is a sign byte and a magnitude, least byte first; a
string is an integer length and its bytes, -1 for a null. A
directory's and a tar's open alike, their format 3 (I115).

**Proof.** `src/bin/pg_dump/pg_backup_archiver.c`, `WriteHead`, `WriteInt`,
`WriteStr`; `pg_backup_archiver.h`, `K_VERS_MINOR`; `src/include/common/compression.h`,
`pg_compress_algorithm`. `ReadHead` says in its own comment that the time is rebuilt
wrongly under another time zone.

**Scope limit.** The widths are the writer's `sizeof(int)` and `sizeof(pgoff_t)`,
observed as 4 and 8 alone. The server's version is the dumped server's, which may be another major's.
The database's name is the connection's (`PQdb`), where the `DATABASE` entry's is the
server's `current_database()`: through a pooler's alias the two differ, and that entry's
collation is then not taken for this database's (I114).

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); every archive of 13 to 18 under `fixtures/`
(`scripts/test_archive_contents.py`, `test_i106_…`).

**Relied on by:** [`decisions.md`](decisions.md), "D303", its header read, and the versions
refused (`ArchiveRefusal::Version`).

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  d=$v/src/bin/pg_dump
  echo "$v 1.$(sed -n 's/^#define K_VERS_MINOR //p' $d/pg_backup_archiver.h)" \
    $(sed -n '/^WriteHead(/,/^}/p' $d/pg_backup_archiver.c | grep -oE '(AH|crtm|PQdb|PG_VERSION)[^ ]*\)' )
done
(cd scripts && uv run python -m unittest test_archive_contents)
```

It prints each major's version as claimed, then one list of fields throughout but for
`AH->compression)`, which `AH->compression_spec.algorithm)` replaces from v16; the
tests pass.

## I107 — An archive's table of contents holds every entry's fields in one order, four entries first

**Claim.** After the header comes a count, then each entry: its dump ID, whether it
has data, its catalog's OID and its own as strings, its tag, its kind, its section (1
none, 2 pre-data, 3 data, 4 post-data), its `defn`, its drop statement, its `COPY`
statement, its schema, tablespace and access method, from 1.16 its `relkind`, its
owner, the string `false`, its dependencies' dump IDs as strings to a null, and its
data's offset (I110), or outside a custom archive its file's name (I115). Nothing in it is compressed. `ENCODING`, `STDSTRINGS`,
`SEARCHPATH` and `DATABASE` come first, in that order, under `--data-only` and
`--schema-only` too; `STDSTRINGS`' `defn` quotes its value, `'on'`, where a plain dump
writes it bare; `DATABASE`'s is the `CREATE DATABASE` a plain dump holds only under
`--create`.

The sections run in order, but **an entry's own may be `none`**: an `ACL`, a
`COMMENT` and a `SECURITY LABEL` state none, and belong to the last section stated
before them. `MATERIALIZED VIEW DATA` is post-data, and `SEQUENCE SET` and v17's
`BLOB METADATA` are data with no data of their own.

**Proof.** `pg_backup_archiver.c`, `WriteToc`; `_tocEntryRequired`'s callers, which
carry `curSection` past an entry of `SECTION_NONE`. `pg_dump.c`, `main`, which sets
`outputCreateDB` for every format but plain and calls `dumpEncoding`,
`dumpStdStrings`, `dumpSearchPath` and `dumpDatabase` before any object.

**Scope limit.** `pg_restore --list` leaves the first four out, and lists every entry
with its dependencies under `--verbose`.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); every archive of 13 to 18 under `fixtures/`, each held to `pg_restore
--list --verbose` beside it (`scripts/test_archive_contents.py`, `test_i107_…`,
`test_pg_restore_lists_the_entries_read`). No fixture holds a `SECURITY LABEL`.

**Relied on by:** [`decisions.md`](decisions.md), "D303", its entries read and the schema's
end among them, and "D300", a section an entry does not state.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  d=$v/src/bin/pg_dump
  echo "$v" $(sed -n '/^WriteToc(/,/^}/p' $d/pg_backup_archiver.c |
    grep -oE 'Write(Str|Int)\(AH, (te->[a-zA-Z]+|"false")' | sed -E 's/.*\(AH, (te->)?//') \
    "|" $(sed -n '/dumpEncoding(fout);/,/dumpDatabase(fout)/p' $d/pg_dump.c | grep -oE 'dump[A-Za-z]+') \
    "|" $(grep -B12 'section = SECTION_NONE' $d/pg_dump.c | grep -oE '\.description = "[^"]*' | cut -d'"' -f2 | sort -u) \
    "|" $(grep -A1 'if (!plainText)' $d/pg_dump.c | grep -c 'outputCreateDB = 1')
done
(cd scripts && uv run python -m unittest test_archive_contents)
```

It prints one line throughout but for `relkind` from v17: the claim's fields, the four
functions, `ACL COMMENT SECURITY LABEL` and 1. The tests pass.

## I108 — A table's archive entry states its `COPY` apart from its rows, and its data ends as a plain dump's does

**Claim.** A `TABLE DATA` entry's `COPY` statement is a field of the entry, `COPY
<name> (<columns>) FROM stdin;` and a newline, the list and its parentheses left out
for a table with no column to copy, and its data is the rows, the `\.` line
and two newlines: the one after the other is what the plain dump of the same load
writes, byte for byte. Under `--inserts` and its variants the statement is null and
the data is the `INSERT` statements and two newlines, those two alone for a table of
no rows (I100). Where a partition's rows go through its root (I2) the entry's `defn`
is the marker, `-- load via partition root <root>` with no newline, the statement
names the root, and the tag the partition; any other such entry's `defn` is empty.

**Proof.** `pg_dump.c`, `dumpTableData` (`tdDefn`, `copyStmt`), `dumpTableData_copy`
(`archprintf(fout, "\\.\n\n\n")`), `dumpTableData_insert` (`archputs("\n\n", fout)`).

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); every archive of 13 to 18 under `fixtures/`, each table's statement and data
found whole in its plain twin (`scripts/test_archive_contents.py`, `test_i108_…`,
`test_each_table_is_its_plain_twin_s_byte_for_byte`).

**Relied on by:** `scripts/generate_fixtures.py`, `twin_problems`; [`decisions.md`](decisions.md), "D303", a block's table, columns and syntax, and
"D304", its first row opening its entry, "D306", its rows ending before its data does, and "D312", a directory's
`INSERT`s whole where their two newlines end them.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  f=$v/src/bin/pg_dump/pg_dump.c
  echo "$v $(sed -n '/^dumpTableData(/,/^}/p' $f | grep -c 'copyStmt = NULL;')" \
    "$(sed -n '/^dumpTableData(/,/^}/p' $f | grep -c '"-- load via partition root %s"')" \
    "$(sed -n '/^dumpTableData_copy(/,/^}/p' $f | grep -cF 'archprintf(fout, "\\.\n\n\n")')" \
    "$(sed -n '/^dumpTableData_insert(/,/^}/p' $f | grep -cF 'archputs("\n\n", fout)')"
done
(cd scripts && uv run python -m unittest test_archive_contents)
```

It prints `1 1 1 1` at every major, and the tests pass.

## I109 — An archive's data blocks tile the file after its table of contents, in that table's order

**Claim.** From the table of contents' last byte to the file's, one block follows
another with nothing between them, one for each entry that has data and in the
entries' order: a type byte, the entry's dump ID, and chunks, each an integer length
and that many bytes, ended by a length of 0. No chunk inside an entry is empty. A
block of type 1 holds one run of chunks; one of type 3, a `BLOBS` entry's, a run an
object, each behind its OID, ended by an OID of 0. v13 to v16 write one `BLOBS` entry
for every large object, v17 and later one a group of them (I12).

**Proof.** `pg_backup_custom.c`, `_StartData`, `_EndData`, `_StartBlobs` and
`_StartBlob` (`_StartLOs`, `_StartLO` from v16), `_CustomWriteFunc`, which skips a
write of no bytes. `pg_backup_archiver.c`, `WriteDataChunks`: the parallel branch,
which reorders, is the directory format's, `main` refusing `--jobs` for any other.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); every archive of 13 to 18 under `fixtures/`
(`scripts/test_custom_archive.py`, `test_i109_…`).

**Relied on by:** [`decisions.md`](decisions.md), "D298", a position's order, "D303", a data
span running to the next, "D304", a block's head and its chunks, "D307", an
entry starting where the last one ends and large objects ending in two zeros, and
"D331" and "D334", an entry's stream ending where a chunk's length is 0, its length unstated.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  d=$v/src/bin/pg_dump
  echo "$v" $(grep -oE 'define BLK_(DATA|BLOBS) [0-9]' $d/pg_backup_archiver.h | cut -d' ' -f2-) \
    "$(sed -n '/^_CustomWriteFunc(/,/^}/p' $d/pg_backup_custom.c | grep -c 'if (len > 0)')" \
    "$(grep -c 'parallel backup only supported by the directory format' $d/pg_dump.c)"
done
(cd scripts && uv run python -m unittest test_custom_archive)
```

It prints `BLK_DATA 1 BLK_BLOBS 3 1 1` at every major, and the tests pass.

## I110 — An entry's data offset is set only where `pg_dump` finished and could seek back

**Claim.** An entry ends with a byte, 1 where its data's offset is not set, 2 where
it is and 3 where it has no data, then the offset, the block's type byte counted from
the file's start. `pg_dump` writes the table of contents with every offset unset, then
the data, then the table again in place with each set. So an archive written to a pipe
states none, nor does one whose dump was interrupted inside its data, whose table of
contents is otherwise whole, its last block cut and the later ones missing.

**Proof.** `pg_backup_custom.c`, `_ArchiveEntry`, `_StartData` and `_CloseArchive`,
whose second `WriteToc` is under `ctx->hasSeek`; `checkSeek` in
`pg_backup_archiver.c`. From v18 the rewrite is skipped for a dump of no data, which
has no offset to set, but for v19's `--binary-upgrade --no-data`, as `pg_upgrade` runs it:
it dumps catalogs' rows of its own (`pg_shdepend`'s), whose offsets stay unset in a
file finished and seekable.

**Scope limit.** `fixtures/<13–18>/edge_cases/custom-cut.dump` is `custom-pipe`'s
kind of file ended by the generator, not an interrupted run's: the two differ only in
where the last write stopped.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); every archive of 13 to 18 under `fixtures/`, `custom-pipe` and `custom-cut`
the unset ones (`scripts/test_custom_archive.py`, `test_i110_…`).

**Relied on by:** [`decisions.md`](decisions.md), "D303", one unplaced entry
unplacing all, and "D307", every entry past a cut one missing.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  d=$v/src/bin/pg_dump
  echo "$v" $(grep -oE 'define K_OFFSET_[A-Z_]+ [0-9]' $d/pg_backup_archiver.h | cut -d' ' -f2-) \
    $(sed -n '/^_CloseArchive(/,/^}/p' $d/pg_backup_custom.c | grep -E 'WriteToc|WriteDataChunks|hasSeek &&')
done
(cd scripts && uv run python -m unittest test_custom_archive)
```

It prints states 1, 2 and 3 and `WriteToc`, `WriteDataChunks`, the `hasSeek` test,
`WriteToc` at every major, `dumpData` joining the test from v18; the tests pass.

## I111 — A chunk's size is its method's and its major's, and an uncompressed one is a write's before v19

**Claim.** Through v18 a gzip entry's chunks are 4,096 bytes but the last; an lz4
entry's first is its frame header alone, each later one what 4,096 bytes of a write,
or the write's last of them, made the encoder give out, and its last the frame's end; a
zstd entry's is what a whole write made the encoder give out, up to libzstd's own
output buffer; and an
uncompressed entry's are the writer's own writes, one a `COPY` row and one for the
end, and under `--inserts` several a row, a value and a separator each its own. v19
fills a buffer of about 128 KiB for every method before it writes one. So no reader
may take a chunk for a row or a row for a chunk, nor bound how many a block holds by
its size.

**Proof.** `compress_io.h`, `ZLIB_OUT_SIZE` (to v15) and `DEFAULT_IO_BUFFER_SIZE`
(v16 on: 4,096, and 128 KiB in v19). `DeflateCompressorZlib`
(`DeflateCompressorCommon` from v16) writes where its output is full or at the end;
`WriteDataToArchiveNone` writes what it is given, v19's through `NoneCompressorState`;
`WriteDataToArchiveLZ4` and `_ZstdWriteCommon` write each call's output, v19's as
their buffers fill.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); the custom archives of 13 to 19 under `fixtures/`
(`scripts/test_custom_archive.py`, `test_i111_…`), none of v19's holding an entry
past one chunk.

**Relied on by:** [`decisions.md`](decisions.md), "D304", an
offset found by walking, and "D334" and "D335", by walking from a place a first
read kept.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  d=$v/src/bin/pg_dump
  echo "$v" "$(sed -nE 's/^#define (ZLIB_OUT_SIZE|DEFAULT_IO_BUFFER_SIZE)\s*//p' $d/compress_io.h)" \
    "$(cat $d/compress_*.c | sed -n '/^WriteDataToArchiveNone(/,/^}/p' | grep -c bufdata)"
done
(cd scripts && uv run python -m unittest test_custom_archive)
```

It prints `4096 0` to v18 and `(128 * 1024) 6` at v19, and the tests pass.

## I112 — An entry's data is one compressed stream of its own, a zlib one for gzip

**Claim.** Each entry's chunks, put together, are one whole stream of the archive's
method and nothing after it, and each large object's are one of its own. gzip's is a
**zlib** stream, RFC 1950: a two-byte header, deflate, and an Adler-32 trailer, not
the gzip member a compressed plain dump is. lz4's is a frame of 64 KiB linked blocks
and zstd's a frame, neither stating a check, as I105's are, nor a size, but for an
empty large object's under zstd, which states 0. A table of no
rows has a stream too, its `\.` and newlines being data.

**Proof.** `pg_backup_custom.c`, `_StartData` and `_StartBlob` (`_StartLO`), each
calling `AllocateCompressor`, and `_EndData` and `_EndBlob`, each ending it.
`deflateInit`, whose streams are zlib's, in `compress_io.c` (`compress_gzip.c` from
v16); `LZ4State_compression_init` and `_ZstdCStreamParams`, the functions I105 reads.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); every whole entry of every compressed archive of 13 to 18 under `fixtures/`,
no large object among them empty, decompressed whole with its check compared (`scripts/test_custom_archive.py`,
`test_i112_…`).

**Relied on by:** [`decisions.md`](decisions.md), "D305" and "D334", an entry one stream with its own end, and "D306",
its checks behind its rows.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  d=$v/src/bin/pg_dump
  echo "$v" $(cat $d/compress_io.c $d/compress_gzip.c 2>/dev/null | grep -oE 'deflateInit2?\([a-z]+, [^)]*\)') \
    "$(sed -n '/^_StartData(/,/^}/p;/^_StartBlob(/,/^}/p;/^_StartLO(/,/^}/p' $d/pg_backup_custom.c |
       grep -c AllocateCompressor)"
done
(cd scripts && uv run python -m unittest test_custom_archive)
```

It prints one `deflateInit`, of a level and nothing else, and 2 at every major; the
tests pass.

## I113 — What a restore runs beside an archive's statements is made from its entries' fields

**Claim.** Less each entry's `defn`, `COPY` statement and data, a plain dump holds
its comments, its opening settings, `\restrict` and `\unrestrict`, and statements
`pg_restore` makes from an entry's fields alone: `ALTER … OWNER TO`, `SET
default_tablespace`, `SET default_table_access_method`, a partitioned table's `SET
ACCESS METHOD`, and for large objects the `lo_` calls, between `BEGIN` and `COMMIT`
where they write contents, and from v17 an `ACL`'s statements again for each object.
So an object's owner and tablespace and a table's access method are its entry's fields (I107), no
SQL of the archive's but a `DATABASE` entry's `TABLESPACE` option (I114).

**Proof.** `pg_backup_archiver.c`, `_printTocEntry`, `_becomeOwner`,
`_selectTablespace`, `_selectTableAccessMethod`, `_printTableAccessMethodNoStorage`
(from v17), `_doSetFixedOutputState`; `_selectOutputSchema` writes nothing (I88), the
`SEARCHPATH` entry having set the path once; `IssueACLPerBlob` (`pg_backup_db.c`).

**Scope limit.** A restore's options make it write others: `--create`'s `\connect`,
`--clean`'s drop statements, `--disable-triggers`' two `ALTER TABLE`s, `SET SESSION
AUTHORIZATION`, and `--no-owner`'s `CREATE SCHEMA`.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); every whole archive of 13 to 18 under `fixtures/` taken out of its plain twin, the
rest matching the claim's list line by line (`scripts/test_archive_contents.py`,
`test_i113_…`).

**Relied on by:** [`decisions.md`](decisions.md), "D303", an object's owner and tablespace read
from its entry's fields.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  echo "$v" $(sed -n '/^_printTocEntry(/,/^}/p' $v/src/bin/pg_dump/pg_backup_archiver.c |
    grep -oE '_(becomeOwner|select[A-Za-z]+|printTableAccessMethodNoStorage)|OWNER TO' | sort -u)
done
(cd scripts && uv run python -m unittest test_archive_contents)
```

It prints `OWNER TO`, `_becomeOwner`, `_selectOutputSchema`,
`_selectTableAccessMethod` and `_selectTablespace` at every major, and
`_printTableAccessMethodNoStorage` from v17; the tests pass.

---

## I114 — A `CREATE DATABASE` states its provider and the locale that provider orders by, beside one that orders nothing

**Claim.** `dumpDatabase` writes one line, `CREATE DATABASE <name> WITH TEMPLATE =
template0`, then options each ` <KEY> = <value>`, and from them alone are read the
collation every text of the database's default is ordered by and the encoding whose
bytes `C` orders (I43):

- `ENCODING = '…'` at every major: the database's, by `pg_encoding_to_char`'s name for
  it, the first option after the template, and under `--binary-upgrade` after `OID`
  from v15 and `STRATEGY` from v18. A hand-written one may be any alias, its letters and digits alone matched
  and in any case (`pg_char_to_encoding`), or the encoding's number.
- `LOCALE_PROVIDER = libc`, `icu` (both from v15) or `builtin` (from v17), bare; none
  on v13 and v14, whose databases are all libc's.
- `LOCALE = '…'` where the database's `LC_COLLATE` and `LC_CTYPE` are alike, else
  `LC_COLLATE` and `LC_CTYPE` apart. **They order text in a libc database alone**: an
  ICU or a built-in one states them too, and beside its own option, which `pg_dump`
  always writes, they say nothing of its order.
- `ICU_LOCALE = '…'` in an ICU database, or `BUILTIN_LOCALE = '…'` in a built-in one:
  what its provider orders by, an ICU one's tailored by `ICU_RULES = '…'` (from v16)
  where it has rules.

An ICU database is never bytewise, whatever either is called, and a database's
collation is deterministic under every provider, so its `=` is a byte comparison.
Which of the rest are bytewise is I43's.

**Proof.** `pg_dump.c`, `dumpDatabase`, each option appended in one place. Which
orders: `dbcommands.c`, `createdb`, sets `dbcollate` from `LOCALE` or `LC_COLLATE`
and, from v17, `dblocale` from `LOCALE`, `ICU_LOCALE` or `BUILTIN_LOCALE`, dropping
`LOCALE`'s for libc, as v16 takes an ICU database's from `LOCALE` where no `ICU_LOCALE`
is stated; every major having `ICU_LOCALE` refuses one for libc; `pg_locale_icu.c`'s
`create_pg_locale_icu` sets `collate_is_c = false` (through v17, `pg_locale.c`), and each
provider's file `deterministic = true` for the default collation (v15 to v17,
`postinit.c`; before, no database has another kind).

**Observed.** On v13.23, v15.20, v16.16, v17.12 and v18.7, over databases created on
libc's `C`, `POSIX` (which the server stores as `C`) and `en_US.utf8`, ICU's `en-US`
with `LC_COLLATE` `C` and, from v16, `C` with rules, and the built-in `C` and
`C.UTF-8`: the line each `pg_dump --create` wrote, in `pgdt-dump`'s
`a_database_s_collation_is_its_provider_s_option`, and `'B' < 'a'` as text and within
a `jsonb`, true under libc's `C` and the built-in two, false under `en_US.utf8` and
both ICU ones. `fixtures/<13-18>/edge_cases/create.sql` holds a libc one of each major.

**Scope limit.** Not what orders a column carrying a `COLLATE` clause (I37), nor the
provider's version, which only `--binary-upgrade` states (`COLLATION_VERSION`). A
hand-written statement may leave any option out, taking the template's. Two more
things `dumpDatabase` writes order no text and are read past: a `TABLESPACE` after
the locale's options, and a `CONNECTION LIMIT` in an `ALTER DATABASE` of its own. No
fixture's database has either, nor any locale but libc's `LOCALE`: the observed lines
above stand for the rest.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source).

**Relied on by:** `pgdt-dump`'s `ddl/database.rs`, and `pgdt-codec`'s
`database_is_bytewise`, `encoding_orders_as_utf8` and the divergences naming either
([`decisions.md`](decisions.md), "D301"), and the exemptions of `dumpDatabase`'s
options in `scripts/emitter_register.py`.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  echo "$v" $(sed -n '/^dumpDatabase(/,/^}/p' $v/src/bin/pg_dump/pg_dump.c |
    grep -oE '" ?[A-Z_]+ = "|"(libc|icu|builtin)"')
done
grep -n 'default database collation is always deterministic\|default_locale.deterministic' -A2 \
  "$POSTGRES_<N>_SOURCE_DIR"/src/backend/utils/adt/pg_locale*.c \
  "$POSTGRES_<N>_SOURCE_DIR"/src/backend/utils/init/postinit.c
```

It prints `ENCODING`, `LOCALE`, `LC_COLLATE` and `LC_CTYPE` at every major, the
providers, `ICU_LOCALE` and `COLLATION_VERSION` from v15, `ICU_RULES` from v16, `BUILTIN_LOCALE` from v17.

---

## I115 — A directory's `toc.dat` and a tar's first member are a custom archive's table of contents but for an entry's last field

**Claim.** Both are the header of I106 and the entries of I107, uncompressed and with
nothing after them. Both state the format 3, a tar's, so a tar extracted is a directory
archive. The method or level stated is the data files', a tar's always none. An entry
ends, where a custom archive's ends in an offset and its state, in a string: the name
of the file holding its data, or an empty one where it has none. That is
`<dumpId>.dat`, whatever the file is compressed by, but for a directory's `BLOBS`
entry, which names its listing (I117). A tar's `BLOBS` entry names `<dumpId>.dat` at
every major, and no member has that name.

**Proof.** `pg_backup_directory.c`, `_CloseArchive` and `InitArchiveFmt_Directory`, which
set `AH->format` to `archTar` around `WriteHead` and `ReadHead`; `_ArchiveEntry` and
`_WriteExtraToc` there and in `pg_backup_tar.c`.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); every directory and tar of 13 to 18 under `fixtures/`, its entries
compared with the custom archive's of the same load, and all of I106 to I108 and I113
held of them too (`scripts/test_directory_archive.py`, `test_i115_…`;
`scripts/test_archive_contents.py`).

**Relied on by:** [`decisions.md`](decisions.md), "D309", and "D314", a tar's first member read as
a directory's `toc.dat` is.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  d=$v/src/bin/pg_dump
  echo "$v" "$(grep -oE 'archTar = [0-9]' $d/pg_backup.h)" \
    "$(grep -c 'AH->format = archTar' $d/pg_backup_directory.c)" \
    $(sed -n '/^_ArchiveEntry(/,/^}/p' $d/pg_backup_directory.c | grep -oE '"[^"]*"') \
    "|" $(sed -n '/^_ArchiveEntry(/,/^}/p' $d/pg_backup_tar.c | grep -oE '"[^"]*"')
done
(cd scripts && uv run python -m unittest test_directory_archive test_archive_contents)
```

It prints `archTar = 3 2 "BLOBS" "blobs.toc" "%d.dat" | "%d.dat"`, with `"blobs_%d.toc"`
from v17 and, on v13 and v14, a `"%d.dat.gz"` for the compressed tar `pg_dump` refuses to
write; the tests pass.

## I116 — A directory archive is `toc.dat`, written whole first, and a file for each entry with data

**Claim.** An entry's file holds its data as I108 states it, nothing framing it, under
the name the entry states where it is not compressed and with `.gz`, `.lz4` or `.zst`
after it where it is. Each is one stream of its own: gzip's an RFC 1952 member, where a
custom archive's is a zlib stream (I112), stating no name and no time; lz4's and zstd's
a frame as I105's are, but of no bytes written, as of an empty large object, when the
file is empty. `toc.dat` and a listing of large objects are never compressed by
`pg_dump`. The directory holds nothing else.

`toc.dat` is closed before any data is written, so a dump that stopped leaves every
entry listed and its files missing or short: in the table of contents' order, but under
`--jobs` largest table first and several at once, so any of them.

**Proof.** `pg_backup_directory.c`, `_CloseArchive`, `_StartData`; `cfopen_write` in
`compress_io.c`, and from v16 the `open_write_func` of `compress_gzip.c`,
`compress_lz4.c` and `compress_zstd.c`; `pg_backup_archiver.c`, `WriteDataChunks`.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); every directory of 13 to 18 under `fixtures/`
(`scripts/test_directory_archive.py`, `test_i116_…`), none written under `--jobs`.

**Relied on by:** [`decisions.md`](decisions.md), "D309", and "D313", a gzip file decoded as a gzip
file's members.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  d=$v/src/bin/pg_dump
  echo "$v" $(sed -n '/^_CloseArchive(/,/^}/p' $d/pg_backup_directory.c |
      grep -oE 'Write(Head|Toc|DataChunks)|cfclose|EndCompressFileHandle|BINARY_W, 0|PG_COMPRESSION_NONE') \
    "|" $(cat $d/compress_*.c | grep -oE '"%s\.(gz|lz4|zst)"' | sort -u) \
    "|" "$(sed -n '/^WriteDataChunks(/,/^}/p' $d/pg_backup_archiver.c | grep -c 'numWorkers > 1')"
done
(cd scripts && uv run python -m unittest test_directory_archive)
```

It prints an uncompressed open, `WriteHead`, `WriteToc`, the close and then
`WriteDataChunks`, `"%s.gz"` to v15 and all three suffixes from v16, and 1; the tests pass.

## I117 — A large-object entry's data is a listing and a file an object

**Claim.** Outside a custom archive a `BLOBS` entry's data is a file an object,
`blob_<oid>.dat`, its bytes and no more, compressed in a directory as a table's file is;
and a listing, never compressed, of a line each, `<oid> blob_<oid>.dat`, in the order
written. The listing is `blobs.toc` to v16, whose one entry holds every object, and from
v17 `blobs_<dumpId>.toc`, one an entry (I12). A directory's entry names its listing and a
tar's does not (I115): `pg_restore` reads an archive before 1.16 through `blobs.toc`
whatever its entry names, and from 1.16 a directory's through the name its entry states,
so v17's and v18's fail over an extracted tar holding large objects, and read it once
each listing is also under the name its entry states.

**Proof.** `pg_backup_directory.c`, `_StartLOs`, `_EndLO` and `_LoadLOs` (`_StartBlobs`,
`_EndBlob` and `_LoadBlobs` before v16); `pg_backup_tar.c`, `_StartLOs` and `_StartLO`.

**Scope limit.** No fixture's large object is empty, nor any entry's group more than one
object from v17.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); `objects`' directories and tars of 13 to 18 under
`fixtures/`, each object compared with the custom archive's
(`scripts/test_directory_archive.py`, `test_i117_…`), and the extracted tar on 13.23 to
18.7 (I120's command).

**Relied on by:** [`decisions.md`](decisions.md), "D309", "D312", each listing's line read for the
object's file it names, and "D314", a tar's objects hopped over to their listing.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  d=$v/src/bin/pg_dump
  echo "$v" $(sed -n '/^_LoadBlobs(/,/^}/p;/^_LoadLOs(/,/^}/p;/^_EndBlob(/,/^}/p;/^_EndLO(/,/^}/p' \
      $d/pg_backup_directory.c | grep -oE 'K_VERS_1_16|tocfname, ["t][^)]*\)|"%u blob_%u\.dat\\n"') \
    "|" $(sed -n '/^_StartBlobs(/,/^}/p;/^_StartLOs(/,/^}/p;/^_StartBlob(/,/^}/p;/^_StartLO(/,/^}/p' \
      $d/pg_backup_tar.c | grep -oE '"[^" ]*\.(toc|dat)[^"]*"|"%u %s\\n"')
done
(cd scripts && uv run python -m unittest test_directory_archive)
```

It prints `tocfname, "blobs.toc")` alone to v16 and from v17 `K_VERS_1_16`, that and
`tocfname, tctx->filename)`; the line; and the tar's listing, `"blobs_%d.toc"` from v17,
its object, with a suffix on v13 and v14 for the compressed tar they refuse to write,
and its line. The tests pass.

## I118 — `pg_restore` finds a directory's file by trying names, and reads it as the name found says

**Claim.** For a file an entry names, a listing, or `toc.dat`, `pg_restore` opens the
first there is of the name itself, then with `.gz`, `.lz4` and `.zst` after it, in that
order, `.gz` alone before v16, and decompresses by the suffix it found, the bare name
read as it is; a name itself ending in a suffix, which `pg_dump` states none of, is
read by that one alone. The method the header states decides how no file is read: it is
asked only whether the build has it, a restore of data refused where not. So a directory whose files
somebody gzipped or gunzipped, `toc.dat` included, restores as it did before, and so does
one whose files are each compressed another way. A file missing under every name fails
the restore there.

From v14 a name holding a path separator is refused as `toc.dat` is read, and a file
found that is not a regular one, a symbolic link included, as it is opened; v13 does
neither.

**Proof.** `compress_io.c`, `cfopen_read` (to v15) and `InitDiscoverCompressFileHandle`
(from v16), and the regular-file test in the second and in v14's and v15's `cfopen`;
`pg_backup_directory.c`, `_ReadExtraToc`; `_discoverArchiveFormat` in
`pg_backup_archiver.c`, which takes a directory for an archive by the same names.

**Scope limit.** Both refusals are a minor release's, v14.25's and its siblings', so an
earlier minor of a major may have neither.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); 13.23, 14.25, 15.20, 16.16, 17.12 and 18.7 run.

**Relied on by:** [`decisions.md`](decisions.md), "D308", "D309", "D312", a
large object's file found by the same names, and "D313", each file decoded by the name found, `toc.dat` and a listing
among them.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  d=$v/src/bin/pg_dump
  echo "$v" $(sed -n '/^cfopen_read(/,/^}/p;/^InitDiscoverCompressFileHandle(/,/^}/p' $d/compress_io.c |
      grep -oE 'fname, "(gz|lz4|zst)"|"%s\.gz"') \
    "|" "$(grep -c 'is not a regular file' $d/compress_io.c)" \
    "$(grep -c 'invalid file name in archive' $d/pg_backup_directory.c)"
done
for v in 13 14 15 16 17 18; do
  echo "## $v"
  docker run --rm -i --memory 512m -v "$PWD/fixtures/$v:/f:ro" \
    "$(cd scripts && uv run python -c "import generate_fixtures as gf; print(gf.ROUTINE_VERSIONS['$v'])")" \
    bash -s <<'IN'
cd /tmp
try() { : >out; pg_restore -f out "$2" 2>err; echo "$1: $? $(grep -v restrict out | md5sum | cut -c1-8) $(head -1 err)"; }
d=/f/edge_cases; try written $d/directory.dir
cp -r $d/directory.dir bare; gunzip bare/*.gz; try gunzipped bare
cp -r bare hand; gzip hand/*; try "gzipped whole" hand
cp -r bare both; for f in bare/[0-9]*.dat; do echo x > both/${f#bare/}.gz; done; try "junk .gz beside each" both
if [ -d $d/directory-lz4.dir ]; then
  mkdir mixed; cp bare/toc.dat mixed; i=0
  for f in bare/[0-9]*.dat; do f=${f#bare/}; i=$((i + 1)); case $((i % 3)) in
    0) cp $d/directory.dir/$f.gz mixed; echo x > mixed/$f.lz4;;
    1) cp $d/directory-lz4.dir/$f.lz4 mixed; echo x > mixed/$f.zst;;
    2) cp $d/directory-zstd.dir/$f.zst mixed;; esac; done
  try "each another way, junk after" mixed
fi
f=$(ls bare/[0-9]*.dat | head -1); f=${f#bare/}
cp -r bare gone; rm gone/$f; try "one missing" gone
cp -r bare link; ln -sf /tmp/bare/$f link/$f; try "one a symbolic link" link
IN
done
```

The first loop prints `"%s.gz"` to v15 and the three suffixes in order from v16, then
`0 0` at v13 and `2 2` after it. The second prints one status and sum, 0 and its own, for
each line of a major but the last two, which are 1: no such file, and from v14 no regular
file, where v13 follows the link and prints 0.

## I119 — A `--format=tar` archive's members are `toc.dat`, each entry's data in order and `restore.sql`, then two blocks of zeros

**Claim.** `pg_dump` writes them in that order and compresses none, refusing `--compress`
but of none: an entry's data is the member `<dumpId>.dat`, in the table of contents' order, and a
`BLOBS` entry's each object's and then their listing (I117). `restore.sql` is a script for
a person and `pg_restore` reads none of it. A member is a 512-byte ustar header, its data,
and zeros to the next multiple of 512, so one's header and size say where the next is. The
size is eleven octal digits and a space, or from 8 GiB a byte of 0x80 and eleven of base
256, most significant first. The file ends in 1,024 bytes of zeros.

**Proof.** `pg_backup_tar.c`, `_CloseArchive`, `_tarAddFile`, `_tarWriteHeader`;
`src/port/tar.c`, `tarCreateHeader`, `print_tar_number`.

**Scope limit.** No fixture's member reaches 8 GiB. Base 256 is observed at 16.15 alone, in
the koji replica's tar, and read in the source at every other major.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); every tar of 13 to 18 under `fixtures/`
(`scripts/test_directory_archive.py`, `test_i119_…`); the koji replica's, by `pg_dump`
16.15, whose `4390.dat` states its 13,309,853,973 bytes as `80 00 00 00 00 00 00 03 19 54 41 15`.

**Relied on by:** [`decisions.md`](decisions.md), "D314", a member found by its header and
its size, an entry's taken to be the next one where a query's plan cuts it, and a tar ending in its zeros taken for one
whose large objects are whole.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  d=$v/src/bin/pg_dump
  echo "$v" $(sed -n '/^_CloseArchive(/,/^}/p' $d/pg_backup_tar.c |
      grep -oE 'AH, "(toc\.dat|restore\.sql)"|WriteDataChunks') \
    "$(sed -n '/^_CloseArchive(/,/^}/p' $d/pg_backup_tar.c | grep -cE '(512|TAR_BLOCK_SIZE) \* 2')" \
    "$(grep -c '((uint64) 1) << ((len - 1) \* 3)' $v/src/port/tar.c)"
done
(cd scripts && uv run python -m unittest test_directory_archive)
```

It prints `AH, "toc.dat" WriteDataChunks AH, "restore.sql" 1 1` at every major, and the
tests pass.

## I120 — `pg_restore` reads a tar whose first member is `toc.dat` and whose others follow in order, whoever made it

**Claim.** It reads a tar front to back and once. Any ustar or GNU header whose checksum
holds is taken; the first member must be named `toc.dat` and nothing else, not
`./toc.dat`; and each later entry's data must lie past the one before it, members between
that no entry owes being passed over. So a tar somebody made of an uncompressed directory
archive's files, or an extracted tar's, `toc.dat` first and the rest in their first order,
reads whole, without
`restore.sql` and without its closing zeros too. Refused are a tar of the directory
itself, one with `toc.dat` later, one whose data is out of order, one GNU tar wrote with
`--format=posix`, whose first member is a pax header, one compressed, and one whose
`toc.dat` states a compression, as a directory's does by default. Over one that
ends inside the member last read, a restore going on to a later entry never returns;
inside one passed over, it fails finding no header.

**Proof.** `pg_backup_tar.c`, `_tarPositionTo`, whose reads up to the next member do not
test for the file's end, and `_tarGetHeader`; `isValidTarHeader`
(`src/port/tar.c`, to v17 in `pg_backup_tar.c`); `_discoverArchiveFormat` in
`pg_backup_archiver.c`, which looks for `PGDMP` and then for a tar header and inside no
compression.

**Scope limit.** The test for a member before `toc.dat` is a minor release's, v14.25's
and its siblings'. v13 finds no fault with one and goes on to it, its
table of contents' lookups then built empty: it crashes over a pax tar and elsewhere fails
to find the first entry's data.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); 13.23, 14.25, 15.20, 16.16, 17.12 and 18.7 run.

**Relied on by:** [`decisions.md`](decisions.md), "D314", the headers taken, a member named
otherwise passed over, and any tar not opening with `toc.dat` refused.

**Re-verify.**

```sh
for v in "$POSTGRES_13_SOURCE_DIR" "$POSTGRES_14_SOURCE_DIR" "$POSTGRES_15_SOURCE_DIR" \
         "$POSTGRES_16_SOURCE_DIR" "$POSTGRES_17_SOURCE_DIR" "$POSTGRES_18_SOURCE_DIR" \
         "$POSTGRES_19_SOURCE_DIR"; do
  d=$v/src/bin/pg_dump
  echo "$v" "$(grep -c 'precedes \\"%s\\" -- perhaps' $d/pg_backup_tar.c)" \
    "$(grep -c 'restoring data out of order' $d/pg_backup_tar.c)" \
    $(cat $d/pg_backup_tar.c $v/src/port/tar.c | grep -oE 'MAGIC\], "[^"]*"|257\], "[^"]*"' | cut -d'"' -f2 | sort -u)
done
for v in 13 14 15 16 17 18; do
  echo "## $v"
  docker run --rm -i --memory 512m -v "$PWD/fixtures/$v:/f:ro" \
    "$(cd scripts && uv run python -c "import generate_fixtures as gf; print(gf.ROUTINE_VERSIONS['$v'])")" \
    bash -s <<'IN'
cd /tmp
try() { : >out; timeout 5 pg_restore -f out "$2" 2>err; echo "$1: $? $(grep -v restrict out | md5sum | cut -c1-8) $(head -1 err)"; }
t=/f/objects/tar.tar; try written $t
mkdir x; tar -C x -xf $t; names=$(tar -tf $t); data=$(echo "$names" | grep -v -e toc.dat -e restore.sql)
for f in ustar gnu posix; do tar -C x --format=$f -cf $f.tar $names; try "made again, $f" $f.tar; done
tar -C x -cf bare.tar toc.dat $data; head -c -1024 $t > short.tar
try "without restore.sql" bare.tar; try "without its zeros" short.tar
tar -C x -cf dot.tar .; tar -cf named.tar x; try "of the directory, ./" dot.tar; try "by its name" named.tar
tar -C x -cf last.tar $data toc.dat; try "toc.dat last" last.tar
tar -C x -cf back.tar toc.dat $(echo "$data" | tac); try "the data reversed" back.tar
gzip -c $t > t.gz; try gzipped t.gz
block=$(tar -tRf $t | sed -n '2s/^block \([0-9]*\):.*/\1/p'); head -c $((block * 512 + 513)) $t > cut.tar
try "cut inside its first data" cut.tar
try extracted x; for f in x/blobs_*.toc; do [ -e $f ] && n=${f#x/blobs_} && cp $f x/${n%.toc}.dat; done
try "extracted, its listings renamed" x
IN
done
```

The first loop prints 0 at v13 and 1 after it, 1, and `ustar  `, `ustar` and `ustar00`,
each with its `\0`, beside the bare `ustar` a written header is given. In the second, a
major's `written`, `ustar`, `gnu`, both `without`
lines and the renamed extraction share one status, 0, and one sum; `posix` to `gzipped`
are not 0, the cut one is 124, `timeout`'s; and `extracted` is as `written` to v16 and 1 from v17 (I117).

## I121 — A restore takes the end of an uncompressed data file for the end of its rows

**Claim.** `pg_restore` sends a data file's bytes to its end and asks for nothing at it,
and the server's `COPY` from a client ends with the data as well as at `\.`. So an
uncompressed file cut on a row's end restores the rows before the cut and exits 0, with no
message, as one compressed again after such a cut does, and one of `INSERT` statements cut
on a statement's end. The `\.` line of I108, or under `--inserts` its two newlines, not
being there is all that says so. **A `\.` ending the file with no LF after it is
refused**, `end-of-copy marker corrupt` (`… is not alone on its line` from 18), as `\.` CR
there is in a file whose rows end in LF, `… does not match previous newline style`: that
table's `COPY` fails, none of its rows kept, and the restore goes on to the next and exits
1; but under `--exit-on-error` it stops there, and under `--single-transaction` nothing is
restored. A file cut inside its compressed stream is not alike across codecs: under gzip
it fails and the restore stops there, no later table restored, even where only the
stream's trailer is gone; under lz4 or zstd, through v18, it restores what decoded before
the cut and exits 0, with no message, as an uncompressed one does, unless the cut leaves a
part of a row, which fails its table's `COPY` alone. v19 fails there as under gzip.

**Proof.** `pg_backup_directory.c`, `_PrintFileData`, whose loop ends where a read answers
nothing; `pg_backup_archiver.c`, `restore_toc_entry`, whose `EndDBCopyMode` sends
`PQputCopyEnd` after it and passes the server's refusal to `warn_or_exit_horribly`, which
stops only under `--exit-on-error`, `--single-transaction` implying it. `copyfromparse.c`
(`copy.c` at v13), `CopyReadLineText`, refuses a `\.` that neither CR nor LF follows.
Under gzip, `gzclose` reports the stream unfinished and `_PrintFileData` exits on it
(`could not close data file`); `compress_lz4.c`'s `LZ4Stream_read_internal` and
`compress_zstd.c`'s `Zstd_read_internal` stop at the file's end and, before v19's
`frame_finished`, ask nothing of the stream there.

**Verified against:** v13.23, v14.25, v15.20, v16.16, v17.12, v18.7, v19.0
(source); 13.23, 14.25, 15.20, 16.16, 17.12 and 18.7 run, lz4's and zstd's cut
streams at 16.16, 17.12 and 18.7; v19 not run.

**Relied on by:** [`decisions.md`](decisions.md), "D312", a file
whole only where its `\.` and an LF end it, and "D313", a compressed one so too;
`backfill/unread.rs`, `not_whole`.

**Re-verify.**

```sh
for v in 13 14 15 16 17 18; do
  echo "## $v"
  docker run --rm -i --memory 512m -v "$PWD/fixtures/$v:/f:ro" \
    "$(cd scripts && uv run python -c "import generate_fixtures as gf; print(gf.ROUTINE_VERSIONS['$v'])")" \
    bash -s <<'IN'
cd /tmp
chown postgres .; export PGUSER=postgres PGHOST=/tmp
gosu postgres initdb -D pg -A trust >/dev/null 2>&1
gosu postgres pg_ctl -D pg -o "-k /tmp -c listen_addresses=''" -l log -w start >/dev/null
psql -qc "create table a as select g i, repeat('x', 50) t from generate_series(1, 2000) g"
restore() { createdb $1; pg_restore -d $1 $1 2>err; echo "$1: $? $(psql -Atc 'select count(*) from a' $1) $(head -1 err)"; }
pg_dump -Fd -Z0 -f rows; pg_dump -Fd -Z0 --inserts -f inserts; pg_dump -Fd -f again; pg_dump -Fd -f inside
for d in rows inserts; do f=$(ls $d/[0-9]*.dat); head -n 100 $f >y; cp y $f; restore $d; done
f=$(ls again/[0-9]*.gz); gunzip -c $f | head -n 100 | gzip >y; cp y $f; restore again
truncate -s -20 $(ls inside/[0-9]*.gz); restore inside
[ "${PG_MAJOR:-13}" -ge 16 ] && for z in gzip lz4 zstd; do
  pg_dump -Fd -Z $z -f end_$z; truncate -s -4 $(ls end_$z/[0-9]*.*); restore end_$z
  pg_dump -Fd -Z $z -f half_$z; f=$(ls half_$z/[0-9]*.*); truncate -s $(($(stat -c %s $f) / 2)) $f; restore half_$z
done
psql -qc "create table b as select * from a"; pg_dump -Fd -Z0 -f marker
truncate -s -3 $(ls marker/[0-9]*.dat | head -1); cp -r marker cr; printf '\r' >>$(ls cr/[0-9]*.dat | head -1)
rows() { psql -Atc "select count(*) from $2" $1 2>/dev/null || echo none; }
both() { n=$1$2; createdb $n; pg_restore $2 -d $n $1 2>err; echo "$n: $? $(rows $n a) $(rows $n b) $(grep -m 1 ERROR err)"; }
both marker; both marker -e; both marker -1; both cr
IN
done
```

It prints `0 100` for the first three at every major and `1 0` with an error for `inside`.
From v16, both gzip ones print `1 0`, `could not close data file`; the four under lz4 and
zstd `0` and fewer rows than 2000, none where the cut leaves no block whole, with no error.
A cut leaving part of a row instead prints `1 0` and its `COPY`'s failure: 20,000 rows of
`a` cut halfway under lz4 do. Last, at every major, `marker` and `cr` print `1 0 2000` and each
its refusal of the marker, `marker-e` `1 0 0` and `marker-1` `1 none none`.
