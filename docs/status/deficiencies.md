# Known deficiencies

The deficiency register, beside [`STATUS.md`](STATUS.md) and read with it.
Every known deficiency carries a stable `KD<k>`, allocated on discovery and
never reused, and **one line here**: what it costs, its stance, and the `.rs`
file carrying its `deficiency: KD<k>` marker. **The comment at that marker is
the detail** — it sits on the mechanism, so the session editing the mechanism
reads it without being sent anywhere. This is an index, not the document.

Three stances, because these are not one kind of thing and the difference
decides whether anyone should act. **(a)** a consequence of a deliberate
tradeoff, never to be worked. **(b)** a defect with a known fix and a named
destination. **(c)** a defect with a known fix and no owner — a legitimate
resting state, said in those words, naming whatever would promote it. A
limitation whose remedy the user already has today is not here at all: it is a
property of how the system works, and it lives beside its mechanism with no
identifier. Nor is a defect in the code's layout that costs only the next
person reading it: that is an `S<k>` in [`seam-findings.md`](seam-findings.md).

A coverage statement is not a deficiency:
[`../design/pg-dump-compatibility.md`](../design/pg-dump-compatibility.md)'s
`Unsupported` and `Untested` rows are scope and evidence, and earn a `KD<k>`
only by naming one.

An entry is struck by the change that closes its last part, not at a phase
boundary, and a part closing into a *property* migrates beside its mechanism
rather than being deleted. <!-- deficiency-watermark: KD259 -->
**Every number up to that watermark is allocated, and none is reused** — a
number the index below does not carry is a struck entry, not a typo. That
watermark is what keeps a `KD<k>` in an old commit message resolvable, and the
marker beside it is what a citation resolves against; the names of the struck
entries went at the keystone, `git log` being what answers *when*.

Where a `(b)` entry's owning phase has been sliced, the entry names the slice
and the slice names the entry, so landing one re-reads the other and a re-slice
is obliged to re-target. The two directions are asymmetric: a checklist line is
a **record**, so its `KD<k>` is a citation that may name a struck entry and may
not name a number nobody allocated; an entry is **present tense**, so it may
name only live slices, and naming a ticked one is an error — closing a part
rewrites the entry in the change that ticks the box. A `(b)` stance also needs
its destination to exist: an entry owned by a phase the roadmap's index calls
`Complete` or `Struck`, or does not list, drops to `(c) unowned` unless a phase
actually absorbs it.

`cd scripts && uv run deficiencies.py` reconciles this index against the code
markers — one apiece, in the file the entry names, and none anywhere under
`docs/` — against [`STATUS.md`](STATUS.md)'s slice checklist and against the
roadmap's phase index, and fails on any of them. An entry owned by a phase
with no checklist yet names no slice and is not asked to. That last read is
pinned at both ends: a phase carrying a checklist is `Current` in the index and
a `Current` phase carries one, so a wrap that dropped the checklist and left
the state, or a slicing that wrote the checklist and left it, fails here rather
than reading as a phase nobody has sliced.

- **KD1** — a `--disable-triggers` dump loses TOC attribution on every data
  span, `COPY` and `INSERT` alike (I31), costing the coverage diagnostic and
  `Span::toc`, and under `--inserts` a table holding no rows its run of no
  rows, so it is unlisted. **(c) unowned**; promoted by a dump in hand whose
  data spans need attribution. Detail: `crates/pgdt-dump/src/map/tests.rs`.

- **KD2** — an array nested inside a composite is decided optimistically, so a
  multi-dimensional or `[lb:ub]=`-decorated value there is a hard
  `Error::FieldDecode`. **(c) unowned**; promoted by a schema that holds one,
  the per-path census being deferred on frequency. Detail:
  `crates/pgdt-codec/src/resolve.rs`.

- **KD3** — two array shapes come back as text with no way to ask for more,
  `NestedArrayElement` and `VaryingArrayShape`, though both are fully
  understood. **(c) unowned**; promoted by a caller whose arrays are matrices
  or scientific data, for whom a string is the wrong answer. Detail:
  `crates/pgdt-codec/src/pgtype.rs`.

- **KD6** — a conflicting table past a query's stopping point is never seen, so
  `Error::AmbiguousTable` is not raised for it and the query returns the
  candidate it found, nor a dump without `\connect` past it, which a mapping
  pass refuses (D328). The DataFusion provider never shows it, reading only a
  complete map. **(c) unowned**; promoted by a concatenated or
  `pg_dumpall`-style file reaching a user through a cold query. Detail:
  `crates/pgdt-query/src/options.rs`.

- **KD48** — a file's `SET search_path` is not read, so an unqualified name
  resolves as under the default path: a collation a declared one could shadow
  gets the weaker verdict, an unqualified user type resolves `Unknown`, and a
  built-in's name keeps the built-in (D37) — shadowing either takes a path
  naming `pg_catalog` after the declaring schema, which only a hand-written
  file sets (I8). **(c) unowned**; promoted by such a
  file in hand, the fix being to model the path. Detail:
  `crates/pgdt-codec/src/compare.rs`.

- **KD7** — a column whose collation the dump *states*, by its clause or as its
  database's, and this build does not implement is compared bytewise, so the
  row set is not the server's: under `<`/`>` unless it is bytewise in fact, and
  under `=`/`!=` where it is non-deterministic, declared so or undefined (I42);
  the fix is a comparison per named collation, up to a provider version. **(c)
  unowned**; promoted by [`../design/roadmap.md`](../design/roadmap.md)'s Future
  item "collation-aware comparison", intent without a phase. Detail:
  `crates/pgdt-codec/src/compare.rs`.

- **KD9** — an `INSERT` run costs a mapping pass an order of magnitude more
  a byte than a `COPY` scan warm, and more than the NVMe delivers cold at
  every count this machine's arrangement affords, the width a plain file's
  unstated `--jobs` settles at included (D2, D201;
  `parallel-scan-throughput`). **(c) unowned**; promoted by a profile of a
  run's statement scan naming a cut worth taking, or a user's `--inserts`
  dump read off a device the parse falls short of.
  Detail: `crates/pgdt-dump/src/scan/run.rs`.

- **KD10** — a column whose declared type this build models no comparison for
  answers `=`/`!=` bytewise, which is not the server's answer for the geometric
  types (`box_eq` compares areas), so the row set is wrong; ordering is refused
  outright, and the announcement misses a type reached through a container
  (`box[]`). **(c) unowned**; promoted by a dump whose queried columns are
  geometric or hold a `money`-shaped extension type. Detail:
  `crates/pgdt-codec/src/compare.rs`.

