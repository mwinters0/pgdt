# The concept map

Each concept the code holds, the crates and modules holding it, and why each
crate holds its part. **Read it before deciding where new code goes.** The rule
it serves is [`../process.md`](../process.md), "Seams"; `scripts/concepts.py`
holds every production file in the workspace, and every script, to exactly one
concept here.

A line `- **<crate>** — …` claims the backticked paths in it, relative to that
crate's `src/`: a file, or a directory written with a trailing `/`, which
claims everything under it and the `<dir>.rs` beside it. A crate root
(`lib.rs`, `main.rs`) holding only its crate's doc, `mod` lines and
re-exports is claimed by none. A line `- **scripts** — …` claims the same way
relative to `scripts/`, a package's `__init__.py` holding only its doc being a
root as a crate's is. **A concept spans crates only along the layering**
([`decisions.md`](decisions.md), "D68", "D74"), and each crate's part says why
it sits there. **The scripts are code as the crates are**, outside the
workspace and linked by nothing in it: a concept reaches them where a script
writes what a crate reads, or measures or checks what one does, its part saying
why it is a script; the harness's concepts span its package along the layering
its doc states (`scripts/measurement/__init__.py`), as a crate concept spans
crates along D68's. **Not in one place** names what today's tree
scatters and the layering does not explain; the `seams` skill's design removes
it.

## The byte sources

Where a dump is and how its bytes are read: the read contract, the plain file,
the compressed file pulled or fetched, the remote object
([`decisions.md`](decisions.md), "The compressed source and the cache").

**The read vocabulary**, each term meaning this and nothing else. A **pallet** is
where a decode may begin: a checkpoint and the run of parcels to the next,
decoded from its start, a parcel at a time; "unit" is never this. A
**checkpoint** is a pallet's start and its window. A **parcel** is the run from
one place the spacing owes to the next, which its own CRC-32 covers where the pass recorded one; a pallet has
one or more, an `.xz` file's being its writer's block, one parcel. A **parcel
start** (`ParcelStart`, in each leaf crate but `pgdt-xz-seek`) is a parcel's plaintext and
compressed offsets and any CRC-32, for every parcel, a pallet's first beside its
checkpoint, which holds no check. The parcel cache, its path and its charge are named for
what a reader holds: each slot one parcel on either arm, decoded by a decoder kept
standing between a pallet's parcels, the fetched one's handed a parcel's window at a
time. A codec's own
block keeps the word, named by its format where several codecs' meet: a
deflate, lz4, zstd or `.xz` block. A **reach** is the run of compressed bytes one
gzip task speculates on and decodes (D121); "chunk" is never this, being what
one read asks for, or a piece a custom archive frames an entry in.

- **pgdt-io** — `source/`: the whole concept, below the parsers that read
  through it — the read contract with its arms nested under it, a fold telling a
  source through it how far it has come (D342), the positioned
  read of a stream's stored bytes beside it, which every decode by an index pulls through and
  a file, a custom entry's chunks or a fetched window answers, stating its length or none (D331), the buffer
  pool a local file is read into and a decode fills, the runs registered with an
  owner or an archive's compressed entry, whose readers and bytes size its pools
  and decoders (D324), the owner of what an opened dump's readers hold, which
  runs register with and whose chunk pools, one a read unit, its plain and
  archive sources read into, and which holds the one decode budget its
  compressed sources draw from (D332), and the threads those readers and a gzip
  pass's tasks take of one count (D346), each source travelling paired with it
  (D327); what the dump is, which that owner carries and no source answers: what identifies it, the
  local file or the remote object saying, a directory's files, what a reader of
  its entries is charged and where a pass over one keeps its windows, and the
  compression indexes by stream, each compressed source filing its own and a
  load an archive's entries' (D330, D333); the parcel one reader holds between its
  reads, whose parcels are its source's; and under it the compressed layer: the codec trait both compressed
  arms are written once over, the arms, the decode budget's chunk pool, parcel
  cache and standing decoders, what a stream's reader is charged against it and
  which arm that picks, the compression index, and each
  codec's adapter, the only production modules naming its codec's crate — gzip's with
  the BGZF walk that reads a local BGZF file's index at open, what a first
  pass over any other gzip file or a zlib stream reads of its leaf crate, and
  the file's frontier, which runs tasks ahead of itself on the caller's threads;
  lz4's and zstd's each with what its first
  pass reads of its leaf crate, zstd's spaced and charged by the first frame's
  header and with its hooks, and zstd's
  with the seek table read that indexes a local seekable-format file at open,
  the table riding beside it as its windows' provider, and the table a
  fetched one's first pass is held to; and
  beside the adapters the provider a checkpoint's window is read through,
  the form it is stored in, zstd's whatever the codec and the one module
  outside zstd's adapter naming a zstd crate, and the store a first pass
  appends those it places to — a file with one owner of its end, which a
  cache's windows are read back from too — the budget each checkpoint's window
  is judged against, one rule for every codec (D319), and the first pass's codec-neutral shell, the source a
  file no cache has indexed is read through until it hands over to the arms,
  with the one pass it runs for every codec, over a trait gzip's, lz4's and zstd's
  adapters each answer (D326), its decode ahead of its readers, filed
  in the parcel cache under the pass until the index is built (D295) and placing a leader's pieces (D345), each stretch
  of decoding stepped alike whether its bytes are pulled or fetched, an archive's
  entry's asked for before its pass has begun, the one download a fetched
  file's frontier and tasks read, and where it keeps its windows, the file
  `open`'s caller offers or one of its own, read back beside a resumed index's.
  Recognition reads past a file's leading skippable frames to the magic
  behind them. Beside them are a directory archive's source, finding its files
  and the files its listings of large objects name, and reading `toc.dat`
  (D309, D312), either a small file decoded whole where it is compressed (D313), an
  entry's file read as a plain file is (D311), and an arm over another source: a custom archive's uncompressed entry, its plaintext
  walked out of the file's chunks from the places its first read kept among them
  (D335), as the byte an entry ends at is walked to (D307), or a
  tar's member, hopped to from header to header and read as the file's bytes
  (D314), and a compressed entry, a directory's file or the stream a custom
  archive's chunks hold, put back together by position from the places its first
  pass found (D334), read by the compressed layer's own first pass and source, by
  the index the dump holds of it (D313, D333).
