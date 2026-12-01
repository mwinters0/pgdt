# P8 — `--inserts` and `--column-inserts` rows

**An `INSERT` run is read as a `COPY` block is read, at every level.** Today the
map locates and attributes a run (`DataBlock::InsertRun`, `decisions.md`,
"D33") and nothing reads its rows. This phase gives a run the row reader a
`COPY` block has, and the same standing everywhere above it: a data-level parse
records its count, census, statistics, refusals and longest row; `pgdt query`,
the provider, `pgdt sql` and `pgdt info` read it as a block. That is "A parse
does all the work a later query could use" (`roadmap.md`) applied to the second
row source.

**Its first slice produces evidence and lands no crate code**, and the slice
after it is held to that evidence before any reader is built ("Slices").

## Scope

**`INSERT` runs, and nothing else.** Every shape `pg_dump` writes for a table's
data under `--inserts` at a supported major is read
(`dumpTableData_insert`, `pg_dump.c`):

- `--inserts` and `--column-inserts`;
- `--rows-per-insert=N`, a statement `VALUES\n\t(…),\n\t(…);` holding up to
  `N` rows — so **a run's row count is its tuples, not its statements**, which
  the map counts today;
- `--on-conflict-do-nothing`'s ` ON CONFLICT DO NOTHING` suffix, and
  `OVERRIDING SYSTEM VALUE` before `VALUES` for an identity column;
- `INSERT INTO t DEFAULT VALUES;`, one statement per row, for a zero-column
  table, or under `--column-inserts` for one whose every column is generated;
- `standard_conforming_strings = off`, under which a literal holding a
  backslash is written with each backslash doubled and no `E` (I50);