- **KD13** — `money` is below the ADBC floor: the driver answers `int64` and we
  answer `Utf8View`, because `cash_out` renders through the monetary locale and
  `pg_dump` sets `lc_monetary` nowhere, so the file cannot say which locale
  wrote a value. **(a) deliberate tradeoff** — closing it means guessing a
  locale or asking for one, which the bar refuses for every other type. Detail:
  `crates/pgdt-codec/src/pgtype.rs`.

- **KD57** — a plan's stream in file order holds one batch a partition, so
  past its first round only the earliest live partition reads and `pgdt
  query`'s `--jobs` buys it no throughput, the later partitions' first-round
  work spent as CPU with no return. **(c) unowned**; promoted by a phase taking
  up `pgdt query`'s throughput, which weighs `parallel-scan-throughput`'s
  cold-NVMe column; the fix a choice between interleaving each partition's
  runs, a reorder buffer under the budget, and unordered output.
  Detail: `crates/pgdt-query/src/stream/merge.rs`.

- **KD21** — the parcel pool's slot ceiling follows the worker count a run
  *registers* rather than the one delivered, so a `--jobs` well above what the
  read-buffer budget affords holds more than that budget — 1,280 MiB against
  1,024 at `--jobs 24` and a 1 GiB budget on a 128 MiB-block file.
  **(c) unowned**; promoted by a phase reworking the parcel pool's sizing rule.
  Detail: `crates/pgdt-io/src/source/compressed/parcels.rs`.

- **KD22** — the leader cuts a window of up to `workers` partitions from a
  `COPY` block's start and drains every piece before merging, so a dump of
  blocks much smaller than that window is read and parsed two orders of
  magnitude over, worse at every worker added and reached with no flag typed.
  **(c) unowned**; promoted by a phase taking up leader scheduling. Detail:
  `crates/pgdt-mapping/src/interior.rs`.

- **KD23** — a `pgdt query` sub-stream can pin several decoded parcels where the
  budget bills one: a query's piece is wider than one parcel, across pallets or
  inside a pallet of several, and a held batch's `max_source_span` reaches up to
  four of koji's 24 MiB parcels. **(c) unowned**; promoted by a phase that takes
  up query-path memory. Charging the span closes it, reversing D46; cutting
  through the leader's window closes only the part across pallets. Detail:
  `crates/pgdt-query/src/stream/replay/partition.rs`.

- **KD24** — the chunk pool's free list is billed nowhere, so a compressed
  source's charge is short by `⌊budget/chunk⌋.clamp(1, POOL_DEPTH)` chunks — 4
  MiB at the shipped chunk, 64 MiB against 16 billed at `--chunk-size 16m`,
  flat in the count and never above the stated budget unless one chunk is. **(c) unowned**;
  promoted by a caller announcing a large chunk, or by a phase reworking
  `WorkerMemory`, which has no count-independent term to bill it with. Detail:
  `crates/pgdt-io/src/source/compressed/charge.rs`.

- **KD26** — no charge bills a compressed source's index (`.xz`'s seek table, a
  gzip, lz4 or zstd index; an archive has one per indexed entry), nor
  the parcel table read off it: with a directory's `toc.dat`, held decoded, the
  unbilled terms that grow with the file, 3.33 MiB on koji's download against
  4.11 KiB on the fixtures the bound was read off. **(c) unowned**; promoted by
  a source whose index is not small beside `MEMORY_UNPOOLED_BOUND`, or by a phase
  reworking `WorkerMemory`, which has no per-source term to bill it with.
  Detail: `crates/pgdt-io/src/source/compressed/file.rs`.

- **KD14** — peak resident set is flat in dump bytes but grows several
  kilobytes per table, about a fifth of it live structure the preamble alone
  pays (`measurements.md`, `peak-rss` and `rss-attribution`).
  **(c) unowned**; promoted by a dump with tens of thousands of tables, nothing
  in hand being one. Detail: `crates/pgdt-model/src/persisted/catalog.rs`.

- **KD33** — statistics stop where the account fills: nothing releases
  `Term::Retained` while the pass gathers forward, so a dump long enough fills
  its allowance partway through and every block after it declines, leaving statistics a prefix of the
  file and a query pruning nothing over the tail. How much is covered depends on
  the allowance the box resolved, which a user cannot predict. **(b) owned by
  P23**, whose remedy is a granularity derived from the dump's length. Detail:
  `crates/pgdt-mapping/src/statistics/gather/gatherer.rs`.

- **KD35** — a budget too small for a decoded parcel is read serially: the
  piecewise arm advises one partition on both providers, where a decoder retains
  far less than the parcel it decodes and several would fit. What pins the count
  at one is one forward-only live pallet on each arm, the fetched arm's
  statelessness spent to stop it re-decoding a block a scan sits inside.
  **(c) unowned**; promoted by a phase taking up compressed scan
  throughput, which is also what takes the figure. Detail: `crates/pgdt-io/src/source/compressed/charge.rs`.

- **KD36** — a fetched `.xz` file with no cached seek table is walked one
  request at a time, so a cold remote open costs four round trips per stream
  holding a block — a footer, an index, a header and a padding probe — before a row is
  read. The remedy is a straddling window, below which one fetch a stream is a
  floor rather than a remaining cost. Its warning says to keep the cache the run
  writes, to an `info` that writes none too. **(c) unowned**; promoted by a phase that
  tunes the network, which is where the deferred fetch policy belongs.
  Detail: `crates/pgdt-io/src/source/compressed/xz.rs`.

- **KD38** — a pgdump scan planned while others hold the session budget gets
  what they left, so a join's second-planned table can run on nothing while
  the first holds the whole allowance: planning order, which the user does not
  choose, decides a scan's speed, and whether a long line it would read alone
  is refused. **(c) unowned**; promoted by a measured join
  of two pgdump tables slowed by it. Detail: `crates/datafusion-pgdump/src/budget.rs`.

- **KD53** — a dynamic filter's cut at the first poll is not made where it
  would put two blocks in one sub-stream that nothing proves in a declared
  order, so a selective join into a table of several blocks declared sorted
  is read balanced over what its static filter keeps rather than over what
  the join's filter does. **(c) unowned**; promoted by such a table's probe
  side seen unbalanced, the fix being a cut that breaks at every boundary
  nothing proves. Detail: `crates/pgdt-query/src/stream/partitions.rs`.

- **KD54** — a query's replay keeps every chunk a batch's views point into
  until the batch flushes or its reader parks, and the read pool keeps
  `POOL_DEPTH` of them, or a plain source one a sub-stream past that, so a
  batch spanning more chunks drops the rest and the
  reads after it zero fresh buffers — a third of the costing row's off-leg user cycles, under mimalloc.
  **(c) unowned**; promoted by a figure pricing the zeroing or a phase taking
  up query-path memory. Detail: `crates/pgdt-io/src/source/pool.rs`.