- **pgdt-gzip-seek** — `index.rs`, `forward.rs`, `placement.rs`, `parallel/`,
  `speculate/`, `find.rs`, `native/`, `reach.rs`, `pallet.rs`, `bgzf.rs`,
  `engine.rs`, `member.rs`, `framing.rs`, `check.rs`, `zlib.rs`, `error.rs`:
  a gzip file's positioned read, and a zlib stream's — its index of checkpoints, the forward pass that builds one and the
  parallel pass that builds the same one, the placement rule both apply, the
  tasks the parallel pass hands its caller and the chain resolving each
  reach's window in order, the speculations guessing where a reach begins and
  the history it ends with or reading a BGZF reach's guess off its members'
  headers, the search for where one may begin and the
  crate's own deflate decoder they run, which also walks a static block for
  where a checkpoint inside it goes, a reach decoded by the engine from
  its window, a pallet decoded from
  its checkpoint, the BGZF walk, the decode under them, gzip's framing and
  zlib's, the checks a parcel carries and how two parcels' combine, and
  the inflater over the zlib API, whichever engine a feature names — a leaf beneath io, its API naming no `pg_dump`, as
  `pgdt-xz-seek` is the `.xz` one's, so the source over it is io's and the
  container's addressing its own (D68).
- **pgdt-xz-seek** — `lib.rs`, `source.rs`, `window.rs`, `format.rs`,
  `table.rs`, `walk.rs`, `layout.rs`, `block.rs`, `backend/`, `decode.rs`,
  `check/`, `reader.rs`, `task.rs`, `plan.rs`, `pool.rs`, `range.rs`,
  `error.rs`: an `.xz` file's positioned read — the byte source it pulls from
  and the window lending one fetched range, the format's shared fields, the
  seek table, the footer walk a caller drives to build one beside it, the
  sourceless layout answering what reads no byte, the block header, the
  backend chosen at run time and the payload seam over the two, the block
  decode, the integrity check — its id, what a reader verifies and the
  algorithms, safe and fast — the seeking reader, the block tasks, what a read
  will hold, a range's and a whole decode's, a range read's pool and its
  ordered delivery, and the error taxonomy — a
  leaf beneath io naming no `pg_dump` and depending on no member,
  licensed apart so it extracts as it stands
  ([`decisions/xz.md`](decisions/xz.md)).
- **pgdt-zstd-seek** — `entropy.rs`, `carried.rs`, `dictionary.rs`,
  `ncount.rs`, `block.rs`, `walk/`, `frame.rs`, `ring.rs`, `engine/`,
  `index.rs`, `forward.rs`, `seekable.rs`, `entries.rs`, `pallet.rs`,
  `resume.rs`, `error.rs`: a zstd file's positioned read — what a frame carries across a
  block boundary and its encoding as a checkpoint's window, the dictionary a
  checkpoint becomes for libzstd, the FSE table description, the block
  restated where it repeats an RLE table, the walk reading each block's state
  and length beside libzstd, the framing and the header a resume opens with,
  the history a pass keeps, the decode under every read and what feeds it
  libzstd, the checkpoint index, the first pass placing it, the seekable
  format's seek table read as an index and its entries each frame is held
  to by a pallet decode or a pass, a pallet decoded from its checkpoint, the resume itself and what a decode
  holds — a leaf beneath io naming no `pg_dump`, as the other two are,
  licensed apart (D127, D283, D286, D287, D290, D292).
- **pgdt-lz4-seek** — `frame.rs`, `engine.rs`, `index.rs`, `forward.rs`,
  `pallet.rs`, `error.rs`: an lz4 file's positioned read — the framing and
  what a header states, the decode under every read stopping where one could
  begin, the checkpoint index, the first pass placing it, a pallet decoded from
  its checkpoint — a leaf beneath io naming no `pg_dump`, licensed apart
  (D127, D284).

## Memory and parallelism

The memory allowance and its discovery, its resolution into what a pass
runs under, a caller's parallelism, the cores a compressed stream is recommended,
what a worker holds resident, what a held line draws past its chunk term, the
thread a reader keeps its work on, the partition advice a source gives and the
cut
([`decisions.md`](decisions.md), "I/O, memory and parallelism").

- **pgdt-io** — `memory.rs`, `arrangement.rs`, `parallelism/`, `ledger/`,
  `cores.rs`, `kept/`, `partition.rs`: a source says what a worker holds, so
  sizing sits beside it (D68), and the one resolution every embedder calls with
  it, carrying where the allowance came from beside the `Parallelism` that never
  does (D64), and carving the ledger a run's held lines draw from (D157), with the
  decode a piece past its own rows makes (D348), and the
  readers its lines and statistics past the room park (D163); the one blocking
  thread a reader keeps its jobs on across reads, and the read its source
  makes there (D281), a local first pass's frontier its first (D126),
  here as the lowest crate every reader shares; the
  partition advice, which says what of a stream is in memory too, and the cut read
  a worker's cost, and nothing in sizing reads them.
- **pgdt-core** — `amount.rs`: a byte amount as a user writes and reads one,
  the one parser every byte amount typed to `pgdt` shares and the units a
  refusal prints, in the crate below both front ends and the provider (D211).
- **datafusion-pgdump** — `budget.rs`: the one allowance every scan a session
  runs draws from, and what the session holds against it, the retention its
  binary states for its allocator among it (D165).
- **pgdt** — `parallel.rs`: `--jobs` and `--memory` as a front end spells
  them, and each resolved number's provenance as its status lines spell it.

## Stopping

A caller's ask that a scan stop, and a signal that ends the process
([`decisions.md`](decisions.md), "D26"). The ask is `tokio_util`'s
`CancellationToken`, which no module of ours holds: a mapping pass takes
and polls it, and a whole file's hands it to a source whose wait is a request.

- **namespace-init** — `lib.rs`, `unshare.rs`: ending as a PID namespace's
  init on a signal, shared by `pgdt` and the DataFusion CLI it composes.
- **pgdt** — `interrupt.rs`: what a signal does to a `parse`, the binary's
  own: cancel the scan, save, then end by that signal.

## Failure

The library's vocabulary of failure, and how a front end says it
([`decisions.md`](decisions.md), "D74", "D107").

- **pgdt-core** — `error/`, `repeated/`: every crate fails in it, and a
  dependency's error is a cause it carries opaquely; an insufficient-memory
  refusal's vocabulary and sentence beside it, read by every layer that refuses
  one; and one error told to each of several in its own kind.
- **datafusion-pgdump** — `error.rs`: the provider's refusals, carrying
  what a front end needs to spell their remedies, and the `Spelling` a front
  end hands at construction, which every refusal of what it built carries
  across DataFusion's boundary — an embedder's own failures, beside the
  library's.
