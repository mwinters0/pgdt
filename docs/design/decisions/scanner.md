# The scanner

Part of the decision register, [`../decisions.md`](../decisions.md), whose rules are `docs/process.md`, "The decision
register"; an entry is cited by its `D<k>` against that index. The `COPY` scanner: what it treats as structure, why it
owns no bytes, why UTF-8 is validated once per chunk, how a scan is cancelled, and the row-path optimizations measured and
refused. `pgdt-dump`'s `scan` and `pgdt-query`'s batch path.

### D23 The scanner owns no bytes it scans but a run's, and only the whole `COPY` grammar is structural
`Scanner` is a synchronous state machine over a caller-owned buffer, so a chunk is scanned where it lies, only the line
straddling its edge copied, or a unit held across lines (D173) (rejected: a growing buffer, copying every byte twice),
and a straddling line frozen for its row, a replay's block, then dropped (rejected: reusing its buffer, holding the
longest line's bytes all pass). Past the line bound a line errors, never truncates (D164). Only a line matching the
whole `COPY … FROM stdin;` grammar, a bare `BEGIN;` and the `COMMIT;` ending its region, a run's `INSERT INTO` where no
statement is in flight (D33), or a `TABLE DATA` entry no statement follows (D174), is structural; inside a block only an
exact `\.` line and a row's ending are read (I7, I91). Outside one and the large-object region a line is lexed as psql
lexes it (I50), one beginning inside a string, identifier, comment or dollar-quoted body never structure. Rejected:
tracking `$` alone, or quotes too (a `$$` in a name or comment hid every block).

### D138 A row its reader holds no byte of is streamed once a whole chunk passes inside it
A block whose rows nothing reads whole streams them: a row a whole chunk passes inside is handed out as a `StreamedRow`.
A census and a block's observer fold each field's runs, a held row's each fed once (D169): the shape census exactly, a
counted scalar from its head (`Kept::Head`), a held one's test bounded alike, a gathered or checked field past a head as
it goes by (D142, D144); a field a sum, a count or a keyed scalar's check reads whole is held as a line. Rejected: a
`Row` with an empty `raw`; streaming in the scanner; a streaming observer beside a held row's; a scalar's bound left to
its reader (a count hanging on where a chunk ends if one outreads it); the bound kept per column (a walked leaf has
none). Reopens: P40. Evidence: `streamed_line.rs`, `streamed_replay.rs`, `streamed_census.rs`.

### D139 A line past its chunk grows in a mapping of its own, by `mremap`, in huge-page steps
A carried line longer than its chunk leaves the carry's `Vec` for an anonymous mapping (`LineMapping`), grown by
`mremap` in steps of the PMD huge page where at most `STEP_CEILING` (else the base page), its start aligned to one,
moved only to an aligned range it reserved, and unmapped with its last `Bytes`: commit and resident are its bytes and
under a step, on any allocator, and THP can back a step across a move. Rejected: growing through the allocator (a
doubling's capacity; mimalloc's unpurged buffers; D13; `KD148`); exact growth, faulted in base pages; mapping a line at
its block's longest; I71's bound reserved per line, counted whole by an address-space limit; a larger PMD page;
`MADV_HUGEPAGE`. Linux's; else a `Vec` (P34). Reopens: a material gap to a sized mapping. Evidence: RT29, RT30;
`the_carry_keeps_no_line_past_its_row`.

### D158 A reader draws what its carry will hold before absorbing a chunk, dropping that chunk while it waits
A read loop handed its run's ledger draws on it (D157) what its carry would hold past its chunk with a run's rows once
it absorbs the chunk in hand — a line completed or joined, or a held field grown to its next delimiter, nothing else of
a row it starts streaming (D138) but a line held past its chunk before its block streamed, charged joined whole — keyed
by where that starts (`draw_absorbed`). A waiting draw drops the chunk, read again once admitted; one told to give up
drops what it holds and reads it again. Why: the charge is known before the copy, and a waiter keeping a pooled read
could starve the earliest line's (D5). Rejected: drawing before the read (every carried tail charged a chunk); after
absorbing (a field ending in the chunk grows uncharged); charging a row starting to stream its line (refused under a
floor below two chunks); keying a field by its row (a later field keeps the largest draw); holding the chunk while
waiting. Code: `scan/chunked.rs`. Evidence: `chunked/tests.rs`, `tests/ledger.rs`.