- **KD55** — a membership over a text-compared column probes std's
  SipHash-keyed set with the field's text, among the costliest terms of the
  costing row's evaluation, where a fast hasher seeded once a process would
  keep a flooded list's defence at a fraction of the cost. **(c) unowned**;
  promoted by row evaluation going on by default, or a figure pricing
  `pgdt --where`'s `in (…)`. Detail: `crates/pgdt-query/src/predicate/resolve.rs`.

- **KD56** — an ungrouped aggregate's dynamic filter drops a column's bounds
  in DataFusion 55.1 while a batch of it holds no value, so a scan pruning
  under it answers a `MIN`, or another column's `MIN` and `MAX`, wrongly under
  default settings. **(c) unowned**; promoted by a DataFusion release carrying
  the fix, a readied session meanwhile defaulting the filter off
  ([`upstream.md`](upstream.md), "UF1"). Detail:
  `crates/datafusion-pgdump/src/filter/dynamic.rs`.

- **KD34** — `MEMORY_RESERVE` does not cover what a run holds above its
  charge and its statistics account on a compressed `query`, every
  `wide-xz24` `query` leg from 1 GiB up killed — glibc's readings, as is the
  reserve's choice, and neither yet read under mimalloc, the shipped
  build's. **(b) owned by P23**, which re-takes them, sets both
  constants and runs the blind gate. Detail: `crates/pgdt-io/src/memory.rs`.

- **KD51** — a remote `.xz` with no cached seek table, from a server stating
  no usable validator, is walked before its run is refused as one nothing can
  check, and a zstd file with no complete index has its seek table fetched. **(c) unowned**; promoted by a user who meets it on a dump of many
  streams. Detail: `crates/pgdt-io/src/source/remote.rs`.

- **KD82** — `=`, `!=` and `IN` on a canonicalized kind compare a field's
  spelling, so a hand-written field its decoder reads in a spelling `*_out`
  never writes — `1.005` in a `numeric(10,2)`, a braced `uuid` — is missed
  where a typed read and an ordering operator take its value. **(c)
  unowned**; promoted by a user meeting it. Detail:
  `crates/pgdt-codec/src/key/equality.rs`.

- **KD84** — an `oid` written with a leading zero, which no `pg_dump` writes,
  is read in decimal as v15 and earlier read it, where v16 and later read it
  in octal, `010` as 8, and refuse `08`. **(b) owned by P46**, which reads
  every spelling two majors read differently by one rule. Detail:
  `crates/pgdt-codec/src/value/int.rs`.

- **KD85** — a `macaddr` field in which a layout `macaddr_in`'s `sscanf`
  tries meets an octet opening with a sign or `0x`, read by glibc's rules,
  is never refused, though the server refuses some (`08:00:2b:01:02:-1`, a
  malformed dash-separated address), so a parse keying it goes on past one. **(c) unowned**; promoted by a hand-written dump holding one.
  Detail: `crates/pgdt-codec/src/value/network.rs`.

- **KD86** — on an enum whose labels the preamble did not read exactly, a
  filter literal naming a label they lack is refused, and so is such a field
  under an ordering filter or one comparing an array or composite holding it,
  though the server may hold the label. **(c)
  unowned**; promoted by a hand-written dump renaming or adding a label in a
  statement this build does not read. Detail:
  `crates/pgdt-codec/src/key/equality.rs`.

- **KD87** — an enum's labels changed by code this build does not read as an
  `ALTER TYPE` — a `DO` block, a function a statement calls, a write to
  `pg_enum`, a psql include — stay marked exact, so a parse fails on a field
  naming a label so added, which a restore reads. **(c) unowned**; promoted
  by a hand-written dump doing so. Detail: `crates/pgdt-dump/src/ddl/metadata.rs`.

- **KD88** — a query's typed read of an enum column emits a label the type
  does not declare, which `enum_in` refuses, so such a field no default
  parse keyed — its column at the metadata level, its block declined — is
  refused only by a query ordering on the column or comparing an array,
  composite, range or multirange holding it. **(c) unowned**; a strict
  parse refuses it, so promoted by a query wanted to refuse it without one.
  Detail: `crates/pgdt-query/src/batch/builder.rs`.

- **KD96** — a `varchar(n)` or `char(n)` field is read as written, not as
  PostgreSQL stores it (I75): one longer than `n` only by trailing blanks
  keeps them, and a `char(n)` one shorter than `n` is not padded, neither of
  which `pg_dump` writes, so a typed read emits a value the server does not
  hold; only the `varchar(n)` half changes an answer, its `<` and `=`, the
  latter needing `KD82` closed too. **(c) unowned**; promoted by a
  hand-written dump holding one. Detail:
  `crates/pgdt-codec/src/value/text.rs`.

- **KD99** — a `time(p)`, `timetz(p)`, `timestamp(p)`, `timestamptz(p)` or
  qualified `interval` field is read as written, not rounded or truncated by
  its typmod as PostgreSQL stores it, which no `pg_dump` writes, so a typed
  read emits, keys and compares a value the server does not hold. **(c)
  unowned**; promoted by a hand-written dump holding one. Detail:
  `crates/pgdt-codec/src/value/datetime.rs`.

- **KD101** — a `COPY` block whose first row holds a raw CR before its
  line's end, its rows ending in a bare CR, is read as LF-split lines and
  checked for nothing, where a restore splits it at each CR, ends it at `\.`
  CR and discards what psql sends after that (I91): that block's rows are
  wrong, and a field among them may be refused where PostgreSQL reads it; no
  `pg_dump` writes one. **(c) unowned**; promoted by a hand-written dump
  holding one. Detail: `crates/pgdt-dump/src/scan.rs`.

- **KD102** — a partition declared `CREATE TABLE … PARTITION OF`, which no
  `pg_dump` writes (I86), takes its columns, `NOT NULL`s and `CHECK`s from its
  parent, and no lookup reaches them: each of its columns is declared
  nowhere, so read as text and checked for nothing, and a parent's `CHECK` is
  not named for it. **(c) unowned**; promoted by a hand-written dump holding
  one. Detail: `crates/pgdt-dump/src/ddl/table.rs`.

- **KD103** — a carriage return inside a line outside a quoted region ends a
  `--` comment and is the newline a literal's continuation needs, as psql's
  lexer reads it, where the lexer takes only the line's end, so a statement
  after a CR on a comment's line is read as that comment; no `pg_dump` writes
  one (I90). **(c) unowned**; promoted by a hand-written dump holding one.
  Detail: `crates/pgdt-dump/src/lex.rs`.