- load-via-partition-root's `INSERT INTO <root>`, the `-- load via partition
  root <root>` marker surviving `--inserts` (I2): a run fills the
  `partition_root` a `COPY` block's header carries, so `target_settled` and the
  descendant reads treat it as they treat a block.

**`KD9`'s three cuts are this phase's slices**, landed after a profile prices
them; the row reader is the caller that can say which of the scan's work is dead
weight.

**Not in this phase.** A non-UTF8 `client_encoding`, which fails loudly today
and would touch every decoder — a Future item (`roadmap.md`, "Future — wanted,
unscheduled"). `KD1`, which stays `(c)`: a run whose rows start is recorded
reads under either of its span shapes, so `--disable-triggers` costs a run its
attribution and not its rows. CSV-format `COPY` stays where the roadmap's Future
section puts it.

## Which statements are read

**The literal rule's floor and ceiling, applied to a statement**
(`roadmap.md`, "A literal is guaranteed in `*_out`'s form and never read past
`*_in`'s"). The input contract is valid PostgreSQL whoever wrote it, and a full
SQL parser is a permanent non-goal; this is the line between them.

- **Floor, guaranteed:** every form `pg_dump` writes at a supported major. A
  number bare, a leading `-` and an exponent's sign included, or quoted where
  it is `NaN` or an infinity; `B'…'` for `bit` and
  `varbit`; `true` and `false`; `NULL`; `DEFAULT` in a generated column's place;
  every other value a string literal, `''` doubling a quote and, under
  `standard_conforming_strings = off`, `\\` a backslash.
  A literal may hold a raw newline, so **a row may span lines**.
- **Ceiling:** a `VALUES` list of SQL *constants* — a token the server turns
  into a value with no expression. Between floor and ceiling, read where free:
  `$$…$$`, `E'…'` under either setting, `U&'…'`, `X'…'`, a leading `+`, a
  number with `_` separators (PG16+).
- **Never read:** a cast, an operator or function call, any other expression,
  `INSERT … SELECT`, `ON CONFLICT DO UPDATE`, `RETURNING`, a `WITH`.

**A statement outside that is our shortfall, not the dump's fault, so it does
not fail a parse.** The map records the run as unreadable at the line that
statement begins on, and a read of its table refuses naming the line —
numbered as psql numbers a file's lines, its byte offset beside — and the
construct; every other table reads.

**A bare number is the constant the server makes of it, assigned to its column
as the server assigns it.** `scan.l` and `make_const` type it `int4`, `int8` or
`numeric`, a leading `-` negating it in place (`doNegate`), and the column's
assignment cast from that type decides the value. So a numeric column reads it
as spelled but for an integer-form `-0`, which is the integer `0`: a float
column reads `0` where `pg_dump` wrote `float8out`'s `-0`, the round trip's
loss and not ours, which the manual states. A string column, and a no-DDL
`column<N>`, reads the constant's output (`007` as `7`, `1e3` as `1000`). A
column no assignment cast from those types reaches — `bool`, `date`, `json`
among them — refuses it as a field ("A refused field in a run"), the server
refusing the statement. An integer column takes a `numeric` constant as the
cast does, rounded half away from zero (`1.5` as `2`) and refused as a field
past its range: the server accepts it, so neither a field refusal nor our
shortfall says what a restore does. The run's columns give each kept column its class where
8.3 transcodes. Why: the input contract is SQL as a server reads it, as a
partition written through its root reads; the ceiling gives no value a meaning
no server gives. Rejected: the spelling handed to every column's input, which
reads `1` in a `bool` column as `true` where every server refuses it; the
source database's value, which its `COPY` holds and a restore of the run does
not; a bare number refused in a string column, valid SQL refused for no saving.

**A `money` column, and one whose type's casts are the dump's own `CREATE
CAST`s — a base type, a shell, an extension's or an undeclared one — take a
bare number as our shortfall; an object identifier type's column reads it as
the OID it spells**, as `oid` does. Why: `money(int4)`, `money(int8)` and
`money(numeric)` scale by the restoring server's `frac_digits` (`cash.c`),
which no dump states, where every `reg*` input reads a digit string as that OID
(`regclassin`), so the cast's value is every server's — the name a restore
prints is its catalog's, as a quoted name's OID is; `pg_cast.dat` reaches the
`reg*` types from `int4` and `int8` alone, so a `numeric` constant is refused.
Rejected: `money`'s integer constants read as their digits, whose stored amount
and sign are still the locale's; a `SET lc_monetary` read for SQL `pg_dump`
never writes (`KD13`); `reg*` as our shortfall, refusing a table over a value
every server assigns alike.

**A bit-string constant is the `bit` the server makes of it, assigned to its
column as the server assigns it**, as a bare number is. `X''` and `B''` are one
`bit` constant (`make_const`, `bit_in` refusing a digit but `0` or `1`), which
a `bit` or `varbit` column takes and a string column takes by the I/O cast,
storing `bit_out`'s digits; every other column — `bytea`, an integer, an array,
an enum, a composite — refuses it as a field, the server refusing the
statement. A `"char"` column refuses it too, as it refuses a bare number,
where 13 and 14 store its first digit (`KD192`), and a dump's own assignment
cast from `bit` goes unread (`KD185`). A column whose type's casts are the
dump's own takes one as our shortfall, as it takes a bare number: `pg_dump`
writes a bit string only where its result column is `bit` or `varbit`, a
domain reported as its base type, so hand-written SQL alone meets one there.
Why: the ceiling gives no value a
meaning no server gives, and `X'41'` read into a `bytea` as escape-format text is `01000001`, four bytes a
hex digit, a value no server holds and one that carries a batch's `i32`
offsets past the bound they are cut at (`OFFSET_CUT_BYTES`). Rejected:
bounding the cut alone — a written value's decoded size counted toward it, or a
value longer than its tuple refused — which keeps the wrong value and checks
every value for a premise the rule makes true
([2026-11-30](../status/history/2026-11-30.md), "Decisions reviewed: the
2026-11-29 repoint findings"); the digits in a column whose casts are the
dump's own, a value no server gives where its type is not string-category;
a dump's `CREATE TYPE … CATEGORY = 'S'` read to class one, which reaches no
extension's type, `pg_dump` dumping none
([2026-11-30](../status/history/2026-11-30.md), "Decisions reviewed: a bit
string where the casts are unread; `8.22` admitted").

**A column of one of `information_schema`'s domains is a column of its base
type** — `cardinal_number` an `integer`, `character_data` and `yes_or_no` a
`varchar`, `sql_identifier` a `name`, `time_stamp` a `timestamptz(2)` — in its
Arrow type and in what it makes of a bare number or a bit-string constant.
`pg_dump` never dumps that schema, so no dump declares them, yet a table
created from one of its views carries them, and `pg_dump` writes the base
type's constant into each, the server reporting a domain as its base type.
An extension's domain, which the dump declares neither, stays our shortfall
(`KD206`). Why: the five are every supported server's, alike, so reading them
gives no value a meaning no server gives, where refusing a table over them
refuses `pg_dump`'s own output. Rejected: the spec's "undeclared one" read
literally, which refuses that output; an extension's domains named likewise,
whose definitions are the extension version's
([2026-11-30](../status/history/2026-11-30.md), "Decisions reviewed: a bit
string where the casts are unread; `8.22` admitted").

**An escape string's `\v` is our shortfall**: v17 reads it as a vertical tab
and v13 to v16 as `v` (I97), and which major restores a dump is not the dump's
to say, so either reading is a meaning some supported server does not give.
Rejected: v17's reading as the newest major's, the ceiling's rule for a
widening, which this is not; v13–v16's, as `KD84` reads an `oid`, a reading
filed as a deficiency, there to keep a field from failing a parse where this
refusal costs one table.

**A reader may declare a floor on the restoring major**, opting into what the
majors from it read. The literal rule's majors are every supported one; under
a floor they are those from it, so a spelling is refused where every one of
them refuses it, read where those that read it give it one meaning, and our
shortfall where they disagree. A floor of 17 reads `\v` as a vertical tab.
This phase builds what `\v` needs; every other spelling majors read
differently aligns around the floor in P46 (`roadmap.md`, "P46 — One reading of
what majors read differently"), and the slice landing it amends `roadmap.md`, "A
literal is guaranteed in `*_out`'s form and never read past `*_in`'s". **The
floor is fixed where a dump is opened**, an option on every surface D103's
value modes have, and the map is neutral to it: it records a run's first
statement holding a `\v` as needing a floor of 17, not as unreadable, a read
under none refusing the table naming that line. **Such a run's census and
statistics are kept as the floor it needs reads it**, `\v` a vertical tab: a
floor reads a spelling only where every major from it gives it one meaning, so
every floor that reads a run reads all of it alike, and none can contradict
what the parse kept. A field that reading refuses in a `\v` statement fails no
parse, a strict one included, since a major below the floor may take it; it is
recorded apart, as an ignoring parse records one but in a record no parse
reads, and a read under the floor fails at it as it reads it, as at any field
its statement holds. Why: the restoring major is the reader's to
know, one cache serves either reading, and a parse does all the work a later
query could use (the 2026-11-24 history entry, "Decisions reviewed: a `\v`
run's census under the floor"). Rejected: a `\v`-only switch, a flag for each
change of meaning a major makes; an exact major, which a dump restored onto a
newer server outgrows; the floor fixed at parse and recorded, which re-parses a
dump to change it (D103's "recording the mode"); a `\v` run keeping no census,
which leaves a typed read under the floor nothing to plan over (D35); its
census re-read by each read under the floor, the parse's work redone by every
query; the floor read in the strings mode alone, a typed read refusing; such a
field in the ignoring parse's record, which a default parse over the cache
fails at (D182; the 2026-11-24 history entry, "Decisions reviewed: a `\v`
statement's refusals recorded apart").

## Which columns a run has

**A run has exactly the columns a `COPY` of the same table would list**, so a
table reads the same whichever way it was dumped (`TableColumns`, I5) — but for
a partition whose column order is not its root's, written through the root
(below).

- **`--column-inserts`** names them, as a `COPY` header does; `pg_dump` leaves
  a generated column out of the list, as `COPY` does.
- **Plain `--inserts`** names none: its positions are the declared, non-dropped
  columns in order, a generated one written `DEFAULT`. Where the DDL is held, a
  `DEFAULT` must fall on a generated column, which is then left out of the run's
  columns; a `DEFAULT` anywhere else refuses the table's read, the value being
  the restoring server's and the column one a `COPY` lists, which a run with no
  DDL cannot know (below).
- **No DDL and no column list** (`--data-only --inserts`): the columns are
  `column1` … `columnN`, PostgreSQL's own names for an unnamed `VALUES` list's,
  read as strings. A position holding `DEFAULT` in the run's first tuple is a
  column the run does not state, as one a column list omits — `pg_dump` writes
  a generated column's so in every tuple (I99) — and is left out, the rest
  keeping their positions' numbers; a later tuple holding a value there, or
  `DEFAULT` where the first held one, refuses the table's read. Settled at the
  first tuple, as the DDL's generated column is, it reads exactly what a
  whole-run rule would. Rejected: refusing the table, which reads nothing where
  the file holds every value; renumbering past the omitted position, which
  makes `column<N>` other than the server's name for the Nth value; settling
  the columns over the whole run, which refuses the same tables and holds a
  run's columns until its last statement.
- **A plain run written through a partition root reads in the root's order**,
  the table its `INSERT` names, as a restore reads it — though `pg_dump` writes
  the partition's values in the partition's order (`dumpTableData_insert`), a
  limitation its manual states under `--inserts`. Where the orders differ, a
  value its root column's `*_in` refuses is a refused field ("A refused field
  in a run") and one that fits is read in the root's column, as a restore
  stores it. Why: the input contract is SQL as a server reads it (`roadmap.md`,
  "The input contract is valid PostgreSQL, not `pg_dump`'s output"), a
  `-- load via partition root` comment changes no statement's meaning, and
  with no DDL `column<N>` is the root's positional reading already. Rejected:
  the partition's order, `pg_dump`'s intent, which a comment would select;
  refusing such a table, whose statements the server gives a meaning; an
  opt-in reading the partition's order.
- **The map warns of each such partition at the metadata level**, where the
  DDL is held and the run's TOC entry names it: the root, the partition, both
  orders, and that its values read in the root's, as a restore reads them —
  raised whether or not a field fails, a value that fits being otherwise
  silent. Nothing to compare, nothing raised. That `pg_dump` writes the
  partition's order under the root's name is owed an invariant entry, verified
  against `dumpTableData_insert` at each major by the slice relying on it.
- **Hand-written runs** reorder each statement's columns by name to the run's;
  statements naming different *sets* refuse the table's read, as blocks naming
  different sets do (`TableColumns::settle`).

## A run is a block

**A run is a block like any other**: a header — its table and the columns
"Which columns a run has" settles — a `partition_root`, an address and a
record (`decisions.md`, "D168"). What differs between the two row sources is a
**row-syntax tag** on the block, `COPY` text or `INSERT`, so every reader keyed
on a block — the replay plan, the statistics, `pgdt info`, the provider — reads
a run with no second path. The address gains the `data_offset` a `COPY` block
has, at the run's first `INSERT INTO` byte, which reads both of a run's span
shapes: a TOC comment absorbed ahead of the rows, or none where
`--disable-triggers` puts a statement between them (I31, `KD1`). A cache-format
bump (`bump-cache-format`). Rejected: `InsertRun` kept its own type, every
consumer taught it separately.

**A zero-row table's run is a zero-row block.** `pg_dump` writes its `TABLE
DATA` comment and no statement, and a table is listed from its blocks, so
without one it would vanish where its `COPY` dump lists it empty. A `TABLE
DATA` comment followed by no statement before the next entry records a run of
no rows, its columns the DDL's. With no DDL there are no columns to give it and
the table stays unlisted, which the compatibility matrix says. Rejected:
leaving it unlisted, which breaks "What verifies it"'s *identically*; listing
every table the DDL declares, which changes what a `COPY` dump lists too (a
table under `--exclude-table-data`).

## The row unit, and the positions the map records

**A run's row is a tuple**, at the file offset of its `(`. A `COPY` row is a
line, and every position the pipeline keeps — a row's offset, a row group as a
byte range, a resume, `max_source_span`, the longest line, a ledger draw —
assumes so; a newline is a safe restart in a `COPY` block and not in a run,
where a literal may hold one.

- **The map records checkpoints**: tuple starts at which the lexer's state is
  known — each row group's start at the data level, a fixed spacing at the
  metadata level. The leader lexes every byte of a run already, so they cost
  nothing to find.
- **The map records where psql's line count stands**: each block's first file
  line, and each place a run's record holds the line it names, as the LFs its
  pass counted to it, beside its offset: a checkpoint's tuple, an unread or
  `\v` statement's first line ("Which statements are read") and a refused
  field's `;` ("A refused field in a run"). So a refusal names the line psql
  would from the record, reading nothing back from the dump (D183). A
  `COPY` block needs no checkpoint's, a row being a line, and its refusals
  keep the server's `COPY` count. Rejected: a sparse line index apart from the
  blocks, a second index only refusals read.
- **Every cut lands on one**: a partitioned replay's, a resume's, a row group's
  boundary. A run is never resynced at a newline (D51's resync is `COPY`'s).
- **The longest line becomes a run's longest hold**: from the first byte the
  carry holds at a line's end — a held tuple's `(`, or else the line's start —
  to that LF, what the carry keeps, the bound measures and the ledger draws for
  a tuple held past its chunk as for a long line (D158, D159), so a read's
  carve and floor are exact for a run read from its start and over a read
  resumed at a checkpoint by at most a line's head (D160, D161).
- **A held tuple's row is charged beside it**: the row its read writes of it,
  at most twice the unit for every form `pg_dump` writes, is held in storage
  whose growth keeps nothing it outgrew, as a line past its chunk is (D139),
  and charged at that bound with the unit — drawn with it before the copy by a
  pass (D158), a term beside it in a query's plan (D160) — so the floor
  refuses what one reader cannot hold (`KD196`).
- **A row's excess is drawn exactly, and a line's rows are a reader's term**:
  an `X''` string writes four bytes a hex digit, and a bare number in a text
  or integer column as many digits as its value has, so no multiple of a
  tuple, and no term a column, bounds what a tuple or a line of them writes;
  a negative bare number in an object-identifier column writes its `int4`
  wrapped, as the binary-coercing cast stores it, ten digits of `-1,`'s
  three. The excess of a row over twice its tuple is sized from the lexed
  tuple, one whose lexer met an `X''` string, a bare number with an exponent,
  or, in a run whose columns hold an object-identifier class (settled at its
  founding), a negative bare number, and drawn at the `)` closing it, before the row is written, held or within its
  chunk: what its reader holds and the excess, drawn for the tuple, so the
  reader's next draw returns it. A draw that would wait gives up the chunk
  and what it carries and reads again from the tuple's `(` (D158), so nothing
  waits holding a unit or a chunk. The map records each block's largest
  excess beside its longest line, and a query's plan carves the two summed
  (D160, D188), so the floor refuses before a byte is read an excess one reader
  cannot hold (D161). The rows a line within its chunk writes,
  at most twice the chunk term but for that excess, are charged to each
  reader of a run, not left to the reserve (D3) (`KD197`): the least a
  reader draws while it reads a run, a held line's charge passing it, and a
  query's plan carving it for each reader where it reads a run's block, read
  as the line at its factor as a held line's rows are (D187).
  Rejected: refusing a row past twice its tuple, which a restore reads; a
  static bound of four times the unit and a term a column, charging every
  real dump's unit for forms it never holds and bounding no line; holding a
  tuple whose row passes twice it as a unit, its excess drawn at the next
  absorb, which holds a tuple within its chunk and stalls the rest of that
  chunk for a read; a draw standing for the whole run, which the next absorb
  returns, a reader drawing for one line at a time; the excess drawn on the
  reader's present line, held until that line changes, a draw never
  shrinking its line's; sizing every tuple, which a real dump's scan pays
  for forms it never holds, or every one holding a negative bare number,
  which its signed columns pay for; a larger factor for a run with an
  object-identifier column, charging each such run for a form `pg_dump` never
  writes and carrying a factor a block beside its excess; a negative OID
  written unwrapped, as `oidin` reads it, which a typed read leaves unparsed
  (D55) and which takes a row out of `*_out`'s form; the excess left to a query's live draw, met
  mid-read where a plan refuses it at the floor; a term on every parse's
  readers, moving a `COPY` dump's carve for a form it never holds; a query's
  line term in bytes alone, its decode reserving off a row up to twice the
  line (D154).
- **A statement is bounded as a `COPY` line is**: a restore's psql collects a
  whole statement before sending it, and the server takes a query message of at
  most about `MaxAllocSize`, so a restore refuses a longer statement and every
  tuple in one is under it. Owed an invariant entry beside I71, verified against
  psql's, libpq's and the backend's source by the slice that relies on it, and
  refused as a line past I71's is.

## How a tuple reaches the pipeline

**Each tuple is transcoded to one `COPY`-text row** in a per-reader scratch
buffer, and the pipeline from `RowSplit` down reads it unchanged: the decoders,
the predicates, the census, the gatherer, the strict check and `\N`'s NULL. The
row's offset and each field's file offset are carried from the source, so a
refusal and a group still name file positions. **`COPY` text is the one row
form inside**, as an archive entry's payload already is (P41): many syntaxes
outside, one inside.

The cost is a copy per row, beside a run's lexing, and a run's strings lose the
zero-copy views a `COPY` block's get (D46), always copied. Rejected: a second
escape dialect at each leaf and at `RawRow`/`RowSplit`, a second `push_field`
site (D28) taught to every leaf; a per-field hybrid keeping views by mixing
buffers within a row. Reopens: a profile showing the transcode, not the lex,
dominating a run's read.

## A refused field in a run

**A run's field is refused as a `COPY` field is, numbered as psql numbers it.**
A restore of an `--inserts` dump under `ON_ERROR_STOP` fails at the first
statement holding a value its type's `*_in` refuses; without it, it loses that
statement's rows and goes on. So a data-level parse fails at the first refused
field, **raised when its statement closes**, as a restore fails, where a `COPY`
block's is raised at its `CopyEnd`. It names the table, the column, the value,
**the file line holding the statement's `;`** — psql's `psql:<file>:<line>`
prefix numbers the last line it read, which for a statement is that one
(`pset.lineno`, `src/bin/psql/mainloop.c`) — the tuple's place in its statement,
and the field's byte offset. `--postgres-invalid-values=ignore` and `strict`
apply unchanged, and a query decoding the field fails the same way
(`roadmap.md`, "A literal is guaranteed in `*_out`'s form and never read past
`*_in`'s").

## A run is held to the device-bound target

**A run is bulk-row data, so "device-bound from HDD through NVMe, at flat
memory" binds it** (`roadmap.md`, "Project goals"), and `KD9` records that it
does not meet it. Checkpoints make a query over a run parallel; this phase also
makes the parse that maps one parallel. A byte inside a run has a quote state
the bytes before it decide: at a line's start, between tokens or inside a plain
or an escape literal. So a piece is cut at the first line beginning as the
run's statements or tuples do, which in `pg_dump`'s output only a line between
tokens does (`dumpTableData_insert`), and read from there; the pieces are
settled in file order, each one's guess held to where the piece before leaves
the lexer and the run; a refuted
piece is read again from where it starts, and one starting outside those
states — a dollar quote or a comment in a hand-written run — is read serially,
correct and slower. Rejected: lexing every piece from each state before any is
read, which lexes each three times and crosses or holds its bytes twice, to
spare the refuted pieces their second read
([2026-11-27](../status/history/2026-11-27.md), "Decisions reviewed: a run's
piece read from a guessed entry"). `KD9`'s three cuts land first, after a profile
prices them. **The target binds what a parse reads a run at unasked**, not a
`--jobs` its user must know to state: a plain file's one worker (D2) is
decided again from the pieces' readings (slice 15).

## What verifies it

- **A differential against `COPY` is the primary oracle.** Every generated
  schema is dumped at every routine major under `--inserts`,
  `--column-inserts`, `--rows-per-insert` and `--on-conflict-do-nothing`, and
  each table, a zero-row one included, reads
  *identically* — batches, statistics, census, counts — to the same table read
  from its `COPY` dump; but a table a plain run writes into through its root in
  another column order ("Which columns a run has"), which is held to the
  restore's answers instead (D130); a float's `-0`, which a restore stores
  as `0` ("Which statements are read"); and a table TimescaleDB answers
  `pg_dump`'s `SELECT … FROM ONLY` for otherwise than its `COPY … TO`, a
  2.18–2.21 `hypercore` chunk and a root from 2.28 (TS5, TS8), its run held
  to its own count and its restore's answers (D130), a compressed chunk's read
  refusing in both (D134). Rejected: generating the `INSERT` sets under a
  setting that makes the two agree, which no user's `pg_dump` runs with.
- **A partition written through its root in another order is held both
  ways.** A generated hash-on-enum root whose leaf's reordered columns' types
  fit each other's has its plain sets' answers hold the rows in the root's
  columns, and its root read with its descendants is held to them in every
  `INSERT` set. `shuffle`'s refusal is held to its answers: a `default`
  data-level parse of each plain set fails at the first `restore-error`'s
  statement, naming `public.shuffle`, `id` and the value its error names,
  where the load routed a row to `shuffle_z`. The rest of those dumps stays
  under the `COPY` differential, both opened under `ignore` (D103).
  Rejected: holding the refusal alone, leaving the fitting case, the one a
  server answers row for row, untested; excluding such tables from every
  check.
- **The emitter register reads `dumpTableData_insert`'s literal forms** into
  `emitters.tsv`, so a form a new major adds fails the check (D71).
- **Hand-written fixtures** hold the ceiling's forms (`$$…$$`, `U&'…'`,
  `X'…'`, a signed number, `_` separators), each shape refused, a literal
  spanning lines, a `standard_conforming_strings = off` dump, the no-DDL
  `column<N>` case with a generated column among its tables, and a table whose
  every column is generated under
  `--column-inserts`.

## The scanner recognises a run

**A run is a block at the scanner as it is in the model.** The scanner gains a
run state and emits a run's block events — its start, a row per tuple already
transcoded, its end — which the map consumes as it consumes a `COPY` block's, so
the map's own `Mode::InsertRun` goes, and the replay resumes the scanner inside a
run at a checkpoint as it resumes inside a `COPY` block. This supersedes D33's
"`INSERT` runs at the map", rewritten when it lands. Rejected: the map
recognising runs and the replay reading them with a second, run-only reader.

## Where it lives

**A new concept, "The `INSERT` syntax", beside "The `COPY` format"**
(`concepts.md`); each slice adding a module claims it there as it lands.

- **pgdt-dump** — `insert.rs` or `insert/`: the tuple reader and its
  transcoder, over a caller-owned slice as `copy.rs` is ("Four decisions that
  keep later phases additive", `roadmap.md`), so P41's archive entries reuse
  it. SQL syntax read over `lex.rs`, and read by the scanner and every pass
  above, all of which sit above pgdt-dump (D68). `map::statement::StatementScan`
  moves into it **extended, not rewritten** — a position for the `;` and for
  each tuple's bounds — so one statement-end rule stays, on the scanner's
  lexer (I50). What it documents and a caller reusing it leans on: the
  trailing-`;` test is ASCII whitespace, and `feed_line` joins lines with `\n`
  between them and never before the first.
- **pgdt-dump** — `lex.rs`: the entry states a run's piece is read from, of
  "A run is held to the device-bound target", the one lexer.
- **pgdt-query** — `QueryOptions`: the restoring-major floor, beside D103's
  value modes, handed to the transcoder where a run is read.
- **pgdt-model** — `persisted/span.rs` and the record: the block's row-syntax
  tag, a run's `data_offset` and its checkpoints, block-relative as the record's
  offsets are (D168).
- **pgdt-dump** — `scan/piece.rs`: a block's piece read and its answers
  folded, a run's beside a `COPY` block's, the fold being the scanner's own
  rules; **pgdt-mapping** — `interior/`: the split, the dispatch, the settle
  and the re-read, for either shape.
- **pgdt-io** — `source.rs` and `arrangement.rs`, under "Memory and
  parallelism": a source's recommendation as a ceiling to probe up to from
  one, beside the count it already answers, and the `Jobs` it resolves to.
  **pgdt-mapping** — `interior/width.rs`: the probe, a controller handed each
  window's bytes and duration by the dispatch and answering the next width,
  holding no clock; the readers above the width parked as D162's are, their
  seats off. **pgdt-mapping** — `interior.rs` and `forward.rs`: the ceiling on
  the `scan arrangement` line, the widths settled on `scan complete`, the
  pass's own lines (D64; `docs/status/history/2026-12-01.md`).
- **The record and the scripts**: the statement bound in
  `postgres-invariants.md`; the flag sets in `generate_fixtures.py`, the
  `INSERT` forms in `emitter_register.py`.

## Slices

Each makes the next one's mistakes visible; STATUS carries the checklist.

1. **Fixtures and the register, no crate code.** `--inserts`,
   `--column-inserts`, `--rows-per-insert` and `--on-conflict-do-nothing` sets
   for every generated schema
   at every routine major; the hand-written fixtures; `dumpTableData_insert`'s
   forms in the emitter register; the statement bound verified and filed.
2. **The tuple reader and transcoder**, over a slice, each fixture row's
   transcoded bytes held to the `COPY` dump's line for the same row, byte for
   byte, a generated column apart.
3. **The scanner recognises a run as a block.** The model's tag, `data_offset`
   and a tuple count (a cache-format bump); the run's columns, each one's class
   for a bare number, its
   unreadable-statement record and its first `\v` statement's, and the zero-row run settled here, with the
   partition-order warning and the generated shape whose reordered types fit.
4. **The mapping pass records a run**: census, statistics, refusals, longest
   hold, checkpoints.
5. **Reading a run**: the replay, `pgdt query`, the provider, `pgdt sql` and
   `pgdt info`, cut and resumed at checkpoints; the `COPY` differential of
   "What verifies it" over every fixture; the manual and the compatibility
   matrix.
6. **A profile of a run's mapping pass, then `KD9`'s three cuts**, each priced
   by `--count-pair` (D108); its input holds tuples held past a chunk, whose
   line-at-a-time join the profile prices.
7. **The parallel mapping pass over a run.** Instrument:
   `parallel-scan-throughput` given the `INSERT` shape's `parse` legs, warm at
   its `--jobs` axis and cold on the NVMe at the counts its regime test admits
   (`measurements.md`, "Scan throughput by input shape"); the scan-throughput
   figures, at one worker, keep reading a run serially
   ([2026-11-28](../status/history/2026-11-28.md), "Decisions reviewed:
   `8.7.6`'s instrument").
8. **The restoring-major floor**, admitted after the spec and taken after
   5, which it reads through: the option on every surface, `\v` read under a
   floor of 17, the roadmap's literal rule amended, and the manual's row.
9. **A no-DDL run's `DEFAULT` positions**, admitted after the spec and taken
   after 8.3.1, before 8.3.2: left out of the run's columns at its first
   tuple, as "Which columns a run has" says, and the no-DDL fixture given a
   generated column.
10. **psql's line count in the map**, admitted after the spec and taken after
    8.3.15, before 4, which names it: each block's first file line recorded
    (a cache-format bump) and kept by every mapping pass, its resume and its
    interior pieces, an offset in a run turned into a line from it; `4` puts it
    on each checkpoint it records.
11. **An unread and a `\v` statement's line in the map**, admitted after the
    spec and taken after 8.4.4, before 5, which names them: the LFs to each
    one's first line recorded beside its offset (a cache-format bump), as a
    checkpoint's and a refused field's are.
12. **A held tuple's row charged beside it**, admitted after the spec and taken
    after 8.8.1, before 6, whose profile and cuts then read the `Written` that
    ships: the row in a mapping grown as a long line's, charged at twice its
    unit beside it, read as the line its reader reads, by a pass's draw and a
    query's plan, the bound pinned by a test; `long-line-resident`'s `insert` legs re-taken as its evidence.
13. **A row's excess drawn and a line's rows charged**, admitted after the
    spec and taken after 12, before 7, whose workers each hold both: a row's
    bytes past twice its tuple sized from the lexed tuple and drawn before it
    is written, held or within its chunk, a draw that would wait giving up
    what it holds; and the rows a line within its chunk writes charged to each
    reader of a run at twice the chunk term. Two rows, the halves sharing no
    mechanism: the excess, then the line's rows, each pinned by tests and no
    figure re-taken, no form `pg_dump` writes passing twice its tuple.
14. **A `COPY` block's piece read beside a run's**, admitted after the spec
    and taken after 8.7.1, before 8.7.2, which builds the run's orchestration on
    the split it leaves: `interior/piece.rs` whole moved into `pgdt-dump`'s
    `scan/piece.rs`, its recorder still handed in, and the `internal` items
    only it named made private; no behaviour changed.
15. **What a parse that states no `--jobs` reads a run at**, admitted after
    the spec and taken after 17, whose readings with 7's decide it: D2 recommends a
    plain file one worker on the premise that no split reaches a run, which 7
    refutes, so such a parse reads every run serially, short of the target
    ("A run is held to the device-bound target"). D7 leaves whether to cut to
    the caller, so a run and a `COPY` block may be answered apart; grilled
    with 7's, 16's and 17's readings in hand, and taken after 19. **Whether
    an unstated `--jobs` splits a run is decided from what the run's own read
    observes, never from the device's name** (D10's refusal kept): no fixed
    count suits every device read, four gaining on the NVMe and the SATA SSD
    and losing to one on the HDD. **The signal is a rate probe**: a window
    of pieces read wider is kept only where the bytes it delivers a second
    rise past a margin, so the decision measures what it decides. **It
    reaches a `COPY` block as it reaches a run**, one mechanism, and **widens
    at most to the CPU quota the budget affords**, four being the tuning
    baseline and never the ceiling. **A plain source alone is probed**, a
    local compressed one keeping D2's count, whose `.xz` column dips at two
    before it gains. **A source's recommendation gains a second shape, a
    ceiling to probe up to from one**, which the plain source answers at
    the quota; the mapping pass's interior split probes, and a reader
    planning before it reads, a query's replay, takes the floor, so
    `pgdt query` over plain is unchanged (`KD57`). **The widths kept
    carry across the pass, a `COPY` block's apart from a run's**, each
    beside the one it beat, each block entered at its shape's widest under its ceiling and
    probed a step wider and down to the width under it where it holds the
    windows, a smaller one read at it. **The margin and the
    window are read off an instrument**, each window's rate at a fixed
    width warm and cold on each device, never picked. Held by tests over a source of injected read delays, a
    device-bound one settling at one and a CPU-bound one widening, and the
    parallel map still held to the serial one; the instrument and the
    reading setting both constants are this slice's, and 20 the figure
    judging them. **The instrument is the shipped build's probe reporting
    what it measured**, a `debug` event a window, which the harness reads;
    at a stated `--jobs` the probe measures and never steers, so each fixed
    width's dispersion is read as the margin must beat it. **A parse says
    what the probe chose**: the ceiling on its `scan arrangement` line, the
    widths settled in its closing status, and the manual's and `--jobs`
    help's account of an unstated `--jobs` over a plain file. **It narrows `KD9` rather than striking
    it**: the default's part closes, and a run costing more a byte to parse
    than the NVMe delivers at the count an allocation affords stays,
    unowned, with what would promote it named
    ([2026-11-29](../status/history/2026-11-29.md), "Decisions reviewed:
    `8.15`'s grilling").
16. **The four-worker ceiling attributed**, admitted after the spec and
    taken after 7, before 17: an `introspect` count of each reader's waits
    for a chunk-pool slot (`KD202`) over the `INSERT` shape read in pieces at
    four workers and above, held against 7's warm column's stop at four, and
    over the plain provider and `COPY` `parse` legs at four and eight, what
    it finds there filed off this phase; the round stops on the count, a
    chunk pool seating what its arrangement bills being the maintainer's
    call and, if taken, a slice before 17
    ([2026-11-28](../status/history/2026-11-28.md), "Decisions reviewed: a
    run's pieces on every device").
17. **A run's pieces read cold on the SATA SSD and the HDD**, admitted after
    the spec and taken after 18, before 15: the regime test, read at 7's own
    serial row, admits a SATA leg, and a default that splits a run reaches
    the HDD, where seeks between pieces could lose to one reader, so each
    device reads the `INSERT` shape's `parse` cold at the counts the test
    admits, the HDD at one, two and four against a `dd` floor of the same
    file in the same sitting; instrument, then readings, which wait for the
    maintainer's quiet machine as 7's did (same entry). The same sitting
    re-takes 7's warm `INSERT` column past four on 18's pool, so 15 is grilled
    with what seating the readers bought in hand
    ([2026-11-28](../status/history/2026-11-28.md), "Decisions reviewed: the plain chunk pool seats its readers").
18. **A plain chunk pool seating its readers**, admitted after the spec and
    taken after 16, before 17: 16's count puts 7's warm `INSERT` column's flat
    rows past four on the plain source's four chunk slots (`KD202`), a ceiling
    the budget does not set, so the plain source's chunk pool follows the
    readers still reading with `POOL_DEPTH` its floor, as the block pool's
    does, and a parked reader's slot comes off it; the plain source alone, no
    other chunk pool's readers waiting on one. Done when 16's count, re-read
    on this slice's commit, finds no acquisition waiting at eight readers;
    the bill (`KD25`) is left to 15's grilling
    ([2026-11-28](../status/history/2026-11-28.md), "Decisions reviewed: the plain chunk pool seats its readers").
19. **A plain reader billed what it holds**, admitted after the spec and
    taken before 15: the plain source bills `PLAIN_PARTITION_CHUNKS` chunks a
    reader where it holds one (`KD25`), and that charge alone stops 17's warm
    `INSERT` column at eight readers, so 15's default is not fitted to it. Its
    promoting reading, a parallel plain scan on a real device, is 17's.
    **Both halves of `KD25` close**: a reader billed one chunk, the cut sized
    apart from the charge as D8 sizes a boundaried source's, and a cost a
    reader recommended, so `--memory` carves a plain budget as it does a
    compressed one, the lending the `KD25` marker names (D162, D163)
    settled with it. **A replay's carve holds the span its sub-streams pin**:
    the count solved with the span at the read chunk, the budget rising
    toward the stated span at that count within the cap and the margin, D84
    carried into the carve at both front ends, the span an
    `ArrangementRequest` term a `Table` term answers as it answers
    `line_charge`, so `KD32` is struck by it
    ([2026-11-29](../status/history/2026-11-29.md), "Decisions reviewed:
    `8.15`'s grilling", and "Decisions reviewed: `8.19`'s split and the
    plain provider's count"). **A parked sub-stream is credited what it
    frees**: its carved term less what its batch keeps, its views re-owned,
    measured as it parks, so the span it lends is never the values it holds
    (`KD204`, `8.19.2`; [2026-11-29](../status/history/2026-11-29.md),
    "Decisions reviewed: a parked sub-stream's credit").
20. **An unstated `--jobs` read on every device**, admitted after the spec
    and taken after 15: `parallel-scan-throughput` given a row stating no
    `--jobs` in every `parse` column, warm and cold on the NVMe, the SATA SSD
    and the HDD, `INSERT` and `COPY`, each cell held to its column's best
    stated row, the HDD's included, one way — no slower than its range, a
    cell faster than it saying so as no verdict against the default — the
    reading `KD9`'s narrowing is read off; the NVMe's cold `INSERT` column
    read at every count, the regime test admitting each off the warm column,
    so its best stated row is a width the probe can reach. It waits for the
    maintainer's quiet machine as 17's did
    ([2026-11-29](../status/history/2026-11-29.md), "Decisions reviewed:
    `8.15`'s grilling"; [2026-12-01](../status/history/2026-12-01.md),
    "Decisions reviewed: how an unstated cell is held to its column").
21. **A bit-string constant assigned as the server assigns it**, admitted
    after the spec and taken after 8.15, before 8.15.1, a panic on a run the
    scanner reads and code alone: each run column given a class for a
    bit-string constant beside its bare number's, classed in `pgdt-codec`
    beside `bare_number.rs` and read by the transcoder, so an `X''` or `B''`
    string in a column no assignment cast from `bit` reaches, or holding a
    digit but `0` or `1`, is a refused field (`KD205`), `KD192` and `KD185`
    widened to name it; and the premise
    `OFFSET_CUT_BYTES` stands on held by a test, every form a written row
    grows by written into each offset-bounded type — `bytea`, an array, an
    enum, a composite or range — refused or decoding to no more than its
    tuple ([2026-11-30](../status/history/2026-11-30.md), "Decisions
    reviewed: the 2026-11-29 repoint findings").
22. **`information_schema`'s domains read as their base types**, admitted
    after the spec and taken after 8.21, before 8.15.1, a refusal of
    `pg_dump`'s own output and code alone: the five resolved wherever a
    declared type is (`pgdt-codec`'s `declared.rs`), their collation with
    them, so a column of one types as its base and classes a bare number and
    a bit-string constant as its base does; an invariant filed for their
    definitions, alike from 13 through 19, and `pg_dump`'s skipping the
    schema; `KD206` rewritten to an extension's undeclared domain
    ([2026-11-30](../status/history/2026-11-30.md), "Decisions reviewed: a
    bit string where the casts are unread; `8.22` admitted").
23. **A probed pass no slower than the serial one**, admitted after the spec
    and taken after 20, before the wrap: a parse stating no `--jobs` reads a
    warm `COPY` block slower than `--jobs 1`, the default this phase
    replaced, on every byte, its probe reading one through the dispatch and
    two's first span reading slower than one's (`KD207`). Width one is read
    as the serial scanner reads it, so a pass settled at one is no slower
    than a serial one; what slows two's first span warm is attributed by an
    introspective reading across the width change, the first windows after
    it read first, which the climb counts as steady, and what it finds is
    fixed; the unstated row is re-taken, and no cell settling at one reads
    slower than its column's serial row's range. The climb's rungs and a
    step gaining under the margin, the ceiling's included, are the margin's
    price, not this slice's (D202)
    ([2026-12-01](../status/history/2026-12-01.md), "Decisions reviewed: the
    default's shortfall and the probe's margin").