### D164 A line is held to I71's bound, a constant measured before each read is absorbed
Every read loop holds a line, its terminator included, to `LINE_BOUND` (I71), measured before a read is drawn for or
absorbed: to the LF ending the line, or the read's end, which nothing shortens, so a line past it is refused at its
start, never held past it; a read is clamped to the bound, so a line one read holds is within it. A batch holding an
offset-bounded column flushes at `OFFSET_CUT_BYTES`, a cap at or below it, its text within its span, flushing first.
Rejected: a setting (a cap below the bound refuses a valid line for memory, which `--memory` governs); the check where a
chunk's passes end (exact only to a chunk, after the row is handed out); a cut tested before every row, or installed
under every cap (code each row runs, for a cut no default batch reaches).
Code: `ChunkCarry::passes_bound`, `ReadOptions::line_bound`, `with_line_bound`, `OFFSET_CUT_BYTES`. Evidence: both
crates' `line_bound.rs`; a run piece's exact entry, `chunked/piece/tests.rs`.

### D172 The scanner ends a statement at psql's `;`, and where the map's fallbacks close one left without it
Each `Line` says whether it holds a statement's end: the first `;` outside every region at no parenthesis's depth (I96),
found by the scanner's `StatementScan`, and by a run's tuple reader over the tokens it cuts. A statement with no `;`
ends where the map closes it: a dollar-quoted body's close, a `--` line between tokens, a `COPY` header or `BEGIN;`.
Why: one rule, a restore's, so a `;` a comment follows ends its statement; and an unterminated statement's open
parentheses would otherwise hold every later `;`. Rejected: a line whose last byte is a `;` (joining `INSERT …; -- note`
to the next); the map re-lexing its statement's text at each line; the map telling the scanner where it closed one; a
run's lexer counting too (its code crossed twice). Reopens: `KD187`. Code: `insert/statement.rs`, `InsertReader::line`,
`Scanner::next_event`. Evidence: `each_line_says_whether_it_ends_a_statement`,
`a_statement_ends_at_its_semicolon_before_a_comment_on_its_line`, `the_reader_ends_a_statement_where_the_scanner_does`.

### D173 A unit held across lines is carried with the lines after it, joined a line at a time past its chunk term
A held unit is carried with its later lines in one buffer; a chunk joins it whole where the two fit the term, else to
its first LF. Why: a tuple's reader reads one buffer; a byte is scanned once; the bound and the draw measure the hold to
its LF, so a run's longest hold predicts its carve (D160, D161). Rejected: a chunk joined whole past the term (held a
chunk past the unit); D164 and D158 amended to "within a chunk and a line" (every run charged a chunk); the unit copied
per line while the in-place pass scans on; copied back each chunk (quadratic); the reader joining pieces; a cheaper
round per line (a ledger fast path; no rebalance on a held line's stand, halving the lock's contention), a cost only
many-line units past the term pay. Reopens: the probe settling such units past their fastest width; a real dump much of
it such units. Code: `ChunkCarry::unit_join`, `Passes::kept`. Evidence:
`a_unit_past_its_chunk_term_joins_a_read_a_line_at_a_time`, `a_unit_is_refused_exactly_past_the_bound`,
`runs/m357-held-width/`.

### D174 A `TABLE DATA` entry no statement follows is a run of no rows, listed where the DDL declares its table
The scanner reads a `TABLE DATA` entry's comment to its first blank line, a partition-root marker its own (I2), and an
entry ended by the next comment, a meta-command or the file's end is a run of no statement, addressed just past its
comment, named by its entry or the marker's root as a `COPY` header names it, its columns those the pass says the table
declares (I100). Declared nowhere it is no block. Why: a table is listed from its blocks, and its `COPY` dump lists it
empty; the TOC is a hint (I3), so a name a mis-split or sanitized comment gives matches no table and lists none.
Rejected: the map builder closing the comment as a block, the DDL it lacks reached past every pass; any `--` line after
a blank ending the entry (the marker follows one). Code: `scan/run.rs` (`Entry`). Evidence:
`a_data_entry_no_statement_follows_is_a_run_of_no_rows`, `hold_statementless`.