- **KD104** — a backslash before a raw LF or tab in a `COPY` row makes that
  byte data, as a restore reads it (I91), where the scanner ends the row at
  the LF and `split_fields` splits at the tab; no `pg_dump` writes either
  (I15). **(c) unowned**; promoted by a hand-written dump holding one.
  Detail: `crates/pgdt-dump/src/scan.rs`.

- **KD106** — a comment block a dollar-quoted line follows is dropped
  rather than closed: its bytes extend the span before it, or lie in none
  where it opened the map, and its TOC header reaches no span; `pg_dump`
  writes no such line. **(c) unowned**; promoted by a hand-written dump
  holding one. Detail: `crates/pgdt-dump/src/map.rs`.

- **KD107** — a block's recorded first refused field, under
  `--postgres-invalid-values ignore`, can be a later one than a restore fails
  at, where a read in pieces declined before it, its declining piece recording
  nothing past the decline, so a refusing parse over the cache names that
  later line. **(c) unowned**; promoted by a refusing parse naming the wrong
  line. Detail: `crates/pgdt-model/src/statistics.rs`.

- **KD108** — under `--postgres-invalid-values ignore`, a float past its
  type's range spelled with blanks around it or in hexadecimal is not read
  as the parse rounds it, as a decimal one is, but fails a query decoding
  it; `float_out` writes neither spelling. **(c) unowned**; promoted by a
  hand-written dump holding one. Detail:
  `crates/pgdt-codec/src/value/float.rs`.

- **KD109** — no tool records the shipped allocator's heap by call stack:
  mimalloc is linked without `override`, so heaptrack and valgrind, which hook
  `malloc`, see only C's allocations on the default build; Rust's are recorded
  only on a `system` build, which asks for the same bytes from the same code,
  and the `introspect` build's block tracker names only blocks past a size it
  is told, at a held line's moments. **(c) unowned**; the remedy is a
  `MI_TRACK_VALGRIND` build of mimalloc run under valgrind, promoted by a
  question about the shipped heap neither answers. Detail: `crates/pgdt/src/alloc.rs`.

- **KD111** — at 128 MiB blocks and five parcel-path readers, the program
  holds one parcel slot more than `WorkerMemory`'s charge bills in two reps of
  three, on every allocator — half of `MEMORY_UNPOOLED_BOUND`; at four readers,
  and at every count on 24 MiB blocks, it holds none. Unattributed. **(b) owned
  by P23**, which re-takes it and bills what stays.
  Detail: `crates/pgdt-io/src/parallelism.rs`.

- **KD112** — the provider splits a plain scan by `target_partitions` on any
  device, the core count where nothing states one, so on the HDD it reads
  slower than two or four sub-streams, which read the device's floor as one
  does (`parallel-scan-throughput`). **(a) deliberate tradeoff** — the count
  is the session's as stated, which DataFusion cannot tell from its default
  (D203). Detail: `crates/datafusion-pgdump/src/table.rs`.

- **KD133** — two concatenated dumps of one database name resolve every block
  against the first's DDL, so a column the second retyped is typed as the
  first declared it and a table only the second declares is `NotDeclared`,
  with no error. **(c) unowned**; promoted by a same-name concatenation
  reaching a user. Detail: `crates/pgdt-model/src/catalog.rs`.

- **KD136** — a `parse` over a fetched compressed file reads each run of DDL
  back after its scan through the indexed source, which fetches the pallet
  holding the run whole, so the object is downloaded again where it is under
  one pallet no longer retained, and the pallets holding its DDL where it is not. **(c) unowned**;
  promoted by a remote `parse` whose second download a user minds. Detail:
  `crates/pgdt-dump/src/map/tiling.rs`.

- **KD138** — a fetched gzip first pass's download room falls to two pieces
  at each `complete_reads` until the next read, so a task ahead handed out
  under the wider room is refused its pieces and its work is lost.
  **(c) unowned**; promoted by a fetched pass at a stated `--jobs` read short
  of a local one's. Detail:
  `crates/pgdt-io/src/source/compressed/first_pass.rs`.

- **KD139** — a parallel first pass's guesses do not meet where a plain
  member runs past a chunk's end into BGZF members with a block the search
  looks for between, so the frontier decodes the gap, and the chunk past it,
  itself. **(c) unowned**; promoted by a profile showing that decode.
  Detail: `crates/pgdt-gzip-seek/src/speculate.rs`.

- **KD140** — the block search can pass over a true dynamic block whose
  header's checks straddle an unfinished input's end, so a chunk's guess
  begins late or not at all. **(c) unowned**; promoted by a speculation seen
  to miss its chunk's first block. Detail: `crates/pgdt-gzip-seek/src/find.rs`.

- **KD143** — a parallel first pass speculates nearly every chunk and the
  engine decodes each taken one again, so at four workers they are nearly
  always busy and the frontier waits a large share of its time on taken
  decodes (neither share a reading on file: a four-job profile of a level-6
  file takes them), and at the physical core count it is short of its scan's
  floor.
  **(a) deliberate tradeoff** — the second decode is D117's, the engine's
  plaintext alone handed out. Detail: `crates/pgdt-gzip-seek/src/speculate.rs`.

- **KD146** — a sorted column holding a NULL is declared in no order, even
  where every NULL leads or trails its values, so it orders no scan and a
  Parquet export cannot record its order. **(b) owned by P37**. Detail:
  `crates/pgdt-query/src/summary.rs`.

- **KD148** — what mimalloc and glibc keep resident of a buffer a gzip first
  pass's task outgrows as it grows — a speculation's input and sinks, a
  decode's events — is charged by no term of a task's charge, up to as much
  again as those terms. **(c) unowned**; promoted by a reading over a file
  whose speculations fill their sinks. Detail:
  `crates/pgdt-io/src/source/compressed/deflate/first_pass/ahead.rs`.

- **KD152** — a fetched gzip first pass's frontier copies up to a chunk of
  compressed input where its decode is charged an input chunk, so it holds up
  to the difference unbilled. **(c) unowned**; promoted by a reading of a
  fetched first pass's resident. Detail:
  `crates/pgdt-io/src/source/compressed/deflate/first_pass.rs`.

- **KD153** — a gzip parallel first pass's chain, reset, stops counting the
  decodes still running, which keep their plaintext buffers until they land
  while new decodes are lent new ones, so the buffers can outnumber the
  decodes a task's charge names. **(c) unowned**; promoted by `gzip-resident`
  under-billing, or a recording naming the buffers. Detail:
  `crates/pgdt-gzip-seek/src/parallel/chain.rs`.

