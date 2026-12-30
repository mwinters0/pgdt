# The file map and the preamble

Part of the decision register, [`../decisions.md`](../decisions.md), whose rules are `docs/process.md`, "The decision
register"; an entry is cited by its `D<k>` against that index. The file map and the preamble: how a dump is tiled into
spans, what the TOC comments contribute, how `DumpIndex` keeps each fact once, and what the census and the
unrepresentable count record for a typed query to read back. `pgdt-dump`'s `map`, `preamble` and `ddl`, and the model's
`DumpIndex`.

### D30 A span is classified by the grammar; the TOC anchors and enriches, never required
A span is classified by the statement grammar and the TOC comment is enrichment: TOC-driven segmentation is unsound on
non-`pg_dump` input and a dollar-quoted body can hold a TOC-shaped line (I3), so a TOC block anchors a span where one
exists and the grammar closes every statement without one. A tiling hole is `TilingBroken`, never a refusal. The
preamble prepass (byte 0 to the first `COPY` block's or `INSERT` run's TOC comment or start, I1) runs ahead of either
mapping entry point's pass unless the cache holds it, so a scan stopped anywhere past it, its first chunk included,
still states the first database's DDL. Span text is sliced from the file after building, never accumulated, and `Data`
spans store none. Evidence: `preamble-prepass`.

### D31 `Span::toc` is "belongs to", vetoed after classification; boundary rules that read as bugs
Follow-ons inherit `governing_toc` (else coverage reads half on healthy input) and `toc_owned` counts objects; `Framing`
vetoes after the transition that seeded the inheritance, and `Connect` is never seeded. The boundary predicate refuses
`"Data for "` and accepts `"Statistics for "`, which matters under `--disable-triggers` (I31). A blank line does not
close a pending comment (`_printTocEntry` writes `--\n\n`); `scan_preamble` retreats to `pending_comment_start()` rather
than guessing the comment's kind.

### D33 Bulk regions are one span kind; the scanner skips large objects and reads `INSERT` runs
Only a block has inner offsets; a data span absorbs the TOC comment pending at its start (`KD1` where none is). A
large-object region, a bare `BEGIN;`/`COMMIT;` pair, is skipped unread at the scanner (I12). An `INSERT` run is read
there: opened by a line `INSERT INTO <table>` where no statement is in flight, each line handed to the tuple reader,
whose lexer is the run's; it ends between statements at a line not restating its table, or at D172's fallbacks. It is
a block of `RowSyntax::Insert`, its rows its tuples, its header the columns founded at its first tuple over what the
pass, holding the DDL from its database's first block or run, says its table declares.
Rejected: the map recognising runs (a second statement tracker, every reader taught a run apart); the scanner's lexer
fed a run's lines too (each line lexed twice, `KD9`); a run its own type. Code: `scan/run.rs`.
Evidence: `the_scanner_reads_an_insert_run_as_a_block`, `the_scanner_reads_every_fixture_s_runs_as_the_reader_reads_them`.

### D34 `DumpIndex` stores no fact twice but sortedness, `metadata`, `scanned_through`, roles, tablespaces, a block's row count, a follow-on's header and an archive's names and places; whole-file facts need `is_complete`
Every fact has one owner, `blocks()` and `metadata` views over `spans` (`metadata` computed once) and diagnostics never
persisted, but these: a catalog block's recorded rows (D133) and a gathered block's groups repeat its `row_count`,
`roles` and `tablespaces` what the TOC and statements name, a follow-on's header its entry's (D31), and an archive's
entries their spans' names and places (D303). Whole-file facts (roles, tablespaces, a reported schema) are believed only
once `is_complete`; a streamed schema commits over the blocks it replays, ungated (I2). Statistics sit in their block
behind an `Arc` (D168), a row group a byte range, so no piece needs a global row index. A back-fill keeps a block's
columns, and its size unless a stated size or bound it did not record moves it, a maximum it breaks at the size a gather
starts from re-reading it at the size its groups predict. Rejected: `SparseRowIndex`; padded `character` bounds and
entries; a back-fill dropping only re-read blocks' columns.

### D35 The census is type-blind, records both dimension bounds, and runs at the data level
The census (`CensusFold`) reads the leading brace run off still-escaped bytes in the model (I15, I25); min and max
depth, or `{1,2}` beside `{{1,2}}` resolves to a wrong `List`. A table any column of which is at the data level is
censused, and so is every block a query's pass maps: gating on a full scan left early blocks uncensused. The metadata
level records `None` and splits no field but under a strict parse, in a TimescaleDB catalog block (D133) or to check a
run's tuples (D193); a typed query re-reads such a table for itself, writing nothing, and a `Dump`'s plan refuses it.
Rejected: degrading to the DDL's `List`; a census-only level a user can reach; the census as a `Table`'s own step, which
a `Dump`'s would offer. Evidence: `statistics-gathering`, profiled.

### D96 The unrepresentable count rides the census, typed by the DDL, in two tiers, under a recorded calendar
Every census-taking read counts, per block and column, the values the declared type's typed pair (no census) cannot
hold: each leaf by its own type, lexically, only boundary years and an interval's long hour part by arithmetic; a nested
value once, in its worst leaf's tier — `format` past Arrow's spec, `engine` past `calendar_end` (RT21). Counts persist
(D74); a cache counted under another calendar is refused (D20). Rejected: a decode per field; a type-blind test (`text`
reading `infinity`); counting as a query reads (timing decides); one tier; counting a value the server refuses.
Evidence: `every_extreme_is_held_by_arrow_or_recorded`.