- **datafusion-cli-pgdump** — `spelling.rs`: the shell's spelling, in the
  grammar of whatever registered the dump — a front end's syntax beside it.
- **pgdt** — `refusal.rs`: a refusal as the binary says it, the source's
  name before it and its remedy spelled in the binary's flags after it — a
  front end's syntax in its binary (D107).

## Self-measurement

What the library records of its own work, and what a process built to say so
reports ([`roadmap.md`](roadmap.md), "Attribution is introspective; only
the gate is blind").

- **pgdt-core** — `instrument/`: the hooks every crate calls, one child a
  concern — statistics attribution, evaluation timing, block decodes, the
  decodes a first pass begins behind its frontier, the factor a query
  planned, the moments a held line's draw is admitted and returned, a buffer
  pool's waits for a slot, where each chunk was written and scanned — with
  what an instrumented binary reads of it.
- **pgdt** — `introspect.rs`: what the process says about its memory, the
  factor its query planned, its pools' slot waits and the decodes its first
  passes began behind their frontiers, in an `introspect` build alone;
  `introspect/blocks.rs` its block tracker, the large blocks resident at each
  of those moments.
- **peak-rss** — `main.rs`: the peak resident set the measurement harness reads.
- **count-instructions** — `main.rs`: the user-space instructions
  the harness's `release-profile` figure reads beside its wall clock.
- **gzip-inflate** — `main.rs`: one gzip member inflated serially through a
  named deflate backend, the harness's `inflate-throughput`
  instrument; a member of its own because its zlib-ng leg builds under CMake
  (D111).
- **pgdt-xz-seek-harness** — `bin/bench.rs`: an `.xz` read timed through
  `pgdt-xz-seek` at a named backend, check implementation and decoder
  lifetime, the instrument of the `xzseek-*` figures, naming the build it ran
  (D271).

## The `COPY` format

A `COPY` header line, and the text format's rows and fields: split,
unescaped, escaped ([`decisions.md`](decisions.md), "The scanner").

- **pgdt-core** — `copy.rs`: the scanner, the decoders, the batcher and the
  gatherer all read it, so it sits below them all (D68).

## The `INSERT` syntax

An `INSERT` statement's table, columns and tuples, each value a constant, a
run's columns settled over its table's DDL and each statement's header, and
each tuple transcoded to one `COPY`-text row in them, so what reads a `COPY`
block's rows reads a run's ([`decisions.md`](decisions.md), "D209").

- **pgdt-dump** — `insert/`: SQL read over the lexer, which sits here, over a
  caller-owned slice as pgdt-core's `COPY` text is, for the scanner and every
  pass above it (D68); where a statement ends, psql's `;`, by which the
  scanner and the tuple reader each end one (D172); a run's
  columns read over what its table declares, each column's class handed in
  by the mapping pass's open, the codec being above.
- **pgdt-model** — `persisted/insert.rs`: what refuses a statement
  (`Construct`) and a run's first such statement, and the tuples a reader
  resumes a run at (`RunCheckpoint`), which its block's record persists
  (D177, D181), so below the reader; `insert.rs` beside it, the words a
  refusal names a construct by, which the query layer and the binary both
  read.
- **pgdt-core** — `bare_number.rs`: a column's class for a bare number and
  the storage format's bounds, and `bit_string.rs` its class for a bit-string
  constant, which the codec names a type's class by and the reader assigns
  by, so below both.
- **pgdt-codec** — `bare_number.rs`: which class a declared type is, through
  the type register's names and domains, value semantics being the codec's,
  and what a declared type is to any assignment, which `bit_string.rs` reads
  for a bit-string constant's class.

## SQL lexing

Which bytes of a line outside a `COPY` block are code, and which are inside a
string, a quoted identifier or a comment; an identifier read as the server
reads it; a type name canonicalized.

- **pgdt-dump** — `lex.rs`: read through the statement scan by the scanner
  and the `INSERT` reader, which reads values off the
  region boundaries it reports, and by the DDL grammar; with the three
  states a line's start inside an `INSERT` run can be in, which a piece of
  the run is entered in (`Entry`).
- **pgdt-core** — `identifier.rs`: the SQL identifier rule, the cursor the
  `COPY` header, the DDL grammar and the collation lookup read with, and a
  type name's canonical form, read by the DDL grammar and by the catalog and
  the type register; so below the model and the codec, and kept out of the
  model, whose edits ask whether the cache format bumps.

**Not in one place.** A dump's schema-qualified name is read six ways: pgdt-core's
`COPY` header splits and unquotes it, its type-name canonical form re-quotes
it, skipping spaces around the dot, pgdt-dump's DDL grammar joins it raw, its
`INSERT` grammar splits it token by token, pgdt-model's TimescaleDB catalog
joins a `regclass` value's raw, and pgdt-codec's collation lookup splits it.

## The scanner

The line-anchored state machine finding statements and `COPY` blocks in a
plain-format dump, and the chunked read loop every serial pass drives it
through ([`decisions.md`](decisions.md), "The scanner").

- **pgdt-dump** — `scan.rs`: the state machine, saying of each line whether
  it ends a statement (D172), and holding a unit across lines apart from what
  it has scanned (D173); `scan/run.rs`: an `INSERT` run it reads, each line
  handed to the tuple reader, which sits beside it, its columns founded at
  its first tuple over what its reader says its table declares, and its
  start, tuples and end its events (D33), its checkpoints placed as its
  tuples go out, in windows no wider than the size a pass says it gathers
  at, and a reader resumed at one (D181), and a `TABLE DATA` entry no
  statement follows read as a run of no rows (D174), and read as a piece's,
  entered at a line's start inside it and read to a limit (D195);
  `scan/piece.rs`: a block's piece read and the pieces folded in file
  order, a `COPY` block's interior to the first terminator (D52) and a run's
  answers relative to its entry (D194), each fold the scanner's own rules,
  for a mapping pass reading a block in pieces; `scan/measure.rs`: a
  line, or what a run holds at a line's end, as the scanner measures it, a
  block's longest kept in its record (D140); `scan/chunked.rs`: the read loop, its carried line,
  unit or streamed row held to the line bound (D164), what the carry holds
  past its chunk drawn on the run's ledger and given up to it (D158), with a
  decode past a piece's own rows (D348), a
  chunk read on its reader's thread and its events resumed across jobs
  (D281), and the preamble scan over it; the carry is also a `COPY` piece's
  over its reads; `scan/chunked/options.rs`: the chunk and the bound a read loop
  reads by, the chunk told to its dump's owner; `scan/chunked/streamed.rs`: a row the carry reads through
  without holding, its fields handed to its reader's fold (`FieldFold`,
  D138); `scan/chunked/line.rs`: the carried line, in a mapping of its own grown in
  huge-page steps once it outgrows its chunk (D139); `scan/chunked/piece.rs`:
  a run's piece read a chunk at a time from a source, its cut line found
  across reads and its draws the serial read's (D198). No decoding and no
  Arrow (D74).