- **KD154** — a taken chunk's decode records every member inside a BGZF
  member's stated `BSIZE` span, where a chain read counts three events a span,
  so a crafted span of many plain members passes the decode's event bound.
  **(c) unowned**; promoted by such a file met, or a decode's events checked
  against its bound. Detail: `crates/pgdt-gzip-seek/src/chunk.rs`.

- **KD157** — an open gzip, lz4 or zstd first pass's one partition costs one decode and the
  skip scratch, where a pass read behind its frontier holds two, so a budget
  between the two is not said to be below one reader's floor. **(c)
  unowned**; promoted by a reading of a cold `.gz`, `.lz4` or `.zst` query's resident
  under a tight `--memory`. Detail:
  `crates/pgdt-io/src/source/compressed/first_pass.rs`.

- **KD158** — a `--load-via-partition-root` dump's partitions refuse under
  their own names, and every partitioned table below its root refuses read
  with its descendants, the rows being written through the root and routed
  to a partition only by its bounds, which nothing here evaluates; the root
  read with its descendants is whole. **(c) unowned**; promoted by
  [`../design/roadmap.md`](../design/roadmap.md)'s Future item "Rows routed to
  their partitions". Detail: `crates/pgdt-query/src/dump/descendants.rs`.

- **KD159** — a TimescaleDB chunk whose rows are compressed or partially
  compressed refuses under its own name, and every table reading it with its
  descendants refuses, its hypertable among them: the rows a restore holds
  are codec batches nothing here decodes. **(c) unowned**; promoted by
  [`../design/roadmap.md`](../design/roadmap.md)'s Future item "Compressed
  TimescaleDB chunks, decoded from a clean room". Detail:
  `crates/pgdt-query/src/dump/hypertables.rs`.

- **KD160** — a cold query of a TimescaleDB chunk under its own name, in a
  dump holding the catalog without the extension, stops at the chunk's
  block where that block precedes the catalog's, so a compressed chunk reads
  its own block short instead of refusing. **(c) unowned**; promoted by such
  a dump met in use. Detail: `crates/pgdt-query/src/dump/settle.rs`.

- **KD161** — a cold query of a TimescaleDB chunk under its own name maps to
  the file's end, even where the chunk's block follows every catalog block
  its verdict reads. **(c) unowned**; promoted by such a query met in use.
  Detail: `crates/pgdt-query/src/dump/settle.rs`.

- **KD163** — a TimescaleDB dump declaring no chunk though it holds their
  blocks (`--data-only`) reports every chunk absent, reads a hypertable with
  its descendants as its root's rows alone, and names no compressed chunk a
  read by name refuses. **(c) unowned**; promoted by a data-only TimescaleDB
  dump met in use. Detail: `crates/pgdt-model/src/timescaledb/findings.rs`.

- **KD164** — an array `array_in` refuses for its size, in a line under
  I71's bound — its binary form past `MaxAllocSize` (I71's scope limit) — is
  read as a value, a strict parse included, though a restore refuses it.
  **(c) unowned**; promoted by such a field met in use. Detail:
  `crates/pgdt-codec/src/grammar/check.rs`.

- **KD165** — a `--table` name holding a `.` cannot be asked for, `pgdt
  query` splitting it at its first `.`, and quoted, its note says it was
    matched literally. **(c) unowned**; promoted by such a table met in use.
  Detail: `crates/pgdt/src/query.rs`.

- **KD171** — an emitted batch's views pin each whole read chunk or decoded
  block they point into while its consumer holds it, which no carve bills: a
  reader is billed its in-flight span or pallet, so `pgdt query`'s merge (`KD57`)
  or a DataFusion sort or join build holds source buffers beside the budget,
  DataFusion's pool charging them whole where an operator reserves. **(c)
  unowned**; promoted by a phase taking up query-path memory. Detail:
  `crates/pgdt-query/src/batch/chunks.rs`.

- **KD174** — a `pgdt sql` scan exposing fewer partitions than
  `target_partitions` passes its `--memory`: DataFusion's round-robin
  repartition holds a drawn line's decoded copy past the ledger for each output
  partition (UF5), so the process holds up to a long line more per output
  partition than the arrangement carved. **(c) unowned**; promoted by UF5's fix
  landing or a phase taking up `pgdt sql`'s resident. Detail:
  `crates/pgdt-query/src/stream/replay.rs`.

- **KD176** — a query's factor leaves out three keys a term builds whole: a
  membership's lookup over a `jsonb`, multirange or nested column, a range's
  bound over `jsonb` or an array, and a nested term's escaped text leaf, so a
  long field such a term reads is held past its draw. **(c) unowned**;
  promoted by P40, or a dump whose long field such a term reads. Detail:
  `crates/pgdt-query/src/predicate/resolve.rs`.

- **KD177** — a `\.` line ending the file with no LF after it, in a block
  the interior split cuts, is refused as a block with no terminator, where
  the serial scanner names the marker a restore does not find, and `\.` CR
  there is refused in a block of bare-CR rows too, which a restore reads.
  **(c) unowned**; promoted by a dump ending so at `--jobs` above one.
  Detail: `crates/pgdt-mapping/src/interior.rs`.

- **KD178** — a complete map is saved before its watch is finished: from the
  close of a block or run ending the file, by a settled query, an interrupt or
  a due save the end-of-file path's then fails to overwrite, before the text
  of its spans past the preamble is attached, or, text attached, by an
  interrupt in the end-of-file finish's fetch on a fetched first pass; its last
  pallet is compared only by a later run that reads it, and none attaches the
  text. **(c) unowned**; promoted by such a map
  reaching a user. Detail: `crates/pgdt-mapping/src/forward.rs`.

- **KD180** — under `standard_conforming_strings = off` an enum label holding
  a backslash is read with the backslash `pg_dump` doubled, the enum still
  exact, so a field holding the label is refused as undeclared. **(c)
  unowned**; promoted by such a dump. Detail: `crates/pgdt-dump/src/ddl/types.rs`.

- **KD182** — a nested value's text elements go into Arrow's view blocks,
  allocated on its doubling schedule up to 2 MiB with each block's unfilled
  tail kept, where the decode factor counts a text's bytes one for one: a
  `text[]` of elements just over 1 MiB holds about twice its text. **(c)
  unowned**; promoted by a reading of such a column's decode. Detail:
  `crates/pgdt-query/src/batch/builder/factor.rs`.

- **KD184** — a field of a type held as its text that is not a string type —
  `jsonb`, `inet`, `macaddr`, `timetz`, an `xid` or `cid` — is emitted as
  written, not as its `*_out` writes the value the server stores: `' 0x10 '`
  in a `cid` reads where every major stores `16`. No `pg_dump` writes one.
  **(c) unowned**; promoted by a hand-written dump holding one. Detail:
  `crates/pgdt-query/src/batch/builder.rs`.