### D175 A run's row is written by the scanner as the reader closes its tuple, lent by the scanner, not the event
Each tuple is transcoded as the reader closes it, in its run's columns at its statement's layout; its `RunTuple` stays a
plain event, its row `Scanner::run_row`'s until the next event: the `COPY` text, each field's token offset, and the
fields PostgreSQL refuses to assign. A tuple whose row is our shortfall is still handed out and counted, its construct
and token lent in its row's place (`Unwritten`). Why: an event borrows the chunk, so a loop holds one while it asks the
scanner where it stands; a tuple's fields are the reader's only as it closes it; a row's bytes are not the file's.
Rejected: the event borrowing the scanner (a loop holding no event across a call on it); an owned row per event (an
allocation a row); each reader transcoding the tuple itself; a shortfall's tuple left out (its count parting from a
restore's). Code: `scan/run.rs` (`Written`, `RunRow`, `Unwritten`). Evidence:
`a_run_s_tuples_are_written_as_its_block_s_rows`, `the_scanner_reads_every_fixture_s_runs_as_the_reader_reads_them`.

### D192 A statement restating the header and width of the one before keeps the layout that one settled
A run's statement whose header is the kept one's, its first tuple as wide as the one that settled it, keeps that
layout; any other settles its own, and a refused layout is never kept. Why: `--inserts` and `--column-inserts` restate
one header per statement, and settling afresh clones it and matches its names, quadratic in a column list; the width is
in the key because a statement naming no columns fills the first as many as its tuple holds (I99); a refusal names its
own statement's tuple. Rejected: skipping the head's tokenizing on a byte match with the statement before (a second path
through every head, made outside the grammar, which builds the header the keep compares); making the layout cheap
rather than kept (still per statement, and quadratic). Reopens: a profile pricing the head's tokenizing, which the keep
leaves, above the layout it saved. Code: `scan/run.rs` (`Founding`). Evidence:
`a_statement_restating_the_one_before_keeps_its_layout`.

