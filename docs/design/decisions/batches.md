# Batches, streams and the leader

Part of the decision register, [`../decisions.md`](../decisions.md), whose rules are `docs/process.md`, "The decision
register"; an entry is cited by its `D<k>` against that index. From mapped blocks to Arrow batches: zero-copy views and
the span that bounds them, the two passes and the seam between them, the partitioned replay, the dynamic filters a
DataFusion plan hands a scan, and the three value modes for what a type cannot hold. `pgdt-query`'s `stream`, `batch`
and `plan`.

### D46 Zero-copy views are top-level `Utf8View` only, and `max_source_span` alone bounds a batch in flight's pins
Every arm but a top-level `Utf8View` copies, and a batch's views pin the chunks they point into, so `max_source_span` is
the one bound on what a batch in flight pins, an emitted one keeping its chunks for its consumer (`KD171`): `max_rows`
and `max_bytes` count selected rows, which a filter makes sparse. A source retaining by partition is charged no span
(`RetainedUnit`), unsound where a query's piece spans several parcels (`KD23`). Rejected: compacting views past a
selectivity threshold; charging the span only where a file's pallets hold several parcels, a held batch pinning its
span's parcels whatever the pallets. Evidence: `parallel-peak-rss`.

### D141 A long value is decoded once beside its line: a `bytea` into its column, an escaped text as its own block
A `bytea` is decoded from its field as `Unescaped` reads it, straight into its column's one buffer, and a strict parse
checks one holding none of it; an escaped text past Arrow's largest view block is handed to its column as that block. So
a long `bytea` or escaped text read from a held line has one decoded copy beside the line. Rejected: Arrow's
`BinaryBuilder`, which cannot reserve once built nor abandon a value written in pieces, so a decode into it stages a copy
or grows by doubling; `BinaryView` for `bytea`, a type the floor does not yield (D38); a block per escaped text of any
length, fragmenting a batch's buffers. A batch's buffer growing past a value is its span's, which the replay is charged
(D84). Code: `batch/bytea.rs`, `batch/chunks.rs` (`OWN_BLOCK_PAST`), `value/bytea.rs` (`decode_bytea_into`). Evidence:
`tests/decoded_copies.rs`.

### D153 A nested value is decoded into its builders as the output grammars' walk reads it, its tier tested by a walk of its own
A query's batch reads an array, record, range, multirange or `int2vector` field by `decode_*`'s grammar walked over its
text, or off its bytes unescaped as read, each part appended to its builder as handed over. A tier test (D98) walks it
first, testing each leaf as read, as the census's does. A refused field's parts stay, the refusal ending the query. Why:
a query holds its line and one decoded copy (D141); a tested container grows as long as any. Rejected: `decode_*`'s
elements, a `Cow` and its text an element; unescaping the field first; finding a stretch's end ahead of reading it;
builders of our own for every leaf type, truncating a refused or nulled field's parts, so one walk could test and
decode. Code: `batch/builder.rs` (`append_walked`), `nested/output/walk.rs`, `unrepresentable.rs` (`tier_walked`).
Evidence: `tests/decoded_copies.rs`, `batch/tests.rs`.

### D154 A decode factor is what a column's reserved builders and walk hold per text byte; a query's, its largest
A nested value past its chunk term is a batch of its own, decoded into builders reserved at each buffer's own density;
its column's factor sums the reservations beside what its walk holds, and a query's is the largest beside its terms' key
factors (D152). Why: a buffer doubling past its chunk term holds its outgrown one; a reservation is committed whole, as
the held line is. Rejected: doubling, a batch's (D141); every factor doubled; the densest buffer alone (another
doubles); the largest charged, the unwritten rest free (aborting past admission under a strict overcommit or an
address-space limit); counting parts first to reserve exactly (a second read); summing the two kinds; a factor per type
in pgdt-codec; reserving builders already holding rows, not cutting before the value: arrow's builders reserve only as
built, so growing one copies its rows. Code: `batch/builder/factor.rs`, `RowBatcher::cuts_before`, `ReplayPlan::factor`.
Evidence: `factor/tests.rs`, `tests/decoded_copies.rs`.