- **KD185** — a bare number or a bit-string constant in an `INSERT` into a
  column of a built-in type, an enum, a composite or a range that a dump's
  own `CREATE CAST … AS ASSIGNMENT` reaches from `int4`, `int8`, `numeric` or
  `bit` is classed refused, where the restoring server reads it through that
  cast's function. No `pg_dump` writes either there. **(c) unowned**; promoted by a dump
  declaring such a cast. Detail: `crates/pgdt-codec/src/bare_number.rs`.

- **KD186** — an `INSERT` run giving a `GENERATED ALWAYS AS IDENTITY`
  column a value under no `OVERRIDING SYSTEM VALUE` is read, where the
  server refuses the statement. No `pg_dump` writes one. **(c) unowned**;
  promoted by a hand-written run reaching a user. Detail:
  `crates/pgdt-dump/src/insert/columns.rs`.

- **KD187** — a SQL-standard function or procedure body, `BEGIN ATOMIC …
  END`, which `pg_dump` writes a statement a line from v14, ends its
  `CREATE` statement at the body's first `;`, where psql reads on to its
  `END`: the map splits the definition into spans, the body's rest
  `Unparsed`, but a body line opening `INSERT INTO` unindented, which
  opens a run; `pg_dump` indents one. **(c) unowned**; promoted by a
  reader of a function's span or such a hand-written body. Detail:
  `crates/pgdt-dump/src/insert/statement.rs`.

- **KD188** — a statement inserting a table's rows that does not open its
  line `INSERT INTO` as `pg_dump` writes it — `WITH … INSERT`, another
  casing — opens no `INSERT` run and is no run's statement, so a read of
  its table neither holds its rows nor refuses at it. No `pg_dump` writes
  one. **(c) unowned**; promoted by a hand-written dump reaching a user.
  Detail: `crates/pgdt-dump/src/scan/run.rs`.

- **KD189** — merging a read into a block's record frees boxed refusals in
  another statistics scope than boxed them — a gathered read's outside it, an
  unkept run's record's inside one — so an introspecting build bills that free
  to the wrong scope. **(c) unowned**; promoted by an attribution reading
  short by them. Detail: `crates/pgdt-model/src/span.rs`.

- **KD191** — the interior split raises a later error in a piece ahead of an
  earlier row ending a restore refuses in the same piece, where the serial
  pass raises the refusal. **(c) unowned**; promoted by a dump holding both in
  one block at `--jobs` above one. Detail:
  `crates/pgdt-mapping/src/interior.rs`.

- **KD192** — a bare `int8` or `numeric` constant, or a bit-string constant,
  in an `INSERT` into a `"char"` column is refused, where a restore on 13 or
  14 stores its first byte. No `pg_dump` writes one. **(c) unowned**; promoted by a hand-written
  run reaching a user. Detail: `crates/pgdt-codec/src/bare_number.rs`.

- **KD193** — an `INSERT` run a read could contradict is re-read by every
  back-fill whose request tracks its table and re-checked by every strict
  parse, the one mapping it included, nothing in its record saying its rows
  were read; and a back-fill reads it twice. **(c) unowned**; promoted by such runs slowing a parse over a
  complete cache. Detail: `crates/pgdt-mapping/src/backfill.rs`.

- **KD198** — a partitioned table read alone is refused for a statement no
  read takes in an `INSERT` run written through it as a root, though the run
  holds a partition's rows and the table none (I93). **(c) unowned**;
  promoted by a `--load-via-partition-root` `--inserts` dump holding such a
  statement. Detail: `crates/pgdt-query/src/dump/descendants.rs`.

- **KD199** — a statement whose first token is a quoted literal or identifier,
  a dollar-quoted body, a parameter, a lone `-` or `/`, or psql's `\;` or
  `\:`, or which opens with a block comment, is not in flight until code
  follows, so an `INSERT INTO` line after one opens a run where psql sends one
  statement. No `pg_dump` writes one. **(c) unowned**; promoted by a
  hand-written dump reaching a user with one. Detail:
  `crates/pgdt-dump/src/insert/statement.rs`.

- **KD201** — a pass whose recorder reads no row of an `INSERT` run still
  draws for the rows it checks and writes none of: a held tuple's row, a
  line's rows and a row's excess. **(c) unowned**;
  promoted by a metadata-level parse refusing or narrowing for memory on a
  run where these terms alone pass its allowance. Detail:
  `crates/pgdt-dump/src/scan/run.rs`.

- **KD203** — a plain reader parking while no more than `POOL_DEPTH` read
  leaves its chunk on the pool's free list, the depth's floor seating it,
  so the ledger lends the chunk a park credits while it stays resident, up
  to `POOL_DEPTH` chunks a pool, whatever runs read it. **(c) unowned**; promoted by a chunk large beside a
  ledger's room, or a phase reworking the pool's depth. Detail:
  `crates/pgdt-io/src/source/holdings.rs`.

- **KD206** — a column of an extension's domain, which the dump does not
  declare, takes no bare number or bit-string constant an `INSERT` holds,
  refusing its table's read, though `pg_dump` writes its base type's constant
  there, the server reporting a domain as its base type. **(c) unowned**;
  promoted by an extension's domain a user's column holds.
  Detail: `crates/pgdt-codec/src/bare_number.rs`.

- **KD208** — the seek table costs 32 bytes a block and 80 a stream, so a
  large file cut into small blocks holds hundreds of megabytes resident: 383
  MB for 730 GiB in 64 KiB blocks, and the JSON sidecar wider still. **(a)
  deliberate tradeoff** — the table is a plain value with public fields so a
  caller persists it (D220); a cap refuses a valid file and a compact
  encoding gives up the fields. Promoted by a real input in that shape.
  Detail: `crates/pgdt-xz-seek/src/table.rs`.

- **KD209** — a block declaring the format's largest dictionary code decodes
  under `liblzma` and is `UnusableChain` under `xz4rust`, whose ceiling is 3
  GiB against 4 GiB − 1, reachable only under a memory limit of at least 4
  GiB − 1. **(a) deliberate tradeoff** — agreeing means refusing that code
  under `liblzma` too, a valid file refused. Promoted by a real file
  declaring such a dictionary. Detail:
  `crates/pgdt-xz-seek/src/backend/seam.rs`.

- **KD210** — `xz4rust` does not check a BCJ filter's start-offset
  alignment, so a handcrafted block naming a misaligned offset decodes under
  it where `liblzma` and `xz` refuse the chain. **(a) deliberate tradeoff**
  — the check in the arm is a second, weaker copy of a rule this design
  leaves to the backend, and `xz` writes no such file; an `xz4rust` release
  adding it strikes the entry. Promoted by a producer writing such chains.
  Detail: `crates/pgdt-xz-seek/src/backend/seam.rs`.