### D36 The preamble grammar dispatches on fixed keywords and never guesses
Unrecognized lines are ignored, so `--binary-upgrade` noise is free (I5, I6). `record_type` keys on name (I11); a
composite's field list is all-or-nothing, `record_out` being positional (I23); a `--create` dump's pre-`\connect`
segment is not a database (I9). The model keeps the dump's text (D74): a declared type as its words; a collation clause
verbatim, `None` meaning no clause it reads (I37); a name in one spelling, both sides of a lookup compared in it (I29);
`INHERITS` parents, `OF` type and a partition's bound as text (I86). Of what the DDL implies it keeps only `NOT NULL` (a
column's, whether inherited, and a domain's), whether a column is generated, a table's `CHECK`s and whether a domain
declares one, an enum's label completeness, a collation's `deterministic` (I42), a database's collation and encoding
(D301) and a base type's `typdelim`, `,` unstated (I22). Rejected: a name's parts dequoted (`"a.b".c` is `a."b.c"`);
references flattened in at the fold, which a later `ADD COLUMN` misses.

### D328 A plain file holding a dump that names no database by `\connect` beside another is refused, at its version header
A mapping pass keeps the segmenting `dump_metadata_from_spans` does as it recognizes each span (`Invocations`), and
refuses where a later dump's header pair (I9) still waits for its `\connect` when data arrives, or a `\connect` follows
data or a second pair with none ahead of it. Why: `pg_dump` and `pg_dumpall` write no such file (I9, I58), and nothing
in it names the database such a dump's blocks are of. Rejected: reading it as an unnamed database, which wants metadata
keyed by segment (`KD133`) and a selector for a database nothing names (`KD253`); refusing in
`dump_metadata_from_spans`, restated once per database, so a second dump's blocks under the first's name pass unseen;
walking the map at each block. Code: `ddl/metadata.rs` (`Invocations`), `forward.rs`. Evidence:
`a_dump_without_connect_beside_another_is_refused_at_its_header`,
`a_cold_query_answers_before_the_dump_without_connect_is_found`.

### D133 TimescaleDB's catalog rows are recorded as text on their own blocks, on the leader's loop, at every level
A `_timescaledb_catalog` block a conclusion reads keeps its rows as unescaped text (a field not UTF-8 as escaped) on its
`Block`, recorded by every mapping pass at every statistics level, never by an interior worker; what they conclude
is derived per database on read (`TimescaleDb::of`), never persisted. Detection is correctness, not presentation, so no
level skips it; one owner per fact (D34) puts the rows on the block whose span carries the database; a recipe change
then moves no cache byte. Rejected: a field on `DatabaseMetadata`, which is stated at a database's first block, before
its catalog's blocks; persisted conclusions, a second copy a recipe fix would strand; re-reading the blocks at need, a
second read of a source that may be fetched. Reopens: a catalog too large to hold resident. Evidence: `pgdt-mapping`'s
`tests/timescaledb.rs`.

### D140 A block's longest line is recorded in the map, its start and length, by every pass mapping it
A block's record keeps its longest data line (`LongestLine`): its start, from the block's data (D168), and its length as
I71 measures one, ending included, the earliest of the longest; a run's is its longest hold, what its read holds at a
line's end (D173). Every mapping pass records it at every level — the scanner measures each row, held or streamed
(D138), the interior's pieces fold theirs in file order. A fact of the dump's bytes, a mapped read's charge planned from
it; a back-fill holds it to the record as the row count. Rejected: persisting the charge, which moves with the build;
the data level only, free at the metadata level; `info`'s default listing, an offset beside `--detail`'s four; an
`Option<ScannedLine>` folded per row, where `Scanner` holds a row's length against the longest's; a run's from a tuple's
`(` alone, short of a line held whole; a read resumed at a `(` measured apart, the record over it by one line's head.
Evidence: `pgdt-mapping`'s `tests/longest_line.rs`, `runs/count-pair-33.26-20261112/`.