### D159 A query's drawn line ends its batch, and a replay returns every draw before it yields
A replay draws a line held past its chunk term as a parse does (D158), charged its bytes and its query's factor of them
(D154). The line's row ends its batch, and every draw is returned before a batch is yielded, a cut before the row
drawing again. Why: a batch holds the line until it is emitted, and a stream held back at a yield, as a merge in file
order holds one, must hold nothing an earlier line waits on; what a plan holds past it is its pool's (UF5). Rejected:
returning it at the next chunk, which the batch outlives, or as its copy's last reference drops, which a plan holding
the batch for later rows deadlocks; one draw for a batch's lines, whose give-up drops decoded rows; cutting only under
a limited ledger, batches varying with the allowance. Code: `stream/replay.rs`, `RowBatcher::holds_drawn_line`.
Evidence: `tests/ledger.rs`.

### D84 The batch span is carved with the readers, at its floor, and spent before the count is cut
`max_source_span` is a ceiling: a replay's carve holds it beside each reader's charge (`ArrangementRequest::span`), the
count solved at its floor, the read chunk (`ReadOptions::chunk_size_bytes`, the unit a batch pins) or a span stated
below it, the budget rising toward the stated span at that count within the cap and the margin; the replay derives the
span it charges from that budget and its count (`BatchSpan::derived`), never below the floor. A lone reader's is derived
over a plain dump alone, whole over any other source (`KD220`): a gzip dump of many tables read slower narrowed. A
source retaining by the partition carves none. Rejected: a third flag (`roadmap.md`, "Two tunables fit pgdt to
hardware"); the stated span on each reader's cost, cutting the count first; the floor alone, under every allowance; a
`WorkerMemory` term (D4); a floor above the read chunk, no figure behind it. Reopens: a floored span measurably
slower; that gzip cost's cause found. Evidence: `parallel-scan-throughput`, `arrangement/tests.rs`.

### D48 Mapping and replay are separate passes, and `splice` owns the seam
A mapping pass settles a table's blocks and yields no row; replay reads them again, so the map is never behind the rows
and a `ResumeToken` points inside mapped territory. A segment is spliced by extending the *preceding* span, so a blank
line stays with the span before it across a stop. A cold query's pass (`Table::settle`) takes the extent and schema mode
it reads under as arguments. Rejected: a start floor on `Builder`, which made assembly visible in the map; the pass
taking the `QueryOptions` it is planned under, its `Table` planned under others anyway (Strings then Typed refuses,
D35); a value for those two alone.

### D49 One target per query, the early stop conservative, and `ResumeToken` opaque, fingerprinting the query
A `TableSelector` narrows to one `TableName` before replay or `AmbiguousTable`; `target_settled` vetoes a stop on a
partition root (I2) or any `\connect`. A conflict past the stop is unseen (`KD6`). The token's filter is folded by
exhaustive match, operator then operand then children, so an added operator is a compile error where the stamp is taken
rather than a `Hash` derived onto the public predicate types; the batching knobs, `postgres_invalid_values` and
`use_statistics` stay out, no skipped group holding a resumed row.

### D131 A table reads its blocks and every descendant's, projected to its columns; a parent's cold pass runs to the end
`Table` holds its blocks and those of each table `parents` and `partition_of` reach below it, each resolved under its own
DDL and projected by name to the table's columns: its own blocks' set, or with none, the declared columns its first
descendant's block names, every block naming the same of them; a filter or projection naming a descendant's own column
refuses. A table is listed where a block holds its rows or a descendant's. Rejected: one column set across descendants
(a child's own column refusing its parent); listing every declared table (a schema-only dump's reading empty); a cold
pass stopping at the last descendant's block (one may hold none). Code: `dump/descendants.rs`. Evidence:
`tests/descendants.rs` (D130).

### D132 Whose rows a table holds is chosen per read and stated per dump; a cold pass learns no mode
`Table` holds every block either mode reads and each mode's refusal, and `QueryOptions::inheritance` chooses at each
read, so a cold pass settles a parent with its descendants whatever the mode. Read alone, a partitioned table reads none
(I93), under the columns of its descendants' blocks, or with none, of its root's blocks. The provider takes the
mode per dump, as its other modes, its catalog listing a table by what its schema refuses at registration. Rejected: the
pass learning the mode (a `Table` bound to one, unlike a complete map's); `SET pgdump.inheritance` (listed at
registration; two registrations read both modes); the declared columns for an empty read (a generated column no block
names). Code: `dump.rs` (`Table::read`). Evidence: `tests/descendants.rs`, `pgdt`'s `tests/descendants.rs`.

### D134 A compressed chunk refuses wherever the DDL's walk reaches it; a chunk's cold pass runs to the end
A read refuses for each chunk the catalog marks compressed among the table and the descendants the DDL declares, so a
chunk the file lacks, which a restore lacks too, refuses nothing. In a TimescaleDB database a cold pass settling a table
with an ancestor runs to the end, any such table possibly a chunk (TS1) whose catalog blocks follow it. Rejected: the
catalog's own chunk list (a dump excluding the chunks refusing over rows its restore lacks); a chunk's pass stopping at
its block on `pg_dump`'s name order (any other file, or a chunk's schema sorting first, reading compressed rows short,
silently); a cold chunk read refused (its remedy reads as far); every table of the database to the end (a plain
table's cold read whole); a finding on a `hypercore` chunk's run an `INSERT` set doubles (its rows reading as
ones inserted after compression, TS5, and refused anyway). Code: `dump/hypertables.rs` (`Verdict`), `dump/settle.rs`
(`reads_descendants`, `KD161`). Evidence: `tests/timescaledb.rs`.

### D135 A hypertable's findings are the file's diagnostics and each read's notes both
A root's own rows, absent chunks and an unreadable catalog are properties of the file (D19), what `pgdt info` and a
dump's drain hear, and each is also a `Warning` `PlanNote` on a read it bears on, so `pgdt query`, which prints of the
file's findings only its cache's identity (D21), says it where the answer differs from the server's; `ReadAsNull` is the
precedent. One function counts each for both. Rejected: per read only (`pgdt info` silent); `pgdt query` printing the
file's findings, every hypertable's, and none on a cold partial map; an unreadable catalog's note on a hypertable read
alone, its answer its root's rows either way. Code: `dump/hypertables.rs` (`Verdict::notes`), `timescaledb/findings.rs`.
Evidence: `tests/timescaledb.rs`.

### D136 What refuses a read is one finding of the file per root or hypertable, and no read's note
A partition root its partitions' rows are written through, and a hypertable with compressed chunks the file holds, are
each one `Warning` finding (D19), derived in the model by what the query layer's refusals read, so `pgdt info --json`
and a dump's drain name a root's leaf partitions where every block's TOC entry names one, and each compressed chunk the
DDL declares, or any the catalog names, no DDL held. No plan note: the read refuses, its error saying why, where D135's
notes are for a read that succeeds unlike the server's. Rejected: a clause on each parent's line in `pgdt info` (no leaf
named, and `info` reaching the query layer's rules); a finding per refusing table. Code: `span.rs`
(`DumpIndex::through_roots`), `timescaledb/findings.rs` (`compressed_chunks`), `dump/descendants.rs`. Evidence:
`tests/descendants.rs`, `tests/timescaledb.rs`.

### D178 The partition-order finding is `pg_dump`'s, keyed on its comments, its plain run told by its columns
A partition a plain `--inserts` run writes through its root in another column order is one `Warning` finding (D19),
saying `pg_dump` listed its values in the partition's order (I101) where a read takes them in the root's, as a restore
does. It is raised only for a run under a `-- load via partition root` marker and a `TABLE DATA` entry naming the
partition, so the file is `pg_dump`'s, and there a run whose columns are the root's in the root's order is one naming
none, `--column-inserts` naming the partition's own (I101). Rejected: recording per run whether a statement named no
columns (a cache-format bump), whose only reader is a `pg_dump` file with its statements rewritten to name the root's
columns, warned of though read right; a message claiming only the order, the finding's point being `pg_dump`'s. Code:
`span.rs` (`DumpIndex::reordered_partitions`). Evidence: I101, `tests/descendants.rs`.

### D137 TimescaleDB is read from its Apache source alone, its catalog by column name at any release; no chunk is decoded
pgdt's TimescaleDB code is written from its Apache-licensed `src/` and `sql/`, its docs and the generator's dumps, never
`tsl/`: a later clean-room decoder needs that held from the start. The catalog is read by column name at any release,
its recipe chosen by release or shape (TS3), so a release keeping what pgdt reads needs no pgdt release and one lacking
it refuses its hypertables. Rejected: refusing a release past the newest pin; plain inheritance with a warning over an
unreadable catalog; detection without the catalog (`compressed_data` columns); decoding chunks in tree (Timescale
License codecs, US 10,936,562) or never; `--no-timescaledb`, nothing to switch off. Reopens: `roadmap.md`'s Future item
"Compressed TimescaleDB chunks, decoded from a clean room". Code: `timescaledb/version.rs`, `dump/hypertables.rs`.
Evidence: TS2, TS3.

### D51 A segment's offsets are search bounds, and a resync is a real read
Sub-streams are contiguous byte-balanced runs cut through blocks in file order, so concatenating them *is* the serial
replay. A cut's offsets are search bounds, a row straddling one belonging to the earlier piece, and a piece resyncs by a
real read to a line start, never handing the scanner a mid-row byte, since a value can end in `\.` (I7 covers line
starts). Rejected: cutting at block boundaries, sparing a declared ordering its proof across them
(`summary::partition_orders`) at every table's balance.

### D185 A replay enters an `INSERT` run at its first statement or a checkpoint, its written rows copied into its batch
A run's piece owns the tuples starting in its search bounds (D51), entered at its first `INSERT INTO` under its tag's
setting and its address's line (D179, D180) or at the last checkpoint before its first tuple, the head read from the
source, the tuples between passed by. A cut's inner bounds move on to a checkpoint, a group starts on one (D181), and a
token resumes at the one before its offset. A written row lies in no read chunk, so is copied. A field PostgreSQL
refuses to assign fails a typed read of it, in every value mode, as its statement closes (D183), its piece reading
on to that close; a strings read reads it verbatim. Why: a checkpoint is where the lexer's state is known. Rejected: a
cut at an LF as a block's (D51), a literal holding one; a run read whole where a block is cut, a long run on one
reader; a refused field valued under `ignore`, as no server values it. Code: `replay`, `Segment::owns`,
`on_checkpoints`, `RowBatcher::push_written_row`. Evidence: `tests/run_reads.rs`, `tests/dynamic_filter.rs`.

### D52 The worker is fused, a block's pieces fold as they finish, and the earliest failing piece is the error
A mapping pass's piece on a worker reads its range and parses each read on a thread it keeps (D281), `scan_piece` doing
no I/O; a replay's sub-stream parses each read on one too. Rejected: decode and parse pools over a channel (the ratio is
the command's); cross-block pipelining. **A block's pieces tile it before any is read**, each finishing the line over
its limit and the next entered past it, so one is cut as another folds, up to the width out, one whose own rows are read
past it (D340). An `INSERT` run's fold is this one (D199). Rejected: a window drained before the next. Pieces fold in
file order, what each met before its error, and a line the file's end closes is told by its piece and judged by the
leader, so a damaged file is refused as serially (I91). A failure only reading finds is the lowest-indexed failed
sub-stream's, after the rows before it; a resolution refusal comes from the plan (D54). Across a DataFusion query's
partitions the first refusal wins, each true; rejected: ordering them.

### D340 A piece counts against the width until its own rows are read, over a source cut at its pallets
Its last line ends in a parcel its neighbour decodes, so with only that line left it frees its reader for another, one
at most past the width. Its reads end at its limit, none waiting there with rows of its own unscanned. Waiting, it holds
no parcel or decoder, so no reader's charge: its line, billed once a pass (`WorkerMemory::carrying`), a decode drawn for
(D348). The ledger, its terms the width's, told, credits the first park nothing and asks one more, or a line alone would
be admitted beside a reader (D163). Why: one reader always waited, two decoding as one. Rejected: one piece more out
always, a worker past the count; every piece so freed, a slow one stopping no cut; a reader fewer than stated, for a
billed parcel; that line finished by the fold, a second path; the source saying which reader waits, a method on it. A
plain piece waits for no tail, a framed entry's reads rows there (`KD252`). Code: `run_region`, `OwnReads`,
`Ledger::past_the_count`. Evidence: `interior/tests.rs`, `ledger/tests.rs`.

### D348 A piece past its own rows draws on the run's ledger for a decode it makes there, with its line
The piece past the width (D340) has no reader's charge, so a parcel it finds neither in memory nor being decoded is a
decode none bills. It asks before each read (`Partitioning::decoded`), keeping what it finds, and otherwise draws for a
parcel and its decoder until it ends: one charge with its line, under that line's key (`Holder::hold_beside`), so an
earlier line has both given up (D157) and parks the readers after it (D163). The floor bounds the line alone, being past
a reader's term, which holds a decode (D161). A line given up is read again under that draw too. Rejected: the decode
billed in every run, most making none; a draw keyed apart, the two lines' readers waiting on each other; a reader's
seat, which a fold waiting on this piece may hold; waiting for a neighbour to decode it, which may have gone by. An open
stream's is its pass's one decode behind (D344), so its advice has none. Code: `PastOwn`, `draw_past_own`. Evidence:
`interior/tests/past_own.rs`, `parcels_alive.rs`, `first_pass/tests/ahead.rs`.

### D341 A block is widened by one piece a fold, entered at the width where its end is stated, or left to its reader
A block or run whose end nothing states is entered one piece wide, each folded letting out one more, to the pass's width
(`Laps::width`), so at most one more is out past its end than folded. One whose map or entry states its end is entered
at the width and cut no further (`Region::end`); one ending in the chunk its start was read in is that reader's, found
by a search (I7), a run's by lexing or its source's end, a miss costing a read. Why: only reading finds an end, and each
reader past it reads a piece. The way up is the first lap, set aside by the climb (D202), and no reader parks for it
(D162), so the ledger hears of the piece past the width (D340) only past the count. Rejected: doubling, 24 out by a
fifth piece; siblings stopped at the terminator, a chunk each read by then; each width a lap, its pieces cut at another;
the leader's chunk handed to a piece, a parcel no charge bills. Code: `width.rs`, `run_region`, `block_ends_in_hand`,
`run_ends_in_hand`. Evidence: `tests/short_blocks.rs`, `tests/stated_end.rs`.

### D199 A run is offered whole at its start, read alone until a statement keeps its layout, then folded as a block is
A mapping pass offers an `INSERT` run to the interior split at its `RunStart`, a listed one's too (D302), but a
TimescaleDB catalog's (D133), one of no statement (D174) or one ending in the chunk in hand (D341), and a block's fold
reads it (D52). The leader reads a piece alone, recorded as the serial read, until a tuple opens the run's recorder, a
worker alone until a statement keeps a layout (`RunEntry::guesses`); then one cut with none out is entered exactly, any
other guessed over the last exit. A guess refuted as it is folded is read again exactly beside those out, on whose draws
it may wait (D157), past the width only once one frees a reader. Why: a guess needs a kept layout (D196), a piece
recorded apart an opened recorder (D197). Rejected: a run handed off mid-way (a line's events not all out; a test on
each tuple); a window of pieces settled once drained, its readers idle at its end. Code: `interior/run.rs`, `Pieces`,
`forward.rs`, `backfill/run.rs`. Evidence: `tests/run_split.rs`, `first_pass_ahead.rs`.

### D93 A dynamic filter's rows are evaluated only under `pgdump.dynamic_filter_rows`, off by default; its state is read at each group entered and each chunk
Off still prunes groups, cuts the sub-streams and stops a sorted block; the setting states intent, which "Two tunables"
does not refuse, and is the one way to the unclustered join's win. On, rows are evaluated in every block, less the
bounds an `IN` beside them implies outside any `Not`. The state is read at each group entered and each chunk. Rejected:
on by default (`dynamic-filter-join`'s costing row); DataFusion's flag as the switch (pruning goes with it); evaluating
only where statistics delimit groups (`KD33`'s tail); reading per row, per batch or at group entry alone; ceasing where
nothing is rejected (an explicit request, D77); dropping a static filter's implied bounds, which raise. Reopens: that
row's rows leg within its on leg's spreads (`KD55`); the per-chunk check priced.

### D95 A dynamic filter enters by `TablePartitions::under` alone, and the byte cut is made once per handle, at the first poll
A replay may drop any row a state it read rejects, so the filter is no `QueryOptions` field: the one entry point that
never resumes takes it (D77's reasoning). Planning stays at `scan()`; the first sub-stream polled cuts them all over the
groups the static filter and the state then keep, so D51's balance holds over what is read, at the plan's count; the
planned cut stands where nothing is ruled out or an order would be lost (`KD53`). Rejected: the cut held by
`TablePartitions`, outliving the filter a reset discards; the count re-planned (read at planning); a partition reading
its filter through the plan node, whose clones a reset node shares; seeking the scanner in place at a skip. Code:
`stream::DynamicPartitions`.

### D98 The typed mode nulls what its front end cannot hold, tested before decode where the block's count says it holds one
Under `UnrepresentableMode::Null` a value past the tiers the query's semantics cannot hold — the format spec's under
PostgreSQL's, the calendar's too under DataFusion's — is NULL to the batch, every filter leaf and statistics (D97); a
nested value holding one is NULL whole. It is tested lexically (D96) before decoding, only in a column whose block
counts one or carries no count. Rejected: nulling what fails to decode (an engine-tier value decodes; unparsable text
must still refuse); a tier option beside the semantics, two fields for one fact; testing every block. Reopens: another
front end, with semantics of its own; `arrow-cast` displaying past `chrono` (`upstream.md`, "UF2"). Code:
`UnrepresentableRead`.

### D99 The refuse mode refuses at planning, per materialized column, from the map's count over every block
Under `UnrepresentableMode::Refuse` a plan refuses the first column it materializes — projects, or hands DataFusion —
whose blocks count a value in the tiers its semantics cannot hold (D96, D98), before a row is read: over every block,
not the groups a filter keeps, which survive by statistics, and statistics never change an answer. A column only a
filter the library answers reads is not materialized, and compares every value in PostgreSQL's order (D56), so no read
refuses one. Rejected: refusing where a read reaches one (timing decides); over the kept groups; a read-time refusal
beside it, the count being exact (D96). Code: `stream::replay::plan::materialized_unrepresentable`. Evidence:
`a_selected_special_value_still_cannot_be_materialized`.

### D100 The untyped mode widens a column per table from the map's count, and compares it in each semantics
Under `UnrepresentableMode::Text` a column whose blocks count, over every one, a value in the tiers its semantics cannot
hold (D98) is `Utf8View`, settled once per table as the census is (D43). It compares in its widening's semantics alone:
in PostgreSQL's by its declared plan (D56), so `pgdt --where` keeps its order; in DataFusion's bytewise, so a pushed
filter stays `Exact` (D88); a key asked in the other is `None`. Rejected: text everywhere (an unmapped column's
refusals); per block (two blocks of one table typed apart); the declared plan in both semantics. Code:
`resolve::read_as_text`, `TableColumns`. Evidence: `the_untyped_mode_compares_its_text_column_in_each_semantics_order`.

### D103 The value modes are one option each for every column, fixed where a dump is opened, apart from the schema mode
`QueryOptions::unrepresentable` and `::postgres_invalid_values` are each one option for every column, on every surface
(a `pgdt query` flag, `PgDumpOptions`, a `pgdump.*` table option, a shell suffix), fixed where a dump is opened: the
text mode changes a schema at `PgDumpTable::build`. The invalid-values mode is a parse's too. An ignoring parse records
per column what it went past and keeps no statistic a read could contradict, so a `Default` parse tracking such a column
fails over the cache; `Strict`, a parse's alone, re-reads each block not marked checked: a verdict is the dump's, not
the gathering run's. Rejected: a record per block; a `SET`-able setting; a third `SchemaMode`; recording the mode;
refusing such a cache (D20); `Strict` trusting the record. Defaults: `Null` (D38); `Default`, as a restore.

### D186 The restoring-major floor is a supported major per dump, the oldest meaning none, settled per read
`QueryOptions::restoring_major_floor` (`MajorFloor`) is the oldest major a dump is restored on, a supported major's
number, `OLDEST` the default and no floor, stated on D103's surfaces and fixed where a dump is opened. **It yields to
D282** where they differ: a set of majors, its floor and its oldest default are `KD224`'s, which P46 replaces with one
major. The map is neutral to it, a read settling a table's refusals by its floor (`MajorFloor::reading`). Why: the
major is the reader's to name, and one cache serves every floor (D177). Rejected: an optional floor, a second spelling
of the oldest major; a major past the newest, whose readings no build knows; a `\v`-only switch; the floor in the
resume fingerprint, a read under another refusing at its plan or reading the same rows.
Code: `options.rs` (`MajorFloor`), `dump/descendants.rs` (`Refusals`). Evidence:
`a_vertical_tab_run_reads_under_a_floor_of_17`.

### D282 A dump is read as its server's major reads it, the newest supported where that is unknown or newer
A dump is read as a restore on its server's major reads it, the major of its header's `Dumped from database version`,
unless the reader names another supported major: one major, never a set. A dump stating no server version, or dumped
from one past `MajorFloor::NEWEST`, is read as the newest supported major reads it, with no refusal and no warning.
Why: a field is that server's `*_out`'s, so its own `*_in` is the reading that gives it its meaning; and a new major
changes few spellings, so refusing its dumps would bar every one until a release learns it. Rejected: a set of majors,
every supported one or those from a floor, a spelling read where they agree (D186, `KD224`); the `pg_dump` major, which
wrote the statements and not the fields; refusing a major past the newest, or warning on one. Reopens: a major whose
dump parses and means otherwise, which walking the invariants at it finds (P49, `KD223`). Code: `map/toc.rs`
(`version_header_field`) records the versions; the rest is unbuilt (P46, `KD224`).

### D119 A projection is the request's names, each once, in its order; the CLI repeats `--column`
A projection resolves each name against the table's columns, then its block's as a predicate's column does, emitting
them in the order asked; one asked twice is refused on the request (`QueryOptions::validate`) and one the table lacks
when the read is planned, before a row is replayed, so an embedder and `pgdt` refuse alike. Rejected: a repeat kept, as
SQL's select list keeps one (a field feeds one built column, and a batch would carry two fields of one name); `--columns
a,b`, a column name being free to hold a comma, so a list would invent a quoting grammar; `--columns ''` for none,
`--no-columns` saying it. Code: `QueryOptions::validate`, `project`. Evidence: `crates/pgdt-query/tests/projection.rs`.