- **KD211** — an index entry claiming more uncompressed bytes than its block
  holds is `IndexInconsistent` under `liblzma` and `BlockDataError` under
  `xz4rust`; both refuse the block, only the name differs. **(c) unowned**;
  promoted by a caller branching on the two variants. Detail:
  `crates/pgdt-xz-seek/src/decode.rs`.

- **KD212** — an `encode` bug in the block flags or header padding of the
  header the `xz4rust` arm synthesizes is reported as `UnusableChain`,
  blaming the file, since `xz4rust` raises one variant for framing and chain
  alike. **(c) unowned**; promoted by a real `encode` defect reaching a
  caller this way. Detail: `crates/pgdt-xz-seek/src/backend/seam.rs`.

- **KD213** — a range read whose delivery head is block-aligned, into a
  buffer that could take the whole block, pays a copy per delivered byte
  through the slot anyway. **(c) unowned**; promoted by a caller reading
  whole blocks through `read_range`. Detail:
  `crates/pgdt-xz-seek/src/range.rs`.

- **KD214** — the published footprint and a range plan's understate a stream
  whose later block declares a larger dictionary than its first, so a caller
  dividing a budget by it admits too many workers, the memory limit the
  backstop. **(a) deliberate tradeoff** — the exact answer reads a header a
  block, giving up a plan that reads no byte. Promoted by a caller's input
  of that shape (XZ23). Detail: `crates/pgdt-xz-seek/src/layout.rs`.

- **KD215** — a source already holding the compressed bytes is copied
  anyway: a range read's fetch builds a window out of a range it could
  borrow. **(a) deliberate tradeoff** — one fetch policy at every worker
  count (D254), and a plan whose window term would hang on a `lends()`
  meaning resident. Promoted by such a caller for whom the windows are
  memory that matters. Detail: `crates/pgdt-xz-seek/src/task.rs`.

- **KD219** — the walk holds each stream's index records beside the table it
  assembles, so a file of many small blocks peaks at over half again the
  table KD208 prices. **(c) unowned**; promoted by a walk of such a file
  under a memory limit. Detail: `crates/pgdt-xz-seek/src/walk.rs`.

- **KD220** — a serial replay's batch span is the ceiling whatever its
  budget: one reader is always afforded, so a single reader at the ceiling
  passing its budget is never narrowed, against what the span's derivation
  states. A scan planned once others drew its session's allowance (`KD38`) is
  such a replay, so a query of many tables holds a batch each past it.
  **(b) owned by `M428`**. Detail: `crates/pgdt-io/src/parallelism.rs`.

- **KD221** — a range read's pool can hang where it should end: one whose
  decoders all failed to start joins a fetcher blocked on the full work
  queue, and one panicked decoder leaves the delivery head waiting on
  survivors parked for a slot it took with it. **(c) unowned**; promoted by
  a thread-spawn failure or a decoder panic met in use. Detail:
  `crates/pgdt-xz-seek/src/pool.rs`.

- **KD223** — a dump from a server or by a `pg_dump` newer than the newest
  supported major is read knowing nothing of that major, so a spelling it
  reads otherwise is read, or refused, as the supported majors read it, and no
  invariant has been walked at it. **(b) owned by P49**. Detail:
  `crates/pgdt-query/src/options.rs`.

- **KD224** — a read is over a set of majors, every supported one or those
  from a floor (D186), where a dump is to be read as one major: its server's,
  the newest supported where that is unknown or newer, or one the reader
  names (D282). A spelling the set reads otherwise than the dump's own major
  is misread, refused, or read where that major refuses it. **(b) owned by
  P46**. Detail: `crates/pgdt-query/src/options.rs`.

- **KD229** — a saved zstd index whose last window's entropy will not load,
  its CRC-32 intact, is answered by `open` as an error, not as a cache that
  does not describe the file. **(c) unowned**; promoted by such a cache met
  in use.
  Detail: `crates/pgdt-io/src/source/compressed/zstd.rs`.

- **KD230** — after a local first pass hands over, its next `complete_reads`
  starts a kept thread, which idles until the pass drops. **(c) unowned**;
  promoted by a blocking pool short of threads after a first pass's end.
  Detail: `crates/pgdt-io/src/source/compressed/first_pass.rs`.

- **KD232** — a zstd frame matching past its declared window but inside
  libzstd's buffer decodes whole, yet a checkpoint placed after the match is
  refused at its resume, its repeat offset past the window. **(c) unowned**;
  promoted by such a frame from a real writer. Detail:
  `crates/pgdt-zstd-seek/src/dictionary.rs`.

- **KD233** — a zstd first pass admitting a later, wider frame holds its
  decodes to a ceiling counting one decode's growth, while a decode behind
  the frontier, charged at the first frame's window, holds the wider one's
  too, unbilled.
  **(c) unowned**; promoted by a concatenated zstd file whose later frames
  declare wider windows than its first, met in use. Detail:
  `crates/pgdt-io/src/source/compressed/zstd/first_pass/codec.rs`.

- **KD234** — seekable zstd files concatenated end in a table whose frames end
  elsewhere than it begins, so the file is read by a serial first pass where
  a walk back through each table to the one before would index it at open,
  as a multistream `.xz` is by its footers. **(c) unowned**; promoted by a
  producer concatenating seekable files. Detail:
  `crates/pgdt-io/src/source/compressed/zstd/seekable.rs`.

- **KD235** — a zstd or lz4 first pass bills every worker a stated `--jobs`
  names a whole pass, two decodes and its scratch, where one serial pass runs,
  so each worker past the first is an over-bill and a `long` frame's pass
  admits fewer readers than an allowance affords. **(c) unowned**; promoted
  by a phase reworking how a serial pass is charged. Detail:
  `crates/pgdt-io/src/source/compressed/first_pass.rs`.

- **KD236** — a `pgdt-xz-seek` `BlockRead` that fails as its block ends — a
  size the index contradicts, a tail read's I/O error, a check that does not
  match — reads as finished after: the next `read` answers zero and `complete`
  succeeds, so a caller reading on past the error takes unverified bytes as
  checked. `pgdt` drops a handle that fails. **(c) unowned**; promoted by a
  caller reading on past an error.
  Detail: `crates/pgdt-xz-seek/src/decode.rs`.

- **KD237** — dropping a `pgdt-xz-seek` range read waits out the block each
  worker is in, its whole decode being one decoder call and the cancel flag
  polled only between calls. **(c) unowned**; promoted by a caller whose drop
  must return sooner than a block. Detail: `crates/pgdt-xz-seek/src/pool.rs`.