## The file map

The spans tiling a dump and the `COPY` blocks among them, the builder that
extends a map, and what is found wrong with the file
([`decisions.md`](decisions.md), "The file map and the preamble").

- **pgdt-core** — `header.rs`: a block's header, the table it holds rows of
  and their columns, a `COPY` block's parsed and a run's founded, which the
  cache persists as it is, so it sits below the model and the parsers both
  (D68).
- **pgdt-model** — `persisted/span.rs`: the spans and their blocks as the
  cache persists them, each block its row syntax, header, address and record
  (D68, D168), the address on the line psql numbers its header (D180), an `INSERT` run a block of its own syntax (D33); `span.rs`: what
  a map answers of them — its blocks, read or listed, and each block's identity, derived and never persisted (D167), the
  tables they hold rows for, and the partition roots blocks are
  written through, which a read's refusals and the map's findings both read
  (D136), and a re-read's record merged into a block's by one rule (D170);
  `diagnostic.rs`: what is found wrong with the file, recomputed on load
  rather than persisted.
- **pgdt-dump** — `map/`: building a map — a comment block read, what
  every map is checked for and carries, and a byte numbered as psql numbers a
  file's lines from the line its block records (D180).

## The archive container

What an archive adds to a dump: entries, each a plaintext of its own
([`decisions.md`](decisions.md), "D298").

- **pgdt-core** — `position.rs`: where a byte of a dump is, an offset and the
  entry it counts in or the file, which orders, compares and prints itself;
  its errors hold it, and the ledger, a block's identity and every reader
  above take it from there (D68).
- **pgdt-model** — `archive.rs`, `persisted/archive.rs`: what the cache keeps of
  an archive beside its map, its format, its version, its header's method, when it was begun
  and each entry's name, section, data's place, the places a read enters its chunks at (D334, D335), how that data is compressed
  ([`decisions.md`](decisions.md), "D308") and, in a directory, its file (D309), and
  how the version, the method and the time are said.
- **pgdt-dump** — `archive/`: an archive recognised, its header and
  table of contents read, where each entry's data is found as its format says, and its whole map built from them through the
  grammar, the builder and the fold a scan uses
  ([`decisions.md`](decisions.md), "D303"), which keeps it here, as it does
  that map told where its entries are as a pass finds them (D307);
  `block_source.rs`: what a block's address is read through,
  resolved once for the back-fill, a query's census and the replay
  ([`decisions.md`](decisions.md), "D299"), and how each leaves an entry, read
  out to its end (D306). Above the model, whose address it
  reads, and below both crates that read a mapped block.

**Not in one place.** Why an archive is not read is `pgdt-core`'s
`ArchiveRefusal`, under "Failure" with every error; and an entry's plaintext is
de-framed by an arm of the read contract, under "The byte sources" with the rest
([`decisions.md`](decisions.md), "D304"), told where the entry is by what reads
the table of contents above it, and how it is compressed, which picks the codec
its first pass is (D333); so is a directory's source, which finds the
files that parser names (D309), and the source an entry's file is read through (D311), and a tar's
member and the hop to it, which reads the tar's headers (D314); a gzip entry's zlib stream is decoded by
`pgdt-gzip-seek` as a gzip member is (D305), and a directory's gzip file as a gzip file (D313).

## The mapping pass

Extending a map forward from its frontier, a block's interior split into
pieces and folded back, each block closed, the cache saved on a throttle
([`decisions.md`](decisions.md), "D48", "Batches, streams and the leader").

- **pgdt-mapping** — `context.rs`, `open.rs`, `forward/`, `whole_file.rs`,
  `backfill/`, `interior/`: the pass whole — what it reads and saves under,
  each block opened under its pass's policy (D170) and each run told what its
  table declares, each column classed by the codec (D33), a map extended from its
  frontier, each block's rows recorded and each run's as a block's (D182), the whole-file map, the
  first read of each block it lists unread (D302), walking to it where an
  archive does not say where it is (D307), the back-fill re-reading
  what a mapped block or run lacks, and a block's interior, or
  a run whole (D199), cut into pieces folded as they finish by one fold (D52, D341),
  at the width a ceiling's probe keeps (D201). Above the codec, since a block it maps is gathered
  as it is read, and below the query layer, since it builds no array (D68).
- **pgdt-query** — `dump/settle.rs`: a cold query's pass, yielding the
  table it settled as a complete map's `Table`, which query holds.

## The declared schema