### D167 A block's identity is derived from its address, ordered in dump order, and never persisted
`BlockId` is what every site keying, matching or ordering a block holds: the replay plan's maps, a dynamic filter's,
`EarlyStop`, `InCopyResume`, the back-fill's loaded set, the partition-order edges and the through-root sorts. It is
derived wherever an address is held (`BlockAddress::id`), so the replay recognises a block by the header it scans, with
no lookup. Opaque, and `Ord` in dump order, its header's `Position` within (D298). A display site prints the address: an
error is `pgdt-core`'s and names no model type (D68). Never persisted, since nothing holding one outlives its process
(D49's token). Rejected: an ordinal, which needs an address-to-id map to recognise a scanned block and a renumbering on
every append; the address as its own key, which orders an enum across arms once a block can be addressed by an archive
entry. Reopens: an identity that must outlive its process. Code: `pgdt_model::BlockId`. Evidence: `pgdt-query`'s replay
unit tests and `tests/pruning.rs`, which key on it.

### D298 A position is an offset and the archive entry it counts in, one type the errors, the ledger and a block's identity hold
`pgdt_core::Position` is an offset and what it counts in: an archive's entry, or the file, which a plain dump is all of.
It orders by the entry's place in the table of contents, then by offset, so as the file's data lies (I109), the file's
own bytes first. It prints as what a message puts after "offset", so one variant serves both. The core owns it, its
errors holding it (D68); a resume token and a batch's start hold it too. A reader counts in `u64` in the one source it
reads and makes a `Position` where it raises, draws or publishes; from one, another is derived in the same entry. The
entry's name is shared, so a plain dump's position allocates nothing. Rejected: the entry packed into a `u64`'s high
bits, where no printed offset or extent means anything; an address its raiser renders, leaving nothing to match on;
order by dump ID, which the contents do not follow; a comparison with a `u64`, an offset in nothing. Code:
`position.rs`. Evidence: `position/tests.rs`, `the_earliest_waiting_line_is_the_earliest_entry_s`.

### D299 A block is read through its own source, resolved in one place, and its positions come from its address
What an address's offsets count in is settled in one module, `block_source`, off the address, the file's source and the
archive's entries, so no reader says where one lies. A back-fill and a query's census ask it at each block, a first read
told its entry's place (D307); a replay's plan holds one a block (`BlockSources`), a block's advice asked of the source
its pieces read. One not the file's is told a loop's floor, the loop registered with the owner, before its read, on the
thread its reader keeps (D281). A row's position is made from its block's header's (D298); a source over an entry is
told which here alone, for the block head it checks and its refusals. The arrangement is the file's, told an entry's
charge (D306); so is what the notes say of compression. Rejected: a row's entry the source's, saying twice what the
address does; a resolver a reader; one resolved a segment, its decoder lost between a block's pieces. Code:
`block_source.rs`. Evidence: `a_replay_reads_each_block_through_its_own_source`.

### D300 A statement the schema is folded from is a type apart from what tiles a file, and the fold is told its cut-off
`SchemaStatement` is what the grammar parses a statement to and the fold reads; `SpanBody` holds one as a kind of span
beside the kinds that only tile (a block, framing, a `\connect`, unread bytes). `fold_schema` takes one database's name
and versions and its statements, each with its place in the order the dump states them, up to a cut-off place: a plain
dump's first data (I1), found by the walk over its spans that cuts it at each `\connect`; an archive's the end of its
pre-data section, its post-data statements lying ahead of every row. A statement past it stays a span. Rejected: one
enum, a table of contents then dressed as spans and `\connect`s to be folded; the fold stopping itself at a data span,
or testing each statement's section, which an `ACL` or a `COMMENT` does not state (I107). Code:
`persisted/statement.rs`, `ddl/metadata.rs`. Evidence: `the_fold_stops_at_the_cut_off_its_caller_states`.

### D301 A database's collation and encoding are its `CREATE DATABASE`'s options, folded as a statement and judged by name
`DatabaseCollation` holds the provider and the locale it orders by, so nothing past the grammar meets the `LC_COLLATE`
an ICU database states and is not ordered by (I114). It precedes a plain dump's `\connect`, so the walk hands the fold
the last of its name. Text with no clause and a `jsonb`'s strings are exact under libc's or the built-in `C` and
`POSIX`, else diverge. `C` orders the encoding's bytes (I43), a field of its own, met by a column's `C` too: one not
ordering as UTF-8, or not known, diverges, and none stated is the dump's (`KD238`). Rejected: a kind of span, which an
archive lacks; the options kept as words; the built-in provider's every locale read as bytewise, which it is: a clause
is judged by name too, `KD7`'s Future item widening both; `client_encoding` read too, sparing a WIN1251 dump, all ASCII
where read, a warning. Code: `ddl/database.rs`, `on_database_collation`, `on_c`. Evidence:
`the_database_s_stated_collation_judges_every_position_on_it`, `the_database_s_stated_encoding_judges_text_on_c`.

### D302 A block the map lists and no pass has read is a type of its own, read as a pass maps one before any back-fill
`UnreadBlock` holds a block's header and where it starts; its end, its rows and its record are a read's to find. It is a
span body beside `Block`, so nothing wanting an extent or a record can be handed one, and what only names tables takes
either (`DumpIndex::listed`). `map_file` reads each at the map's end, in file order, under the parse's own policy
(D170), then back-fills as over any map. A `Dump`'s read needing one refuses (`Error::BlocksNotRead`), and a TimescaleDB
catalog holding one resolves no hypertable. Why: an archive's contents name every block before a row is read. Rejected:
an optional end and record in `Block`, every reader then carrying an arm for what its plan ruled out; a zero count or a
sentinel end, which read as an empty table; the back-fill's merge, with no record to merge into; a query answering from
the read blocks, short of rows and not saying so. Code: `backfill/unread.rs`. Evidence:
`every_fixture_s_blocks_read_from_a_listing_are_the_pass_s`, `tests/unread.rs`.

### D303 An archive's map is built whole at its open from its table of contents, its data listed and not read
`Opened::contents` holds it where the cache hands over no map, which `pgdt info` answers from and a pass builds forward
from. Spans tile the archive's own bytes: the header, each entry's statements where they lie, then each entry's data, a
block an unread one (D302). An entry's span there owns its fields, a framing one's keeping none, and its data's repeats
them, so an object is counted once. The schema is folded at the open and never again from the spans, which hold no
cut-off (D300). One entry unplaced (I110) unplaces them all: the data is one unread stretch, each block a span of no
bytes past it (D307). The scan meeting an archive refuses a fetched one and reads one under a whole-file compression
(D316), so an open pays no fetch or decode to look. Rejected: rendering the SQL a restore prints, whose offsets address
no file; leaving unread tables out of the map; an archive crate, below the codecs' adapters and above the grammar both.
Code: `pgdt-dump`'s `archive/`. Evidence: `pgdt-mapping`'s `tests/archive.rs`.

### D304 An uncompressed custom entry is read through a source de-framing the file's, a cold query its table's alone
`EntrySource` is told where an entry is and its name, and answers its plaintext from zero. A chunk states its length
alone and may hold one value (I111), so an offset is walked to, from a kept place once there is one (D335), and until
the end is met it is open and one partition is advised. It answers every method of the trait, a forgotten forward
compiling. No header line precedes the first row, so a replay enters there by name (`SegmentEntry::FirstRow`).
`Table::settle` reads the unread blocks its table needs, TimescaleDB's catalog ahead of rows it may refuse, and saves
them, so a strict parse checks each in its place among the unread, or ahead where the file's end is unknown (D315).
Rejected: a whole walk first, or an index of chunks, as long as the rows; a virtual header byte, moving every offset
printed; a query saving nothing, the next reading it again. Code: `source/entry.rs`, `dump/settle.rs`. Evidence:
`every_entry_s_rows_are_its_plain_twin_s`, `every_table_of_an_archive_reads_as_its_plain_twin_s`.

### D306 An archive entry's checks are met before what its rows say is kept, and its readers' charge is the file's to carve
An entry's rows end ahead of its data's end, a compressed stream's trailer past them (I108, I112), so a reader of them
all reads on to the entry's end (`read_out`) before it saves, or a replay leaves; one stopped short compares only what
it read. The file's source carves the arrangement, so opening an archive tells it what a reader of its entries is
charged (`set_entry_charge`, D308, D333), a zstd one's by its first entry's window; an entry of a wider window past the
floor is refused by name (D289). Rejected: decoding the rest of an entry a query left, for a check of rows it did not
answer with; a charge by the widest window, a seek an entry. Code: `block_source.rs`, `source/local.rs`. Evidence:
`an_entry_s_check_is_compared_past_its_rows`, `a_wider_entry_past_the_runs_floor_is_refused_by_name`.

### D307 An archive stating no place is walked as far as a read needs, each place found its map's
An entry's data runs to the next one's start (I109), so one `Frontier` parts what is placed from what is not: the first
entry not placed starts where the unread stretch does. A pass wanting one walks there over chunk lengths; one it reads
to its end places the next. The map is told each, saved with it, so a walked archive's map is the one stating its
places. A file ending first leaves its entry and every later one `EntryData::Cut`, refused by name; a pass the archive
refuses saves what it read first. A parse answers for the large objects too, walked where their place is stated only if
their end does not read as one. Why: a dump written to a pipe, or stopped, states none (I110). Rejected: the walk at the
open; a cut entry left unplaced, each query past it walking it again; a parse walking stated large objects, read again
each time. Code: `archive/frontier.rs`, `backfill/places.rs`, `entry_end`. Evidence:
`a_cut_archive_is_parsed_as_far_as_it_is_whole`, `a_cold_query_walks_to_its_table_once`.

### D308 How an entry is compressed is the entry's to state, the header's method decoding nothing
`ArchiveEntry::method` says it beside where the data is, `None` where none is or its file is missing; `Archive::method`
is the header's, which `pgdt info`'s text prints but of a directory, whose files' it prints. A read takes both facts
from the entry (`entry_source`). What a decode takes is one charge, carved before any entry is read: the most any codec
among the entries holding rows takes, nothing where none does. Why: `pg_restore` decodes a directory's file by the name
it finds it under, never by the header (I118), so one archive's entries can be under several methods, or one its header
does not name. Rejected: the header's method with exceptions beside it, every reader asking two places; a charge an
entry, the arrangement being carved once; the header's charge where no entry holds rows, refusing a `--schema-only`
under a `--memory` its plain twin parses in. Code: `persisted/archive.rs`, `block_source.rs`. Evidence:
`an_entry_is_decoded_by_its_own_method`, `the_decode_announced_is_the_widest_of_the_entries`.

### D309 A directory archive's files are laid end to end in its map and found as `pg_restore` finds them, and no read goes through the offsets
`toc.dat`, then each entry's file in the table of contents' order: so spans, coverage, stored bytes and an entry's place
mean of a directory what they do of a file. An entry keeps the name looked for and the one found (`EntryFile`), the
first of it and it with `.gz`, `.lz4` or `.zst`, and the suffix says how it is compressed (I118). `DirectoryFiles` finds
them, told by the parser which names and how long they lie; its source reads `toc.dat` alone. A missing file is a cut
entry where it would lie, condemning no other. A listing is also looked for as `pg_dump` names it, the entry of a tar
extracted stating no member (I117). `pgdt info` prints the file and the place in it. Rejected: a file beside each span's
offsets, a second coordinate for every consumer; a map of `toc.dat` alone, not the archive's; following a link, out of
the directory. Code: `source/directory/`, `archive/directory.rs`, `info/files.rs`. Evidence:
`a_file_is_the_first_of_its_names_there_is`.

### D311 A directory's entry is read through its own file, advised as a plain file and recommended as its archive
`EntryFileSource` reads the file an entry's `EntryFile::found` names from its first byte: its reads, extent and cut are
that file's, so an uncompressed one is read by as many readers as a plain block is; the readers recommended and the
decode charged are the archive's, so one compressed file of rows makes an unstated count a compressed archive's for
every file (D336), and one compressed is another source's (D313). Opened as its block is read. Rejected: `EntrySource`
given the file, walking chunks nothing frames; the file's own recommendation, a mixed directory's plain files then
charged no decode; a descriptor held an entry from the open, as many as tables. Code: `source/directory/entry.rs`,
`entry_source`. Evidence: `every_directory_s_rows_are_its_plain_twin_s`,
`every_table_of_a_directory_reads_as_its_plain_twin_s`.

### D312 A directory's file not whole condemns its entry alone, and its large objects are answered for by a `stat`
Missing at the open, or ending before its `\.`, that line's LF or its `INSERT`s' two newlines (I108), a file leaves its
own entry `EntryData::Cut` (`mark_cut`), refused alike by every run, from the map. A parse passes over its block
(`Places::passes`), reads every other and is refused by the first not whole; a query, by its own table alone. Each
large-object listing is read by lines and each object found as `pg_restore` finds it; one missing cuts the listing's
entry. Why: a directory's files are written and lost apart, and one cut on a row's end restores silently (I121).
Rejected: a cut condemning every later entry, as a custom archive's; a `\.` with no LF failing the run, more than a file
gone costs, or proving its rows, which no restore keeps (I121); each object opened for its length, bytes nothing reads.
Code: `backfill/places.rs`, `backfill/unread.rs`, `inserts_whole`, `DirectoryFiles::object_missing`. Evidence:
`a_file_not_whole_condemns_its_own_table_alone`, `the_large_objects_are_answered_for_by_their_files`.

### D313 A directory's compressed file is read as a compressed dump is, its stream the whole file, and ending inside it is a cut
`CompressedEntry` reads an entry's file, by its suffix's codec, through the first pass and source a compressed dump is
read by (D333), a gzip one a gzip file (I116); ending inside the stream, even in its trailer, is `EntryCut`, a short
file (D312), and bytes past it are damage, a cut if too few for a magic (under gzip, if its start). `toc.dat` and a
listing found compressed are decoded whole, unindexed, `toc.dat`'s plaintext being what the map tiles. Why: `pg_restore`
reads a file by the name found, and `gzip mydb.dir/*` compresses all three (I118); a cut lz4 or zstd file loses rows
silently before v19 (I121). Rejected: the small files indexed too; a cut stream as damage, as `pg_restore` stops under
gzip, a `pg_dump` stopped mid-file then refusing the parse; a file whose `\.` decoded taken as whole, its codec's checks
unmet. Code: `source/entry/compressed.rs`, `source/directory/small_file.rs`, `entry_source`. Evidence:
`a_damaged_file_is_refused_as_the_entry_s`, `a_directory_compressed_by_hand_reads_as_pg_dump_s`.

### D333 An entry's index is the dump's once a read has finished the entry, and what a reader is charged covers either read
`CompressedEntry` begins a first pass at its first read, which a leader's first cut sends alone, never at the advice,
which a plan asks too (D7). It ends with the last run, or at a park lending its memory (`lending_pass`), a replay's.
One that failed is kept while a run is registered, refusing each read past its stop with the first error's kind
(`Repeated`): a directory's cut file condemns its table alone. Once the dump holds the index, the pass's or a cache's,
reads go by it. One charge covers an archive's readers (D308). Passes over one owner divide its runs' tasks. The last
bytes are kept for a read past the rows (D306). Rejected: a partial index, a resume over which tells a stream's end
unmet (D331); a pass ending at any park. Reopens the first: stopped parses of an entry costing more than its shared
first parse. Code: `source/entry/compressed.rs`. Evidence: `a_pass_begins_at_a_read_and_lasts_while_a_run_reads`,
`a_failed_pass_refuses_each_read_alike_while_a_run_reads`.

### D334 A custom archive's compressed entry is read by position through its chunks, entered where its first pass found its parcels
`ChunkedStream` answers a positioned read of the stream an entry's chunks hold, so `CompressedEntry` reads it as it does
a directory's file (D333), its reads' framed bytes charged beside. A first pass says where each parcel begins; the
stream keeps the chunk there, out of those just read, and the length of 0 ending them, whose offset is the stream's
length. The dump holds these ahead of the index, the map keeps them (`ArchiveEntry::places`), and a load checks an index
by them. An index whose places the map was never told, the rows refused as its stream ended, is not saved. Why: a chunk
states its length alone (I111), so an offset is otherwise walked to. Rejected: a place a chunk, as many as rows; places
in the index, which describes a stream whatever holds it; a second walk for them. A parcel among chunks a few bytes
long, or behind skippable frames, is walked to from the place before. Code: `source/entry/chunks.rs`, `enter_at`.
Evidence: `a_read_of_an_entry_read_before_enters_at_its_rows`, `entry/chunks/tests.rs`.

### D335 An uncompressed custom entry is cut at a chunk every checkpoint's spacing, kept by its first read, each reader keeping its own place
`PlacedChunks` keeps the first chunk a spacing past the last kept and, once a read meets the end, the length of 0 there;
the map keeps them (`ArchiveEntry::places`), so the next open knows the entry's length and its cuts. It is then split at
them, or in a file compressed whole at the first past each pallet, each reader charged the file's, its chunk copied out.
A first read stays one reader's and, stopped short, keeps nothing. Where a read ended is its reader's to keep, none
sharing a list, and the furthest chunk met is the entry's, for what reads on past its rows (D306). Why: a chunk states
its length alone (I111), and a compressed entry's places need no other shape (D334). Rejected: places found by a walk
of their own, a second reading; no reader's place kept, each chunk read then walking up to a spacing; a cut anywhere, a
piece's reader walking to it. Code: `source/entry/placed.rs`, `EntrySource::partitions`. Evidence:
`an_entry_is_cut_at_its_places`, `an_uncompressed_entry_read_once_is_cut_after`.

### D314 A tar's entry is read through its member, hopped to from where the last ended, its large objects one span where it ends whole
`MemberSource` finds `<dumpId>.dat` from where the last entry's data ended, passing another member and a block of zeros
as `_tarPositionTo` does (I120), and reads it as the file's bytes, cut as the file is, a compressed one at its pallets'
starts. No place is stated, so D307's frontier finds each, `member_end` hopping header to header; the large objects, the
last data (I119), take the rest as one span where the file ends in two blocks of zeros (`place_rest`), and are hopped to
their listing where it does not. A tar whose first member is not `toc.dat` is refused (`ForeignTar`). Why: `pg_restore`
reads no other (I120), and a header is a read an object. Rejected: every header read at the open, decoding a
compressed tar whole for `info`; the chunk walk, one reader an entry; a header read to plan a query (I119). Code:
`source/tar.rs`, `archive/tar.rs`, `Places::walk_to`. Evidence: `every_tar_s_rows_are_its_plain_twin_s`,
`a_cut_tar_is_parsed_as_far_as_it_is_whole`, `a_compressed_tar_s_tables_are_cut_at_its_pallets`.

### D315 An archive's map over a file of no known length ends where the file is shown to run, and grows as reads show more
Where the source's extent is open at the open, the map ends where the archive says the file runs, its table of contents
or the last place it states, and cuts no entry. A walk or read placing an entry past that end moves it (`reach`), as a
parse reading on does; a place found at it leaves the next walk to meet the file's end. The map lists every block, so
its cache is whole whatever its extent (`DumpIndex::is_whole`), its tiling checked to its own end. A parse reads on to
the file's end, so its map is the plain file's. Why: a first pass tells the length only at its end, and no span claims
bytes nothing has shown exist, as none of a plain map's does past its watermark. Rejected: a sentinel end, printed as a
number no file has; a saved map refused as short until the end is read. Code: `archive/frontier.rs` (`reach`),
`backfill/places.rs`. Evidence: `a_map_of_a_file_of_no_known_length_grows_into_the_one_that_knows_it`,
`an_archive_over_an_open_extent_parses_as_the_plain_file_does`.

### D316 An archive under a local whole-file compression is met by the preamble scan, which reads its map as an open does
`scan_preamble`'s first read, meeting an archive's first bytes where the open read none, reads its table of contents as
an open would (`archive::met`) and hands the pass its whole map (`Prepass::Archive`), which builds forward from it as
from `Opened::contents`. A member or an entry is then a range of the plaintext, read as a bare archive's is, the file's
length open until a first pass ends (D315). One whose entry is compressed too is refused there
(`ArchiveRefusal::Compressed`), a reader holding two decoders. Why: the scan reads once the run's floor is checked
(D288) and its readers hinted, so its decode is sized and announced as a plain dump's, and an open still decodes nothing
(D303). Rejected: the open looking inside, so `info` answers unparsed, its decoder sized before any floor exists and
every compressed plain dump paying for a look. Reopens: P53, for a compressed entry inside. Code: `archive.rs` (`met`),
`preamble.rs` (`Prepass`). Evidence: `tests/wrapped.rs` of `pgdt-mapping` and `pgdt-query`.

### D168 A block is its header, its address and its record, the record shared and copied on write
`Block` holds how its rows are written (`syntax`), what it holds rows of (`header`, `partition_root`), where it is
(`BlockAddress`, its id the header's) and what a pass found (`BlockRecord`), each offset in it from the block's data, so
a record means the same at any address. The record is behind an `Arc`: a map, a table's read or a plan copies a
reference, and the three that change one, the back-fill, a query's census over a metadata-level table and the cache
dropping statistics it loaded, copy it on write (`Arc::make_mut`). A replay's segment holds syntax, header and address,
never the record; a dynamic filter takes the record of the block it enters from its plan, by id. An `INSERT` run is one
too. Rejected: one struct holding all three, which an address that is not a file offset, or a run's rows, would each
have to carve; a record unshared, every clone copying its census; a segment holding the block, every cut copying it.
Code: `pgdt_model::Block`. Evidence: `pgdt-query`'s `a_replay_holds_no_block_s_statistics`.

### D169 One recorder takes a block's rows, a held row split once, and a piece observes rows alone
`Recorder` holds what a pass records of a block — census and unrepresentable count (D96), observer, rows as text — and
every host feeds it. A held row is split once, each field to every part (D28), the census reading a row holding no
array only to its tested columns; a streamed row's runs reach it as `FieldFold`. Row count and longest line are the
line machine's, as the extent is: pieces sum to the serial `CopyEnd` (D52), a re-read is checked against them. The
observer contract is `RowObserver` and `BlockObserver` (close, pieces), `Recorder<O>` generic over them, so no piece
carries a close. Rejected: a split per part; a held row's every field to the census (gate lost); the recorder counting
rows: a gathered block's groups check each is handed on; one trait, a piece answering close with a panic a one-type
recorder carries up; the builder hosting the row path. Code: `pgdt_model::internal::Recorder`. Evidence:
`a_row_held_whole_is_censused_as_one_folded_in_runs`, `pieces_absorbed_in_file_order_record_the_whole_block`.

### D170 A block is opened in one place under its pass's policy, and a back-fill's re-read merged by the record's one rule
One `open` turns a block's header, its DDL and the pass's `Policy` into its `Recorder` — census, observer, rows as text
— and says whether it streams and is offered to the interior: a parse censuses by level and attaches its request's
observer, a query censuses alone, as the fixtures' eager pass does serially, all recording the catalog's rows (D133); a
re-read censuses and builds what its `Reread` names, a back-fill's gatherer or checker, or no observer for a query's
census. A back-fill's re-read merges into the block's record by `BlockRecordExt::merge`, crediting what it replaced to
its account; a query's takes the census alone into its own copy. Rejected: each pass opening its own, written three
times; a re-read's caller building its observer, written twice; the open taking the pass context, which it reads none
of; the merge in the back-fill, a rule of the record's, not the pass's. Code: `pgdt-mapping`'s `open::open`,
`pgdt_model::internal::BlockRecordExt`. Evidence: `span/tests.rs`.

### D176 The map records the `standard_conforming_strings` stated at its frontier, which a pass resuming there lexes under
`DumpIndex::standard_strings` is the setting the scanner had reached at `scanned_through`, set with it wherever it moves
— the prepass's end, a closed block's or run's end, the file's end — or once, at an archive's open, and read by
`map_forward`'s resume. Why: the prepass stops at the first block or run, so every mapping pass resumes there, and a
hand-written `off` file's `\'` past it, or a run's value, lexes otherwise under `on` (I50); no span records a `SET`, so
nothing else persisted holds it. Rejected: each database's setting from the `SET` its preamble states (wrong past a
later hand-written one); each run's own alone, as no forward resume starts in a run but past a block or at the first
one. Code: `forward.rs` (`map_forward`, `close_block`), `preamble::Preamble`. Evidence:
`a_resumed_pass_lexes_under_the_strings_the_file_stated`.

### D177 A run's record holds the line of its first statement a read cannot take, and apart, of its first holding a `\v`
`BlockRecord::unread_statement` is the first statement the reader refuses, or a tuple of which is refused its row, with
its first construct; `vertical_tab_statement` the first a tuple of which is written as v17 reads a `\v`. Each names its
first line by offset and LFs from the block's data (`StatementLine`, D180). Why: a read refuses at the first under any
floor on the restoring major and at the earlier under none, so one map serves either, naming psql's line reading nothing
back; the transcoder reads on past a `\v`, so a construct every major refuses is never hidden by one. Rejected: a `\v`
statement as unread (no floor lifts it without a re-parse, D103's "recording the mode"); the number alone, a dump this
size seeked by offset; the offset alone, its line read back (`line_at`); each unread statement, a read refusing at the
first. Code: `scan/run.rs` (`Findings`). Evidence: `a_run_s_end_names_its_first_unread_and_vertical_tab_statements`,
`a_run_s_unread_and_vertical_tab_statements_stand_on_their_lines`.

### D179 A run's tag records the `standard_conforming_strings` it opened under, and every resume states its setting
`RowSyntax::Insert { strings }` is the setting reached at the run's `RunStart`, and `Scanner::resume` takes one from
every caller: the map's frontier (D176), a run's tag for a reader resuming inside it, its entry for a run's piece, the
entries before for an archive's definition, its own for `ChunkedScanner::skip_to`, and `On` for a reader of `COPY` rows
alone, which no setting reads. Why: a reader resuming at a run's `data_offset` or a checkpoint inside it is past the
`SET` its values are written under (I50), and the frontier describes no run; the scanner reads a `SET` only outside a
run, so one value holds for all its tuples. A default of `on` in `resume` is how three of four resumes went on reading a
run's values under `on`. Rejected: a `Block` or `BlockRecord` field, meaningless for a `COPY` block, the record holding
what passes found; a value on each checkpoint, constant across the run. Code: `scan/run.rs` (`RunStart::strings`),
`Scanner::resume`. Evidence: `a_run_s_tag_records_the_strings_it_opened_under`.

### D180 The map records the line psql numbers each block's header and its frontier on, which every pass counts from
`BlockAddress::line` is psql's number for the line a block's header begins (I102), and `DumpIndex::line` the line
`scanned_through` stands on (D176), 1 in an archive. The scanner counts each LF from the line it started on, which every
resume states: one inside a `COPY` block's rows that knows no line, to its end at most, states `FileLine::FIRST` and
reads no number, as it states `On` (D179), a replay's cut in a run being a checkpoint; a region's leader counts rows,
each a line. A run's record names a line by the LFs its pass counted from its data (D177, D181, D183), `line_at` reading
one back. Why: a refusal inside a run names the line a restore's log names. Rejected: a sparse line index only refusals
read; the builder counting a pending comment's lines for the prepass's stop, blind to a last line no LF ends; a number
on each `Line` event, past its size bound; `Option<FileLine>`, a branch on every pass. Code: `Scanner::line`,
`map/line.rs`, `preamble.rs`. Evidence: `crates/pgdt-mapping/tests/lines.rs`.

### D181 A run's checkpoints are the first tuple in each window of its data, each with its statement's head
The scanner places them: the first in each window of the run's data but the run's first, a window the smaller of
`RUN_CHECKPOINT_SPACING` and the size its pass gathers the run at, a `DEFAULT VALUES` tuple's at its statement's start,
a head of none; a stated size is a power of two (`RowGroupSize`). Why: a group starts at the first row in its window,
each size nesting in a finer one (D82), every power of two finer than the spacing or a multiple of it, so every group
start is one and a finer re-read only adds; a parallel piece places what the serial pass does. Rejected: the first
tuple a spacing past the last, missing group starts; statement starts alone, a `--rows-per-insert` statement uncut to
I71's bound; each statement's layout persisted; a finer group read on from the checkpoint before it; any stated size,
windowed by its `gcd` with the spacing. Code: `Run::next_tuple`, `open::run_group_size`. Evidence:
`every_pass_records_each_run_s_checkpoints`, `a_parse_places_a_run_s_checkpoints_at_the_size_it_gathers_it_at`.

### D182 A run's rows reach a recorder at its first written row; one a read could contradict keeps only its refusals, a `\v` one all
`OpenRun` hands each written tuple's row to a `Recorder` `open` builds as a block's (D170), at the run's first written
row or its end. Its observer goes past each refused field, held with its statement, whose end raises the first (D183),
forgets them where no read takes it, or keeps them apart where it holds a `\v` (`vertical_tab_refusals`). A run holding
an unwritten tuple or an unread statement keeps only what it went past, its rows checked; one holding a `\v` keeps all,
as v17 reads it. Why: every floor refuses the first's table; a floor reads a spelling only where its majors agree, so
all reading a `\v` run read it alike; a major below 17 may take what v17's reading refuses. Rejected: opening at
`RunStart`; the check stopping at the shortfall; a `\v` run keeping nothing, a typed read under the floor then planning
over no census (D35); its refusals in `ignored_refusals`, which a default parse over the cache raises. Code:
`open::OpenRun`, `gather::read::Reader`. Evidence: `crates/pgdt-mapping/tests/run_rows.rs`.

### D183 A run's refused field is raised as its statement closes, named by its `;` line, its tuple's place and offset
The scanner hands out each statement's end after its last tuple (`StatementEnd`). The observer places each refusal a row
met by its tuple's place and field offsets, names it by the `;` line as the statement ends, and `OpenRun` fails the pass
there; one our shortfall or holding a `\v` raises nothing (D182). `FieldRefusal::statement` persists the naming, its
line as the LFs the scanner counted to it. Why: a restore under `ON_ERROR_STOP` fails the statement, psql naming its `;`
line (`pset.lineno`), and an ignoring parse's record names it re-reading nothing (`FieldRefusedRecorded`). Rejected: the
run's end, which a later shortfall hides; the `;`'s offset, its line read back from the header (`line_at`) or the
nearest checkpoint, a dump read to name a record; each row's field offsets copied to the observer, a refusal being rare.
Code: `open::OpenRun::statement_end`, `Recorder::end_statement`, `Reader::place_tuple`. Evidence:
`each_statement_of_a_run_ends_on_its_semicolon_s_line`, `crates/pgdt-mapping/tests/run_rows.rs`.

### D184 A back-fill re-reads a run whole from its first statement, keeping every checkpoint either read placed
`backfill::run` resumes the scanner at a run's `data_offset` under its tag's setting and its address's line (D179,
D180), to the source's end, recording its rows through `OpenRun` under the re-read's policy (D170, D182), a gathering
read stating its size (D181). One differing from the record in end, tuples, columns, longest hold or findings is
`CachedBlockChanged`; the merge keeps every checkpoint either read placed. Why: a group's statistics need every row; a
run ends at the first line not continuing it, which a grown run continues; a finer read places a superset of a
coarser's, so the union is the finer whichever came first. Rejected: reading to the recorded end, blind to a grown run;
the read's checkpoints replacing the record's, a coarser request losing a finer placement; a run keeping nothing
skipped, its check and the fields it went past lost (`KD193`). Code: `reread_run`,
`BlockRecordExt::merge`. Evidence: `tests/backfill_runs.rs`,
`every_fixture_backfills_to_the_cache_one_gathering_parse_writes`.

### D197 A run's piece records its first statement apart, ended as the piece is folded, and holds a later one's refusal
A piece's tuples and statement ends reach `OpenRunPiece` relative to its entry (D194): one recorder until its first
statement end, one after. Folding it joins the first's statement in flight to the run's (`absorb_run`: places moved past
the tuples before the entry, lines by the entry's), ends it as the serial read does with what the pieces before met of
it (`RunFold::statement_end`), and raises the first refusal a later statement held. A run is cut only once a tuple has
opened its recorder. Why: whether that statement raises, holds a `\v` or is unread depends on tuples behind the piece,
and a refuted piece is dropped with what it raised. Rejected: one recorder whose observer stashes its first statement (a
field the serial read carries); a piece raising as it reads, ahead of an earlier piece's or for a refuted guess. Code:
`open::OpenRunPiece`, `Reader::absorb_run`. Evidence: `a_hand_written_run_recorded_in_pieces_records_as_it_reads_whole`.