- **KD238** — text on `C` in a dump that does not state its database's
  encoding is said to agree, though one taken with `-E UTF8` from a database
  whose encoding orders otherwise (I43) answers another row set under `<`/`>`,
  and under `=` one from `EUC_TW` or `EUC_JP`, stated or not. **(a) deliberate
  tradeoff** — warning there would leave no `C` column of an ordinary plain
  dump exact, nor with bounds. Detail: `crates/pgdt-codec/src/compare.rs`.

- **KD240** — `pgdt sql` over an archive a cold `query` alone has read prints an
  `error:` line for each table still unread, nearly every one, before its
  prompt. **(c) unowned**; promoted by a user's report, or by a pass shaping
  what a registration finds. Detail: `crates/datafusion-pgdump/src/catalog.rs`.

- **KD241** — A directory archive somebody packed, `tar czf mydb.tar.gz
  mydb.dir/`, is not read: `pg_restore` reads none either, its files lying under
  the directory's name in whatever order the filesystem listed them, `toc.dat`
  perhaps last. Extracted, it is a directory archive. **(c) unowned**; promoted
  by a user who wants one read. Detail: `crates/pgdt-dump/src/archive/tar.rs`.

- **KD242** — no checkpoint is placed inside an `.xz` block, so a backward read
  in a file of one block too large to hold decodes it from byte 0 each time,
  where a gzip, zstd or lz4 file resumes at its last one. **(c) unowned**;
  promoted by a user of a dump too large to recompress, past a terabyte say, who
  would take a cache of that size for it. Detail:
  `crates/pgdt-io/src/source/compressed/xz.rs`.

- **KD243** — a directory's file under `.gz` that `gzread` reads and pgdt does not
  is refused as damaged: one with bytes after its gzip stream, which `gzread`
  ignores, or one that is no gzip at all, which it reads as it is. `pg_dump`
  writes neither. **(c) unowned**; promoted by a user with such a directory.
  Detail: `crates/pgdt-io/src/source/compressed/deflate/stream.rs`.

- **KD246** — a `parse` meeting an entry of a custom archive whose chunk
  lengths are damaged takes the file to end there, and a table after it that
  an earlier `query` read is then refused as cut short, though it reads.
  **(c) unowned**; promoted by a damaged archive in hand. Detail:
  `crates/pgdt-dump/src/block_source.rs`.

- **KD247** — a dump behind HTTP basic authentication cannot be read: a URL
  carrying a username or password is refused, and there is no other way to
  state them. Accepted, they are sent to the server and kept out of the origin
  a cache records and compares and of every message, as a query is. **(c)
  unowned**; promoted by a dump behind such a server. Detail:
  `crates/pgdt-io/src/source/origin.rs`.

- **KD248** — on an SMB share not mounted `nobrl`, where a lock keeps every
  other open file from reading (RT37), a cache one run is writing is refused
  with a permission error by every command reading it, where elsewhere `info`
  and `query` read it: by the kernel's source, unobserved. **(c) unowned**;
  promoted by a user keeping caches on such a share.
  Detail: `crates/pgdt-dump/src/cache/writer.rs`.

- **KD249** — a kill in the instant a run begins over, or removes, a cache no
  save had finished into leaves the cache's file without its journal, which the
  next command refuses, naming the file to remove, where it was read as no
  cache. Nothing scanned is lost. **(c) unowned**; promoted by the next change
  to either step. Detail: `crates/pgdt-dump/src/cache/file/write.rs`.

- **KD252** — a `COPY` block or `INSERT` run split among readers over a
  compressed file leaves all but one idle at each window's end, the last piece
  decoding the next window's first parcel alone to finish its last line: where a
  piece is one parcel and decoding is most of the work, two readers are hardly
  faster than one and more gain about half their count. **(b) owned by P51.**
  Detail: `crates/pgdt-mapping/src/interior.rs`.

- **KD253** — a plain file holding a `pg_dump` invocation with no `\connect`
  beside another is refused by the mapping pass, not read, but for one after
  the first holding no data, whose schema is left unread, or folded into the
  first's where that holds none either. **(c) unowned**; promoted by a user with
  such a file. Detail:
  `crates/pgdt-dump/src/ddl/metadata.rs`.

- **KD254** — a fetched read cancelled while its parcel's decode runs leaves
  that decode in hand until it ends, so its reader reading again meanwhile holds
  two, past what it is charged, and another reader's standing decoder is
  dropped for it. No test holds it. **(c) unowned**; promoted by a front end
  that cancels and re-issues reads of a fetched file, or a reading over its bill.
  Detail: `crates/pgdt-io/src/source/compressed/fetched.rs`.

- **KD255** — a `real` or `double precision` exactly halfway between its two
  shortest spellings is rendered with its last digit rounded up where the server
  rounds it to even, so typed text output differs from the dump's in that digit;
  the value read is the same. **(c) unowned**; promoted by a byte comparison of
  typed output with a dump's text, or the next change to the float renderers.
  Detail: `crates/pgdt-codec/src/value/float.rs`.

- **KD256** — `pgdt query` writes each row to standard output with a `write`
  call of its own, whatever it goes to, on the one thread that also reads
  (`KD57`), so over a table of short rows printing takes longer than reading
  them. **(c) unowned**; promoted with `KD57`, whose fix alone leaves it, or by
  the next change to how a row is printed. Detail: `crates/pgdt/src/query.rs`.

- **KD257** — a statistics observer that declines frees all it holds and is
  charged for it until it has, so an update another worker makes meanwhile
  reads the account over the live heap by up to a whole piece, past the
  registered tolerance, and the account's peak can stand over the live one's;
  it errs high, no memory going unaccounted, and no leg of the account's test
  declines. **(c) unowned**; promoted by "D81" taken up, or a peak read off a
  parse that declined. Detail: `crates/pgdt-mapping/src/statistics/account.rs`.

- **KD258** — a query of many compressed blocks at once decodes some parcels
  twice or more: its scans' readers outnumber the parcels their budgets
  together retain, so one a sibling reads next is dropped first. It costs CPU
  and no row. **(c) unowned**; promoted by a change to how one allowance is
  drawn by many scans (`KD38`, `KD220`), or by P58 attributing the query of 32
  entries. Detail: `crates/pgdt-io/src/source/compressed/parcels.rs`.

- **KD259** — `pgdt info --json` without `--detail` prints the places a custom
  archive's entries are entered at, which grow with its data: 1.3 MB of koji's.
  **(c) unowned**; promoted by a reader of that document over a large archive, or
  the next change to what it holds. Detail: `crates/pgdt/src/info/json.rs`.