What the preamble declares, per database: its own collation and encoding, tables, types,
collations and extensions, kept as the words written, and the statements it is folded from ([`decisions.md`](decisions.md), "The
file map and the preamble").

- **pgdt-model** — `persisted/catalog.rs`: the declarations as the cache
  persists them, so never a codec conclusion (D74); `persisted/statement.rs`:
  a parsed statement declaring or amending one, persisted in the span it lies
  in and apart from what tiles a file (D300); `catalog.rs`: a
  database's DDL by name, every reader of a block's DDL finding it
  there, and the walks over what it declares — a column through a table's
  parents, a table's descendants and ancestors — beside it, reading nothing
  else. The databases a dump holds are the map's (`DumpIndex::databases`),
  which a listing and the TimescaleDB findings both walk.
- **pgdt-dump** — `ddl/`, `preamble.rs`: the statement grammar, applied
  across the whole file, the fold of its statements into each database's
  schema up to a stated cut-off (D300), and the prepass reading the region before the first
  data, which the scanner and the grammar drive and pgdt-query's pass 1
  reads too.

## TimescaleDB's catalog

The rows of a database's `_timescaledb_catalog` blocks, as the dump states
them, the recipe joining them by the release they state or else their
shape, and what they conclude: the release, hypertables, chunks and
continuous aggregates
([`decisions.md`](decisions.md), "D133";
[`timescaledb-invariants.md`](timescaledb-invariants.md)).

- **pgdt-model** — `persisted/timescaledb.rs`: the rows as the cache
  persists them on their blocks; `timescaledb/`: which blocks' rows a pass
  records, and the recipes over them, reading no Arrow and doing no I/O, so `pgdt info`
  and the query layer read one set of conclusions (D74): not beside
  resolution in pgdt-query, which `info` would reach into, nor a crate of
  their own, a seam with nothing on its other side. The mapping pass
  records the rows as it maps each block, beside the census and the
  statistics observer it attaches, and keeps them off the interior workers.
  What they say of the file — compressed chunks, a root's own rows, absent
  chunks, a catalog that does not read — is the map's diagnostics, derived with the rest.
- **pgdt-query** — `dump/hypertables.rs`: the catalog's verdict on a read —
  the compressed chunks it reaches, the hypertables an unreadable catalog
  leaves unread with their descendants, and the map's findings said as the
  read's plan notes — beside the walk choosing a table's blocks, where
  refusals are settled (D134, D135).

## The cache

Persisting a map and reloading it, the dump it was saved from identified
([`decisions.md`](decisions.md), "The compressed source and the cache"). The
index it persists is pgdt-model's, with `CACHE_FORMAT_VERSION` at that crate's
root; the file around it is pgdt-dump's.

- **pgdt-model** — `persisted.rs`: the namespace holding every shape the
  persisted index is made of but a block's header and an entry's name, `pgdt-core`'s
  `BlockHeader` and `EntryName`, and nothing else, each shape's file claimed by its own concept, so an edit
  under it, or to that header, is the one asking whether the format bumps
  (D68).

- **pgdt-dump** — `cache/`: the file's envelope, its checksums and the
  source's identity, the compression index in it pgdt-io's; the loader re-derives the map's diagnostics with
  the map's own functions, so the cache sits beside the parsers (D68); its part is opening a source through its cache too, which
  needs the source and the persisted map, both at or below it, and the two files a cache is while
  no parse has finished it and the one it is after: their layout, the journal
  an unfinished one's map is, a frame of which holds the model's spans or a
  tail of io's index, the reading of the pair, the store a run writes through, and each compressed stream's
  index beside where its windows are, read and kept through the traits io
  defines, so io names no type of the cache's (D114, D115, D318). Who may write them is settled here too,
  beside what opens and saves them, by the kernel's lock on one (D317).
- **pgdt-query** — `dump.rs`, `dump/descendants.rs`: the complete dump an
  embedder reads tables through, the tables it lists, a table named by a
  selector, the blocks a read of it reads — its descendants' included, or
  its own alone where a query's mode says so — and its schema, summary and
  plan; schema resolution, summaries and the replay
  are query's, so the handle offering them is too. A cold query's table is
  settled beside it.
- **datafusion-pgdump** — `dump.rs`: a dump opened through its complete
  cache, with the modes and the budget holds every scan of it reads under
  (D90).

## What a pass records of a block's rows

The array-shape census and the count of values a column's Arrow type cannot
hold, the contract over a block's rows that counts them, which a crate
above implements, and the one recorder every pass feeds a block's rows to
([`decisions.md`](decisions.md), "D35", "D74", "D169").

- **pgdt-model** — `persisted/block.rs`: the census and the count as the
  cache persists them; `block.rs`: a contract over the data is model
  wherever its implementor sits (D74), and how a field is folded into the
  census, its runs as they go by (`CensusFold`, D138); `recorder.rs`: what a
  pass records of a block's rows in one place — the census, the block's
  observer and its rows as text, a held row split once for all three, a
  streamed one's runs handed over by the carry through pgdt-dump's
  `FieldFold`, implemented beside its builder — and the record finished from
  them (D169), read by every pass that records, each above it.
- **pgdt-codec** — `unrepresentable.rs`: told from a field's text against an
  Arrow type, so codec's.

## Type mapping

A declared type to an Arrow type, and a `COPY` header's columns joined
against the declared schema ([`decisions.md`](decisions.md), "Type
resolution and decoders").

- **pgdt-codec** — `declared.rs`, `pgtype.rs`, `resolve.rs`: Arrow's schema
  types and no more (D74). A declared type read against the catalog is
  beneath every module reading one — the mapping, the comparison register, a
  strict parse's grammar, the datetime grammar.

## Values

Each type's field read into what Arrow holds and rendered back, the date and
time grammar, nested literals, and whether PostgreSQL refuses a field
([`decisions.md`](decisions.md), "Type resolution and decoders").

- **pgdt-codec** — `value/`, and the `decode.rs` and `nested.rs` namespaces
  declaring from it: synchronous and free of Arrow past its schema types, so
  a decoder takes a field and returns a value (D74). A type family is one
  module — its reader, renderer, refusal classifier and key type — and a
  scalar one reads nothing of the order key's dispatch, which the nested
  family's keys are built through; what an input grammar is fed, a byte at
  a time as a field's runs come, is one module beside them (D143, D144).
- **pgdt-query** — `render.rs`: a value read back from an Arrow array, and one
  field's text read into the array a batch of its column would hold; reading
  an array is query's (D74), and it is a one-row column, not the batcher's.

## Comparison semantics

How PostgreSQL orders a value: the comparison register — plans, collation,
where DataFusion's comparison diverges — and the order keys read from a
value's text ([`decisions.md`](decisions.md), "Predicates").

- **pgdt-codec** — `compare/`, `key/`: value semantics, shared by a filter
  and the gatherer, so below both (D68). The key is `ValueKey`, any value's
  place read from its column's plan, and its `order` the dispatch building the
  `OrderKey` a filter, the gatherer and the summary hold, over the families'
  key types, which are each family's own (Values), the nested keys included; its
  `relate` the order a `ValueKey` was read in and which two orders relate; its
  `emitted` the value a key read in DataFusion's semantics hands over in its
  column's emitted type; its `form` is the form a filter's literal has to take,
  what the literal reader reads, its `equality` how `=` compares a field
  against the literal, its `runs` a bytewise value ordered against a
  bound as its text's runs come (D150), and its `factor` what a normalized
  type's order holds per byte of its text, stated beside each such key (D152). The built-in table answering a type's
  comparison beside its Arrow type is the type mapping's (D40).
- **datafusion-pgdump** — `key.rs`: two of DataFusion's orders related by its
  own coercion, cast and comparison kernel, the only library linking them
  (D74).

## Arrow batches

A block's rows into typed `RecordBatch`es, one builder per column, views over
the retained read buffers ([`decisions.md`](decisions.md), "Batches, streams
and the leader").

- **pgdt-query** — `options.rs`, `batch/`: what a query asks for, and the
  batcher, its column builders and the read chunks its views point into,
  and each builder's decode factor (D154); building arrays is query's (D74).

## Filtering

The filter expression — terms, membership, three-valued evaluation, its
resolution against a block, a filter refined while a query runs — and each
front end's spelling of it ([`decisions.md`](decisions.md), "Predicates").

- **pgdt-query** — `predicate/`, `stream/replay/dynamic.rs`: it evaluates the rows
  the batcher splits, and answers a row group off its statistics for pruning
  to read.
- **pgdt** — `query/filter/`: `--filter`'s and `--where`'s grammars, a front
  end's own syntax: the term grammar at the bottom, the expression over its
  leaves above it, and `--filter`'s entry above both (D60).
- **datafusion-pgdump** — `filter/`, `unrepresentable.rs`: DataFusion's
  expressions as the library's filter tree, the leaves in the parent and the
  static and dynamic translations its children, neither reading the other.

## Strict parse

Every field of a block checked against its type's `*_in` and its column's
typmod ([`decisions.md`](decisions.md), "D103").

- **pgdt-mapping** — `statistics/gather/strict.rs`,
  `statistics/gather/checking.rs`: an arm of the block observer, and the
  observer of a block whose columns nothing gathers, built where a block's
  gatherer is.
- **pgdt-codec** — `grammar/`, the namespace declaring the types a strict
  parse's listing and the register's plans carry: what a column's fields are
  read by, and whether PostgreSQL refuses one, dispatching to the readers a
  key is built by, and the check a field is fed in runs (D144).

## Statistics

What a pass records of each column per row group, and what reads it: pruning,
a table's summary, DataFusion's statistics, `pgdt info --detail`
([`decisions.md`](decisions.md), "Statistics").

- **pgdt-model** — `persisted/statistics.rs`: the stored shape;
  `statistics.rs`: the views it is read through, and the contract over a
  block's rows that answers it, a fold over each field's
  runs as the census's is, model wherever its implementor sits (D74, D138) —
  a row's, which a piece answers alone, and a block's (D169).
- **pgdt-mapping** — `statistics.rs`, `statistics/request.rs`,
  `statistics/density.rs`, `statistics/account.rs`, `statistics/stored.rs`,
  `statistics/gather.rs`, `statistics/gather/gatherer.rs`,
  `statistics/gather/block.rs`, `statistics/gather/piece.rs`,
  `statistics/gather/read.rs`,
  `statistics/gather/column.rs`, `statistics/gather/bounds.rs`,
  `statistics/gather/order.rs`, `statistics/gather/clip.rs`,
  `statistics/gather/charge.rs`: what a pass gathers and what holding it
  costs, the mapping pass's because gathering decodes and builds no array
  (D68); the density rule a block's groups are sized by, persisting nothing;
  what a column's statistics are stored against and believed under, which
  pruning and summaries read.
- **pgdt-query** — `prune.rs`, `summary.rs`: what reads the statistics —
  pruning through the filter expression, a summary folding every group.
- **datafusion-pgdump** — `statistics.rs`: the map's statistics as
  DataFusion's, and what a pushed filter or a fetch leaves of them.
- **pgdt** — `info/statistics.rs`: what `pgdt info --detail` prints of them.
- **scripts** — `row_density.py`: a real dump's rows per group at every
  candidate size, read off `pgdt info --json --detail`, the distribution the density
  rule is written against (D82); a script, reading the binary's output.

## The replay

Pass 2: each matched block resolved for the query and pruned, the replay cut
into sub-streams and read in file order into batches, and the stream an
embedder pulls, with its resume token ([`decisions.md`](decisions.md),
"Batches, streams and the leader").

- **pgdt-query** — `stream.rs`, `stream/table.rs`, `stream/partitions.rs`,
  `stream/merge.rs`, `stream/resume.rs`, `stream/replay.rs`,
  `stream/replay/plan.rs`, `stream/replay/segment.rs`,
  `stream/replay/partition.rs`: the namespace, declaring and defining
  nothing; the handle an embedder pulls; the partitioned replay; its
  partitions merged back into file order; the resume token; and beneath the
  replay loop, what it plans, the pieces it reads and how they are cut.

## What a query tells its caller

What a plan settles and what registering a dump finds, said to whoever reads
it ([`decisions.md`](decisions.md), "Batches, streams and the leader").

- **pgdt-query** — `stream/note.rs`: each `PlanNote`, and the blocks an early
  stop left unread.
- **datafusion-pgdump** — `report.rs`: what registration and planning report
  to the caller's sink.
- **pgdt** — its `query` command's `announce_*`: a front end printing each
  note where its output already speaks.

## The DataFusion provider

A dump's databases as DataFusion catalogs, a table as a `TableProvider`
scanned by the partitioned replay, and the `pgdump.` session settings
([`decisions.md`](decisions.md), "D90", "D94").

- **datafusion-pgdump** — `catalog.rs`, `factory.rs`, `table.rs`,
  `exec.rs`, `settings.rs`, `session.rs`: an embedder, above every library
  crate.

## The DataFusion CLI

`datafusion-cli` with `--source` and `STORED AS PGDUMP`: upstream's `main.rs`
with each change marked, and everything of ours beside it.

- **datafusion-cli-pgdump** — `lib.rs`, `pgdump.rs`; its spelling of a
  refusal is "Failure"'s.

## The `pgdt` CLI

The subcommands, their flags and what each prints, `sql` being
`datafusion-cli-pgdump`'s
([`decisions.md`](decisions.md), "The CLI").

- **pgdt** — `main.rs`, `version.rs`, `args.rs`, `parse.rs`,
  `info.rs`, `info/text.rs`, `info/json.rs`, `info/json/spans.rs`, `info/json/archive.rs`, `info/files.rs`,
  `info/labels.rs`, `info/logical.rs`, `query.rs`: a
  module a subcommand, each owning its flags; the root dispatches, holding
  only the signal handlers `parse` takes over and the status output with its filter, and what
  more than one reads — the shared flag groups, the cache a `--cache` names — sits beside them. `info`'s
  logical model counts over the cache's blocks what the model concludes —
  the declared schema's descendants, the TimescaleDB catalog's conclusions —
  never a `Dump` (D61).

## The binary's build

Which allocator and Cargo profile built `pgdt`, and the purge delay mimalloc
runs under, as `pgdt --version` names them, and what that delay keeps, which
every arrangement `pgdt` resolves holds beside its readers
([`decisions.md`](decisions.md), "D13", "D105", "D165", "D166").

- **pgdt** — `alloc.rs` and the C it calls, `alloc/purge.c`, `profile.rs`:
  the binary's choice, never the library's.

## The fixture vocabulary

The fixture tree and its generator, and what every crate's tests address the
fixtures by: the tree's enumerator, the sandboxes a test writes a cache beside, the multi-database
concatenation, the fields PostgreSQL refuses and how a sweep maps past them, a
fixture mapped beside its cache, an archive written again under another method
at the chunks a test cuts, a file whose end is not known until a read meets
it, the eager pass the mapping pass is held to,
the server's answers beside a dump, the pool an every-fixture test runs its
fixtures on, and the hand-written dumps
([`decisions.md`](decisions.md), "D68", "D69", "D293").

- **pgdt-fixtures** — `lib.rs`, `refused.rs`, `parsed.rs`, `eager.rs`,
  `answers.rs`, `pool.rs`, `reframed.rs`, `widened.rs`, `open_extent.rs`: a member only a dev-dependency reaches, so every crate's tests share one copy
  with the graph one-way; the sweep's request builders, which name the
  statistics request, a fixture mapped beside its cache, the file whose end
  is not known, and the eager pass —
  a whole file mapped serially through the mapping pass's one open, and one
  block back-filled outside any pass — behind its `mapping` feature, called
  by tests alone and so no part of the mapping pass's API (D106).
- **scripts** — `generate_fixtures.py`: the tree written, each major's own
  `pg_dump` run over a server in a memory-limited container, schema by schema
  across each one's flag matrix, and the oracles' answers taken from the same
  server ("Agreement with PostgreSQL"); a script, since it drives servers,
  which no crate does.
- **pgdt-xz-seek-fixtures** — `lib.rs`, `main.rs`, `bench.rs`, `crc32.rs`,
  `rng.rs`: the `.xz` layer's corpus, generated at test time by the system
  `xz` from synthesized bytes into a directory inside its own package, and its
  bench corpus beside it; a member of its own with no dependency, so no
  `cargo update` moves a fixture and the package extracts with the layer
  (D276).

## Agreement with PostgreSQL

What PostgreSQL, its ADBC driver and `pg_dump` answer, read out of each
producer, and the reconciliations joining every answer to the arm it is about
([`decisions.md`](decisions.md), "D38", "D71", "D73").

- **scripts** — `comparison_oracle.py`, `oracle_register.py`,
  `oracle_differences.py`, `value_oracle.py`, `adbc_floor.py`,
  `floor_mapping.py`, `emitter_register.py`, `archive_contents.py`,
  `custom_archive.py`, `directory_archive.py`: the
  server's comparisons, its readings of every typed value and the driver's types, each case table with
  the reconciliation holding the codec's register, typed arms and mapping to
  it, the cross-major differ, `pg_dump`'s literals and options read out of
  its source and joined against the fixtures, and an archive of each format read
  apart by no code of `pgdt`'s, what the three share in a module beneath the two
  readers, which holds each archive fixture to the formats' invariants; scripts, since their producers are servers and upstream
  checkouts no crate reads.

## Agreement with `xz`

What XZ Utils' `xz` answers of a file — its table and its bytes — and the
differentials holding `pgdt-xz-seek` to it, the counterpart of "Agreement with
PostgreSQL" ([`decisions/xz.md`](decisions/xz.md), "D270"–"D279").

- **pgdt-xz-seek-harness** — `lib.rs`, `oracle.rs`, `sweep.rs`, `drivers.rs`,
  `walklog.rs`, `bin/sweep.rs`, `bin/corpus.rs`, `bin/drivers.rs`,
  `bin/walklog.rs`: the table oracle over `xz --list -vv --robot`, the byte
  sweep against `xz -dc`, the walk's fetch policies and the request sequence
  derived from a finished table, and the binaries running them, the corpus
  pass over real files among them; a member of its own, since the library's
  tests and binaries both reach it and it shells out to `xz`, which no `pgdt`
  crate depends on (D265).

## The `xz-seek` CLI

The `xz-seek` binary: a positioned range read over an `.xz` file on the
command line, its flags following `xz`'s, its sidecar seek table and its exit
statuses ([`decisions/xz.md`](decisions/xz.md), "D259"–"D264").

- **pgdt-xz-seek-cli** — `main.rs`, `cli.rs`, `size.rs`, `plan.rs`,
  `report.rs`, `sidecar.rs`: the command line and its size grammar, the
  budget and worker plan, what is reported and the status it exits with, and
  the sidecar's envelope; a member of its own, unpublished and outside the
  release, which no crate depends on.

## What reached the user

What a session wrote to the user and Claude Code showed them a paraphrase of,
found while the session still holds the original.

- **scripts** — `condensed.py`: the `grilling` skill's `Stop` hook over the turn
  that is ending, and a scan of recent transcripts saying whether its trace is
  still left; a top-level script, since a hook and a hand run both start it.

## The record held to the code

Each register against the code markers carrying its detail, every citation
resolved, and the record's caps and growth
([`../process.md`](../process.md), "Repointing").

- **scripts** — `citations.py`, `deficiencies.py`, `upstream.py`,
  `seam_register.py`, `pg_refuses.py`, `timescaledb_invariants.py`,
  `xz_invariants.py`,
  `major_differences.py`, `repoint.py`, `source_dirs.py`: a reconciler a
  register, and the caps, and the register of the upstream checkouts the
  record and the scripts name by variable; read from outside, every crate's
  sources and docs alike.

## The code's shape

The code read against its size, its concept map, its module edges and its
crate graph ([`../process.md`](../process.md), "Seams";
[`decisions.md`](decisions.md), "D27", "D68", "D106").

- **scripts** — `file_limits.py`, `concepts.py`, `module_graph.py`,
  `script_references.py`, `layering.py`, `unsafe_free.py`: the limits, stated
  once; this map held to the tree; every module edge one way, off
  rust-analyzer and, for the scripts, off Python's `ast`; each crate's
  dependencies, what an embedder may name, and each root's stance on
  `unsafe`; and the graph of `pgdt-xz-seek`'s unsafe-free build, every crate
  in it forbidding or denying `unsafe` (D268).

## The round's check

Every check a round ends on, run once, logged whole and summarized short, the
tree it tested stamped beside it ([`decisions.md`](decisions.md), "D110").

- **scripts** — `check.py`: `mise run check`, and the suite the release
  image runs; `run_output.py`: where this machine writes its logs, the round's
  and the harness's alike.

## The release

The image `pgdt` is built in, the archives built there and published, and the
window its Debian pin must sit in ([`decisions.md`](decisions.md), "D104",
"D109", "D110"; [`release-invariants.md`](release-invariants.md)).

- **scripts** — `release.py`, `release_ci.py`, `release_container.py`,
  `rpm.py`, `debian_window.py`, `memory_limits.py`, `container_runtime.py`: the image,
  the builds and the suite run in it; what the two release workflows do with
  them; the container image the archives are published as (D171); the RPM a
  user builds of a published release, which no release holds; the pin
  against the window; the limit a build runs under, the host's memory, what
  a container is killed before (D329) and what its counters say was killed in
  it (RT9); and the runtime every container is
  started with, what it is, what a run on it is given and whether it honours
  a cpuset; the last two sit
  beneath the check, the apparatus and the generators, which read them too.

## The apparatus

What a reading is taken under: the memory-limited container, where everything
is on this machine, the machine's state, its background work stopped for a
sitting, the contention a reading is refused over, and what is refused before
the first reading ([`measurements.md`](measurements.md), "The apparatus").

- **scripts** — `contained.py`, `machine_setup.py`, `pgdt_elevate.py`,
  `measurement/config.py`, `measurement/host.py`,
  `measurement/machine_state.py`, `measurement/quieting.py`,
  `measurement/contention.py`, `measurement/preflight.py`: the container, and
  the hook refusing a reading or a cargo build outside one, a top-level
  script, since a hand run, a hook and the recipes run through it as the
  harness does; the changes a machine needs outside the repository
  one beside it, run by a person; the harness's only work as root, named
  actions of a top-level script on the standard library alone, since a
  root-owned copy of it is installed outside the checkout; the rest the
  bottom of the harness's package, but the preflight, above its builds, whose
  image it checks.

## A reading

What a timed run printed, read, and the numbers a table prints of it.

- **scripts** — `measurement/parsing.py`, `measurement/formatting.py`:
  `time`, the resident-set wrapper, the instruction counter, an instrument
  build's report, the OOM killer and criterion read; medians and spreads in
  the document's units.

## The register's inputs

Each file a figure reads: generated, stamped, staged where its regime reads
it, and compared across two revisions when a generator changes
([`measurements.md`](measurements.md), "The apparatus").

- **scripts** — `measurement/inputs.py`, `measurement/staging.py`,
  `measurement/verify_additive.py`, `generate_perf_data.py`,
  `generate_block_count_bench.py`, `generate_dynamic_filter_bench.py`,
  `generate_insert_run_bench.py`, `generate_large_object_bench.py`,
  `generate_long_lines.py`, `generate_pruning_bench.py`,
  `generate_repeated_rows.py`, `generate_split_tables.py`, `generate_xz_input.py`,
  `generate_gzip_input.py`, `generate_frame_input.py`, `generate_archive_input.py`,
  `generate_xzseek_bench.py`: the generators
  top-level scripts, a hand run and a crate's tests running them as the
  harness does, the last copying a fixture out of `pgdt-xz-seek`'s bench
  corpus, whose recipe is the fixtures crate's, and the archives' starting a
  PostgreSQL server for `pg_dump` to write them over.

## The memory model

The library's memory charge, modelled from its constants: what a budget
affords, what each reader, pool, block and gzip, zstd or lz4 first pass holds,
and the bands a reading refutes it by ([`decisions.md`](decisions.md), "I/O,
memory and parallelism").

- **scripts** — `measurement/memory_model.py`, `measurement/gzip_charge.py`,
  `measurement/frame_charge.py`.

## The harness's builds

Each binary a figure times, built in the release image once a sitting and asked
which it is before it is timed, the gate's twin beside the shipped build, and
the shipped build of another commit, made from a checkout of it.

- **scripts** — `measurement/builds/`, `measurement/gating.py`: the image
  and its build the release script's, imported, never transcribed.

## The figures

What a figure runs and borrows, its declaration, and how it is taken and
rendered: one figure, one table ([`measurements.md`](measurements.md), "The
apparatus").

- **scripts** — `measurement/runspec.py`, `measurement/shapes.py`,
  `measurement/borrowing.py`, `measurement/figures/`: a timed command, a
  borrowed reading and a subtraction; every named shape's in-container shell,
  held to the harness's rules; what a re-take drags with it; the register in
  run order; and a module a family, bound to its id in `figures.runners`.
  A family spans the package's layering — its shapes below the session, its
  declaration below the session and the stager, which read it by id, its
  dry-run stand-in and the cache its legs read built ahead of them declared
  there, its taking and rendering above both.

## The session

A sitting run: every timed command, the sweeps interleaving them, and what it
keeps of each run.

- **scripts** — `measurement/timing.py`: readings, resident sets,
  instruction counts and kills, kept for the families above it to render.

## Staleness

Which figures a change has invalidated, and what excuses a commit that touched
a figure's paths and moved no reading ([`measurements.md`](measurements.md), "A
stale figure does not oblige a sweep").

- **scripts** — `measurement/staleness/`, `measurement/git.py`,
  `acknowledged.py`: each figure's declared paths against what git says
  changed, the document's markers, the sections outside the register; the
  acknowledgement register a top-level script, so an entry stales no figure,
  `session-drift` declaring the package.

## A sitting's record

A sitting emitted into [`measurements.md`](measurements.md), re-rendered from
its raw readings, the register reconciled against the document, two sittings
differenced, and two builds in one sitting set side by side.

- **scripts** — `measurement/emit.py`, `measurement/replay.py`,
  `measurement/check.py`, `measurement/consumers.py`, `measurement/drift.py`,
  `measurement/separation.py`: the stamp and each figure's section,
  `--render`, `--check`, who repeats a figure, `--drift`, and `--baseline`'s
  sitting read by `--separation`.

## Instruments outside the register

What is not a figure: a profile, a heap recording, a callgrind count, a slot
count, a placement reading and the koji run printed rather than run, a placement
reading's events joined to the probe's laps, a change's instructions counted against
its parent, and a two-build sitting's separated cells counted on its two builds ([`roadmap.md`](roadmap.md), "Attribution is introspective; only
the gate is blind"; [`decisions.md`](decisions.md), "D108").

- **scripts** — `measurement/recipes/`, `measurement/placement.py`,
  `measurement/count_pair.py`, `measurement/cell_count.py`.

## The harness's command line

`measure.py`'s flags, each dispatched to the package beside it.

- **scripts** — `measure.py`: the package's root holds its doc alone.