### D193 A run whose reader reads no row has each tuple checked, its row not written
Where a pass's recorder of a run neither folds nor holds a row, the pass says so as the recorder opens, at the first
written tuple, and each tuple of a line read after is checked: transcoded into a sink keeping at most a tuple's tail, a
tuple whose row may pass twice it sized as D189 sizes one, and one not refused handed out with no row (`run_row`'s
`None`). Why: the metadata level reads no row, yet records each run's first unread and `\v` statements and its largest
row excess, which only the transcode finds. Rejected: saying it at `RunStart` over the DDL's columns (a second guess); a
validator apart from the transcoder (two rules for one refusal); no sizing (a query's carve reads the excess); an empty
`RunRow` (read as one empty field). Code: `scan/run.rs` (`Written::check`, `TupleRow`), `insert.rs` (`Checking`).
Evidence: `every_fixture_run_is_checked_as_it_is_written`,
`a_run_whose_reader_reads_no_row_is_checked_as_it_would_be_written`,
`a_run_s_recorder_says_as_it_opens_whether_it_reads_the_run_s_rows`.

### D194 A run's piece answers relative to where it was entered, and its pieces fold in file order
A piece of a run (`RunPiece`) counts its tuples from its first and those of the statement it was entered inside from its
entry, and leaves its first tuple's checkpoint, that statement's refusals and head, its blank lines past its last
statement and its last line to `RunFold`, which folds the pieces' answers in file order into what the serial read
answers. Why: each depends on what lies behind the piece — the tuples before it, a statement begun there, the window of
the tuple before — known only once the pieces before it are read, and either orchestration, the settle first or the
guess first, reads a piece before that. Rejected: answers made absolute from a context the piece is handed (each piece
read after the one before, serially). Code: `scan/run.rs` (`PieceEnd`), `scan/piece.rs` (`RunFold`). Evidence:
`every_fixture_run_read_in_pieces_reads_as_it_reads_whole`.

### D195 A tuple straddling a piece's limit is the piece's own, and its exit is the read at the limit and the place it stands in
A piece reads each line starting before its limit and, where a tuple is open there, on to its `)`, stopping past it
(`Tuples::ends`); the piece after, entered at the limit, reads past that tuple handing nothing out. Its exit is the
run's read exactly at the limit, a statement's head or a tuple held from where it begins, and the place it stands in —
between statements, between tuples, or, for a straddling tuple, inside it, the piece after reading past its `)` — which
a guess is held to (`RunExit::settles`). Why: a tuple is a run's row, owned once; the fields a straddling tuple holds
before the limit decide whether it closes or is refused, which no place at the limit says. Rejected: the piece after
owning it (its start lies behind that piece); a piece leaving the places read on by its own scanner (held until
settled). Code: `scan/run.rs` (`Run::reach`, `Run::after_line`). Evidence:
`a_tuple_straddling_a_limit_is_the_piece_s_before`, `a_hand_written_run_read_in_pieces_reads_as_it_reads_whole`.

### D196 A run's piece is cut at a cut line, guessed from it, and numbers its lines from the line it is handed
A piece enters at the first line at or past its cut restating the run's `INSERT INTO` or opening `\t(` — a cut line —
and reads to the first at or past the next cut (`RunPiece::cut`), so pieces cut at any byte tile the run. Its guess is
the place that line names: between statements, or between tuples as wide as the kept layout, no header pending, and
none before a statement keeps one (`RunEntry::at_cut`). It numbers its lines from the line it is handed, and
`RunFold::enter` moves them by the exit's (`RunExit::line`). Why: `pg_dump` starts a line between tokens only there, and
a worker knows neither its line nor, before a layout, the run's columns. Rejected: counting a piece's LFs before reading
it (its bytes crossed twice); guessing a `\t(` its statement's first tuple, one in N. Code: `scan/run.rs`
(`cut_place`), `scan/piece.rs` (`RunFold`). Evidence: `every_fixture_run_cut_anywhere_reads_as_it_reads_whole`.

### D198 A run's piece read from a source reads under its entry's state and draws as the serial read, what it holds first
A piece read a chunk at a time (`ChunkedRunPiece`) reads its run under its entry's spacing and row chunk, not its read
loop's; an exact entry's bytes behind its line are its carry's unit, drawn for before read back; a guessed one finds its
cut line by `cut_head` bytes a line, drawing nothing, its last read the piece's first where its line began. It stops at
a tuple to draw its excess as the serial read does, but at one the piece before owns, and one it owns past its limit is
read again, not ended. Why: a guess settles only on equal state (`RunExit::settles`); bytes past a chunk are drawn
before they are held (D158); a draw is its row's writer's. Rejected: the read loop's options (guesses refuted); held
bytes read at entry (held undrawn). Code: `scan/chunked/piece.rs`, `Closing::stops`, `Run::after_line`. Evidence:
`every_fixture_run_cut_anywhere_reads_a_chunk_at_a_time_as_whole`,
`an_exact_entry_s_held_bytes_are_drawn_for_before_they_are_read_back`,
`a_run_s_pieces_drawing_on_a_ledger_read_as_ones_drawing_none`.

### D204 A run reads what `pg_dump` writes and SQL constants, never an expression; a statement past them refuses its table
`InsertReader` reads every form `pg_dump` writes at a supported major — a bare number, `B''`, `true`, `false`, `NULL`,
`DEFAULT` in a generated column's place, any other value a string, a raw newline in one — and, between that floor and a
`VALUES` list of SQL constants, what is free: `$$…$$`, `E''`, `U&''`, `X''`, a leading `+`, `_` separators. A cast,
an operator or call, `INSERT … SELECT`, `ON CONFLICT DO UPDATE`, `RETURNING` or `WITH` is a `Refusal` naming its
construct, the run's unread statement (D177), a read of its table refusing at its line and every other table reading.
An escape string's `\v` is our shortfall under no floor (D186), the majors reading it apart (I97). Why: D55's rule
applied to a statement; a full SQL parser is a non-goal, and our shortfall is no fault of the dump's. Rejected: failing
the parse there; `\v` read as v17 does, the ceiling's rule for a widening, which this is not. Code: `insert.rs`,
`insert/read.rs`. Evidence: `inserts/refused.sql`, `inserts/ceiling.sql`.

### D208 A run has the columns a `COPY` of its table lists; a plain run through its root reads in the root's order
`--column-inserts` names them; a plain run's are the declared columns in order, a generated one's `DEFAULT` left out
(I99) and a `DEFAULT` elsewhere refusing the table; with no DDL they are `column1`…`columnN`, a position the first
tuple holds `DEFAULT` in left out, the rest keeping their numbers. A plain run `pg_dump` wrote through a partition's
root reads in the root's order, as a restore stores it, a value the root's column refuses a refused field (D178 warns).
Why: a table reads alike however it was dumped; the input contract is SQL as a server reads it, and a comment changes
no statement's meaning. Rejected: refusing a no-DDL table; renumbering past an omitted position (`column<N>` no longer
the server's name); settling over the whole run (the same refusals, held to the last statement); the partition's
order, `pg_dump`'s intent, a comment selecting it; refusing such a table, or an opt-in. Code: `insert/columns.rs`.
Evidence: I99, I101, `tests/descendants.rs`.

### D209 A tuple is transcoded to one `COPY`-text row, the one row form inside
A tuple is written as `COPY TO` writes its row (D175), each field's file offset carried, so everything from `RowSplit`
down — the decoders, the predicates, the census, the gatherer, the strict check, `\N` — reads a run unchanged, as it
will an archive entry's payload. It costs a copy a row beside the lex, and a run's strings lose D46's views. Rejected: a
second escape dialect at each leaf and at `RawRow`/`RowSplit`, a second `push_field` site (D28) taught to every leaf; a
per-field hybrid keeping views by mixing buffers within a row. Reopens: a profile showing the transcode, not the lex,
dominating a run's read. Code: `insert.rs` (`transcode`). Evidence:
`every_generated_insert_set_reads_as_its_copy_dump_of_one_load_but_for_a_generated_column`.

### D25 Parallelize what is CPU-bound
One core's rate against the device's offer decides each kind of work (decode, extraction, discovery) per source; D2
holds the answers, D7 who asks, D52 the worker. Readings that disagree reopen it. Evidence: `xz-decode-scaling`,
`parallel-scan-throughput`, `scan-throughput-*`.

### D26 Cancellation is `map_file`'s argument, polled per chunk, closed block or leader window by the mapping passes alone
A block can be hundreds of gigabytes, so block-boundary cancellation is a hang. A mapping pass (`map_file`,
`Table::settle`) takes a `tokio_util` `CancellationToken` as a required argument, polls it (D63) and keeps what it
banked; a query's streams take none, a dropped stream being their cancellation (D90). The preamble scan polls none: a
stop there would read as the first `COPY` header and cache as complete. `parse` dies by the signal it caught, so a shell
script stops (RT20), and a second signal ends it in the handler; as its namespace's init `pgdt` exits 128+n instead
(RT19). Rejected: a `ScanOptions` field (options are reused; a fired one stops every later run); a token type of our
own; `Option<&CancellationToken>` or a `Stop` trait inside the passes; `exit(128+n)` outside an init.

### D27 UTF-8 is validated once per chunk; `unsafe` is denied everywhere and allowed at the site that needs it
One SIMD validation of the largest line-terminated prefix per chunk, not one `from_utf8` per field, skipped where
nothing is decoded; the escaped path still validates (`\xNN` synthesizes bytes). In D68's seven crates the sites are
`append_view_unchecked` (`batch/chunks.rs`), its bounds from the `contains` that produced its coordinates and its
validity from the decode's borrowed arm (D46) or a decoded `String` it owns whole, and `LineMapping`'s system calls and
the memory they map (D139); `pgdt-gzip-seek`'s zlib module (UF4) and `pgdt`'s setting of mimalloc's purge delay (D13)
are the other shipped sites. The workspace denies `unsafe` in every target and each root forbids it unless a site of its
production tree allows it (`scripts/layering.py`). Four `unsafe` attempts lost to the safe shape.

### D28 One row split, shared unconditionally
One `RowSplit` per row, memoized and shared unconditionally by the filter's terms and the batcher, extending only as
deep as asked. Rejected: a term-count gate; a second `push_row` for the unfiltered path (a second `push_field` site
defeats inlining); stopping the walk at the last projected column, the batcher's width check — a split row's, or a
streamed one's count (D138) — being the only `ColumnCountMismatch` site. Evidence: `predicate-terms`.

### D29 Refused micro-optimizations on the row path
Pre-sized Arrow builders (a one-row batch fills thousands of slots) but a long nested value's (D154); a viewing builder
for nested `Utf8View` (the prize is zero below arrow's inlining width); skipping a block with `memmem` (the row count
and the census read every row); a proposal is sized against the per-row profile. Evidence: `nested-decode-micro`,
`map-only`, `cross-file-floor`, `nested-end-to-end`.
