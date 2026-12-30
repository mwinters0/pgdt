# I/O, memory and parallelism

Part of the decision register, [`../decisions.md`](../decisions.md), whose rules are `docs/process.md`, "The decision
register"; an entry is cited by its `D<k>` against that index. What the process may read and hold at once: the source
trait and its positioned reads, the pools a read is served from, the allowance a run states or discovers and how it is
carved into workers and buffers, and which sources recommend parallelism. `pgdt-io` holds the mechanisms; the figures
these entries rest on are `measurements.md`'s `scan-throughput-*`, `reserve` and `chunk-size` families.

### D1 The library never spawns threads by surprise
`Parallelism::default()` is `Serial`; discovery is opt-in, asked for by the CLI and by the DataFusion provider's
`ScanBudget` unless built with an allowance (`ScanBudget::new`). Rejected: a pass reading `default_workers` for a caller
who resolved no arrangement, so silence means concurrency.

### D2 A local plain file, and a local stream still being indexed, recommend a ceiling at the CPU quota; an indexed one that quota as a count
Under a ceiling a mapping pass reads as its source says (`Under`): a plain file from one, probed (D201), no count
suiting every device (D10); a stream still being indexed, its rows gathered or checked, a reader seated for each parcel
its pass has ready, the rest parked (D162). A replay takes one (`KD57`, D25). An indexed file recommends a count capped
at its pallets; a first pass over rows passed by one, a gzip's its reaches (`RT7`) up to its affinity's physical cores
(`RT27`); a fetched one, one: more connects to a third party unasked. Rejected: a plain count of one (`KD9`) or of the
quota; an indexed ceiling, no `.xz` curve being read since a block's waiting piece frees its reader (D340); an open
stream's width climbed, or a first pass's physical cores where it scans; a fetched pass's cores. Its price: statistics
(D85), where the quota's carve leaves too little. Reopens: `KD57` closing (D7); a compressed curve a probe settles.
Evidence: `scan-throughput-*`, `parallel-scan-throughput`, `gzip-first-pass`.

### D336 An archive with a compressed entry recommends what a dump compressed so does, by the widest of its streams
Each stream allows what a dump of it does (D2): one indexed its pallets, a gzip file unread its reaches and the physical
cores, any other unread one. The source recommends the most, asked at each run; where rows are gathered or checked, a
ceiling at the quota while an entry unread is stored in `SHARED_ENTRY` or more, a parcel's text packed 24 times. Each
one's bytes are told at the open, all the file has left where no place is stated. An uncompressed file beside them is
probed under a ceiling, read at a count. Why: one arrangement serves every entry (D299), and a parcel is one reader's.
Rejected: a count an entry; the quota as a count, readers billed and none seated; that line at 6 times, ordinary tables
passing it; the length a `.gz` ends with, its last member's alone; one worker where no place is stated, a long entry's
wall doubled. Reopens: P52; tables packed past 24. Code: `OpenedDump::entry_workers`. Evidence:
`an_archive_is_recommended_what_its_widest_stream_allows`, `runs/cid/51.10.2-{ceiling,review}/`.

### D201 A ceiling is probed from one, a wider width kept only past the margin over the width kept
Under `Jobs::Ceiling` a plain file's climb sets each lap's width (`Climb`), a lap that many pieces folded: a step wider
kept past `PROBE_MARGIN` over the width kept, one short of it and no loss passed through once; with none kept, the rung
under the width entered at kept at no loss; each width kept a rung on the one it beat, a shape's ladder carried across
the pass (`Ladder`), a block entered at its widest rung under the ceiling; the readers above the width parked (D162).
Why: a width is what it delivers on one shape's cost curve, never a device's name (D10); each rung beats its step down
past the margin. Rejected: stopping at the first step under the margin; a step down of half, or the width a kept one
beat, lost once a step down is kept; a popped-to width given no step down; one carry for both shapes; a lower ceiling
entered unread; the ledger lending parked readers' room, taken back from lines it lent (D157). Code:
`interior/width.rs`. Evidence: `parallel-scan-throughput`, `width/tests.rs`, `tests/climb.rs`.

### D202 The probe's margin is read once off its lap table, and judged by every sitting after
`PROBE_MARGIN` is the widest later-over-earlier p90 at spans of `PROBE_SPAN`, over its columns and widths, read off the
figure's table of laps when set, and a climb's span reads what that table reads, a width's first lap set aside as a
block's opening one is, holding pieces cut before it. Each later sitting judges it; one with a column over it re-reads
it. Why: a margin on an unnamed device is set against measured noise, never picked (D10), and one moving with each
sitting's sampling moves the probe. Its price: the climb's rungs and a step gaining under it, the ceiling's included.
Rejected: re-set to each sitting's p90; a bound picked over the p90; a margin scaled to a step's widening, the p90
bounding one width read twice whatever the step, and refusing the cold step to the ceiling still; a margin per width or
read off the pass's own noise, not one read off an instrument; a step's first lap counted, no stated row reading one.
Code: `interior/width.rs`'s `PROBE_MARGIN`, `Climb`. Evidence: `parallel-scan-throughput`.

### D203 A provider's replay takes the session's `target_partitions` as stated, on any device
The provider asks its budget for `target_partitions` readers, never the source's recommendation (D2), whatever set the
count. Why: DataFusion records no unstated count, its default the cores and `0` normalised to them, so a count the
provider chose would override one a person stated; DataFusion's own file scans split by that count on any device; a
person fits the worker count to the device by stating it (`roadmap.md`, "Two tunables fit pgdt to hardware"). The HDD's
loss at the core count is its price, beside the split's gain off a cached or solid-state file. Rejected: the replay's
floor of one; the count as a ceiling a probe climbs (D201), changing what a stated count means for this provider alone;
`pgdt sql` stating a count where none was set, no fixed one suiting every device (D10). Reopens: DataFusion recording
whether `target_partitions` was set. Code: `datafusion-pgdump`'s `table.rs`, `scan`. Evidence:
`parallel-scan-throughput`; `KD112`.

### D337 The pgdump scans of one DataFusion session draw from one budget, each from planning until its plan and streams drop
`ScanBudget` is one object a session, or the process's where a session carries none; a scan draws what the live ones
leave. What the session holds beside them (the pool's grant, resident statistics, live lines, the allocator's retention)
comes off the margin's ceiling, not the cap. Why: a join is bounded by one number, and DataFusion offers none to divide
(RT39); a plan's partition count is what its draw pays for. Rejected: a budget per registered table, which multiplies by
the tables a join names; none, each scan sized by its count, unbounded on a compressed source; drawing at `execute`,
after the replay is cut from the budget and count (D84), a unit refused and never shrunk (D4); the holdings off the
allowance itself, the margin then a fraction of less than the container's limit; off the cap too, its reserve for the
scans' own excess, none of them any of it. Price: `KD38`. Reopens: DataFusion's pool covering data sources. Code:
`budget.rs`. Evidence: its tests, `scans_draw_on_the_session_budget_and_return_it`.

### D3 The memory constants, and what each one is
`MEMORY_RESERVE` is a subtraction, not a fraction, which under-reserves the small allowances where being wrong kills the
process. `MEMORY_MARGIN_PERCENT` is a judgement about the worst rep, enforced on the count. `MEMORY_UNPOOLED_BOUND` is
read off a grid, never a per-reader term, and a new codec's resident is read against it, never argued to carry over
(`charge_model_problem`). `DEFAULT_MEMORY_BUDGET` stays small enough to decline block decode on an ordinary `.xz`;
raising it to clear that gate makes one number answer two questions. Re-setting the reserve and the bound is P23's
(`KD34`). Evidence: `reserve`, `chunk-size`, `gzip-resident`, `zstd-resident`.

### D83 `--memory` states what the process may hold; one carving serves stated and discovered
A read-buffer budget is a number no operator can size a container from, so `--memory` states what the process may hold
and `Arrangement::resolve` carves it, reserve off the top and `margin_allowance` on the count, exactly as a discovered
limit (D3); `resolve` is the only constructor an embedder has, so no pass holds a parallelism and an allowance not
carved from each other; a test states a cut's budget by `test-support`'s `arrangement_of`. Rejected: a second flag;
keeping the budget flag and giving statistics what it leaves (D85); a gathering pass handed its parallelism and
statistics allowance apart (`GatherOptions`), which two carves could pair; a test's allowance worked back through the
reserve and margin, tying cut tests to them; a `resolve` input stating a budget.
Code: `arrangement.rs`. Evidence: `reserve`.

### D157 A run's held lines draw from one ledger its arrangement carves, waiting in file order
`Arrangement::resolve` carves one `Ledger` under a found allowance: the margin's ceiling less the budget, what others
drew and what the allocator keeps (D165), a read's longest line off the ceiling, or off the cap under an estimate it
does not carve; else no limit. Statistics draw first, opened at `held`. A line waits behind earlier waiters; the
earliest unadmitted, or statistics past the room, ask later holders to give up, latest first. Why: the leftmost line
progresses, a suspended holder keeps its buffer, statistics never hang on a line. Alone, the earliest passes the room,
never asked, up to the floor (D161), once later readers park (D163). Rejected: dropping a waiter's buffer; giving up on
every wait; a bound per worker; the cap, lending the margin; a fixed split; first come; `held` off the room, a back-fill
billed twice; an uncarved estimate's room unmargined, past halving; waking only the next waiter, the admission test
keeping file order, not the wake. Code: `ledger.rs`. Evidence: `ledger/tests.rs`.

### D160 A read over mapped blocks carves its longest line at its query's factor, then plans under that arrangement
`Table::line_charge` answers the longest line of the blocks the read holds rows of, at its query's factor, zero where a
`COPY` block's fits its chunk (a run's, D187); `pgdt query` and each provider scan carve it
(`ArrangementRequest::line_charge`, D157), and `Table::plan` takes that arrangement whole; a live scan's charge is each
later draw's `held`. A block pruned whole, or whose plan reads no field but a run's (D187), is passed over, its long
rows streamed whatever a dynamic filter reads (D138). Why: the line fits beside its readers, lent by no later scan's
ledger; a count and a ledger meet only as carved together (D83). Rejected: a kept run's own longest, unbounded by a
block's record; asking a dynamic filter, arriving after the draw (D95); a ledger in `QueryOptions`; one per session, for
`KD38`'s slack; `line_charge` handing `plan` the blocks it resolved and pruned, neither reading a byte nor on a row's
path. Code: `line_charge`, `ScanBudget::draw`. Evidence: `tests/ledger.rs`, `budget.rs`.

### D161 A line one reader cannot hold is refused at the floor, whatever the count, a mapped read before its first byte
`Arrangement::resolve` gives a limited ledger a `Floor`: the cap, or the margin's ceiling where higher, less what others
drew, one reader's budget and what the allocator keeps, never under the room, less the statistics and other scans' line
charges carved beside it, an estimate's too. A draw past it is refused wherever its line lies (`LineOutgrowsMemory`,
naming those), and `TablePartitions::new` holds the longest line against it. Why: parked down to one reader, that is all
a line can have, at any `--jobs`; a holding ignored is an OOM kill. Rejected: the room at the resolved count; a pool's
grant, which may pass the allowance; all a parse's statistics may hold; their yielding to a line, or their draw, by
timing; the cap alone, refusing a line the ledger lends; refusing only the earliest. Code: `one_reader_leaves`.
Evidence: `arrangement/tests.rs`, `tests/ledger.rs`.

### D211 A memory refusal ends in the least allowance its own carve admits it at, and names where it came from
`Ledger::refusal` names a run's rows apart from a line (`Holding`, D190's term) and ends in the least allowance of its
kind whose floor holds the charge (`least_admitting`), the request carved again with nothing else moved, in binary units
(`pgdt_core::amount`), that one rounded up. Where it came from (`AllowanceFrom`) says what to raise; a front end spells
its flag or setting only where it was stated. Why: a number a user can act on is the carve's own, which no front end can
rebuild; a discovered allowance is the limit or the machine's, which a flag past it does not move. Rejected: the
floor's shortfall added to the allowance (the reserve, the margin and a reader's budget move with it); a search
assuming the floor monotone, which it is not across the ramp where one reader's budget grows with the cap
(`ramp_end`); decimal units beside a flag reading `m` as binary. Code: `least_admitting`, `parse_bytes`. Evidence:
`a_refusal_names_the_least_allowance_that_reads_it`, `a_floor_rises_with_its_allowance`.

### D187 A held tuple's row is mapped past its chunk and charged at twice the unit, read as its reader's line
A run's rows leave their buffer for a mapping (D139) where a line's rows and a tuple's could pass the chunk, reserved at
those and `RUN_ROW_FACTOR` times the tuple. A line a run holds past its chunk, or one opening `INSERT INTO`, is charged
its bytes and that bound charged as the line its reader reads (`held_charge`): by a pass's draw (D158) and a query's
plan (D160), whatever the plan decodes, the scanner holding a run's units regardless. Why: the row lies beside the unit
until the next line, a batch decoding it. Rejected: a doubling `Vec` (its outgrown block, and under the purge delay the
rest); one reserved at the bound (the allocator keeps it, D165); the row's exact length drawn as the tuple closes
(waiting holding the unit, D158) or counted absorb by absorb (escape counting on the scan `KD9` thins); the factor on
the unit alone (a decode reserves off the escaped field, D154). Code: `Written`, `held_charge`, `held_line`. Evidence:
`a_held_tuple_is_charged_with_the_row_it_is_written_as`, `long-line-resident`.

### D188 A run's largest row excess is recorded, and a query carves it beside its block's longest line
Every pass mapping a run records the most a row passes `RUN_ROW_FACTOR` times its tuple by, at that tuple's `(`
(`BlockRecord::row_excess`), off the row it writes anyway, a checked one sized (D193); a query's plan charges it read as
its line, beside the block's longest line or the chunk's rows where that fits its chunk (`held_line`), so the floor
refuses it before a byte (D161). Why: a tuple's draw is what its reader holds and its excess (D189), its reader's line
bounded only by the longest. Rejected: the larger of the two (short where the tuple is held past its chunk); a block's
frontier of holds and excesses, exact at any chunk: a record of no fixed size, gaining only on forms `pg_dump` never
writes; a static factor on every unit, charging real dumps' for forms it never holds; the excess left to the live draw,
met mid-read; sizing a written row again to record it. Code: `Excess`, `held_line`. Evidence:
`a_run_s_end_states_its_largest_row_excess`, `a_run_s_largest_row_excess_is_carved_beside_its_longest_line`.

### D189 A row past twice its tuple is sized at its `)`, its reader stopped at its `(` to draw the excess first
Where its loop draws, a reader sizes a tuple its lexer met an `X''` string, an exponent or, in a run holding an
object-identifier column, a negative number in (`may_pass_its_bound`), counting its row unwritten (`Sizing`); one
passing `RUN_ROW_FACTOR` times it stops the reader at its `(` and ends the chunk. The next absorb draws the excess
as a line, keyed at the `(` (`absorbing_charge`). Why: the row's bytes exist only once written, and a waiting draw
holds no unit or chunk (D158); stops cost only forms `pg_dump` never writes. Rejected: drawing after the write;
sizing every tuple; stopping only where the draw waits (a `(` the read holds is reread only then, `admitted` polling
once); a carry kept from the `(`, given up on a wait (a `Leftover` not `Waiting`, joining the next line, nor
`Unit`, its bytes unscanned); waiting at the `)`. Code: `Closing::stops`, `ChunkEvents::stop`.
Evidence: `a_loop_drawing_a_row_s_excess_stops_at_its_tuple_and_reads_as_one_drawing_none`,
`a_row_s_excess_is_drawn_before_it_is_written`.

### D190 A run's reader is charged its line's rows at twice its chunk, carved by a query for each reader
A line within its chunk writes rows up to `RUN_ROW_FACTOR` times the chunk but for a row's excess (D189), held until the
next line. Where a read holds a run's block that term, read as a line at its factor, is each reader's term
(`reader_charge`): no run's line charge is less (`held_line`), a held line's passing it, and the arrangement carves it
for each reader but the line's (`ArrangementRequest::reader_charge`) off the ceiling the count is solved against, an
uncarved half-available estimate's cap, statistics' room. Why: the rows are a reader's, not the reserve's (D3), and the
floor refuses a reader unable to hold them before a byte (D161). Rejected: a term on every reader, moving a `COPY`
dump's carve for a form it never holds; the term in the budget, which a source's pools spend; carving it for the line's
reader, whose line charge holds it; exact rows (unrecorded). Code: `reader_charge`, `Lines`. Evidence:
`a_reader_charge_is_carved_for_every_reader_but_the_line_s`, `a_run_s_reader_is_charged_its_line_s_rows`.

### D191 A run's reader draws its line's rows at each chunk it reads a run in, stopping at a run's opening line
Where its loop draws, a reader whose carried line writes a run's rows (`writes_rows`) draws D190's term at each absorb,
keyed where what it holds begins, a held line's charge passing it, an excess beside (`absorbing_charge`); a chunk
absorbed outside a run releases it. A scanner absorbed outside one stops at the first run opening line it meets
(`rows_drawn`), at most once a chunk, the next absorb drawing the term; a replay draws it again past each batch it
emits in a run (`hold_again`). Why: a run opening in a chunk writes rows no absorb drew for, held by the scanner until
the chunk's events run out. Rejected: searching a chunk read outside a run for `INSERT INTO ` (DDL searched twice, a
body's text drawing, a `COPY` dump's charge moved); a replay drawing off its plan beside a pass's stop; keying the term
at the run's start, its earliest line all run long. Code: `draw_absorbed`, `Scanner::rows_drawn`. Evidence:
`a_drawing_loop_stops_at_a_run_s_opening_line`, `a_run_s_reader_draws_its_line_s_rows_per_chunk`.

### D162 A parked reader's pool share is given back as it parks; the budget and the arm stand
A reader parks holding no read or parcel (`ParkedReader`), and its dump's owner sizes its pools for the readers still
reading (`Seats`): the parcel pool's depth, with a first pass's parcels ahead (D344), and a plain source's chunk pool's
are theirs (but `KD203`), retained parcels drained to one below it at the park, and any pool's free buffers over a
lowered limit dropped then. One with no piece of an open stream ready parks holding nothing, so drains none
(`UnseatedReaders`). Why: a ledger lending a parked reader's term needs its bytes gone now, not at the next
decode. Rejected: registering a narrower run (D324), which moves the budget `parcel_path` and the cut read mid-run; the
decode budget's chunk pool shrinking per reader, its depth flat in the count, its readers seated by the parcel pool
(`KD24`); a count the pass sets, which concurrent parkers overwrite; giving up its carry, billed under its chunk term.
Code: `Holdings::park`, `ParcelCache::give_back`. Evidence: `parcels/tests.rs`, `pool/tests.rs`.

### D324 A run registers its readers with its dump's owner, which sums the runs reading
A scan of a table, or a mapping pass, is one `ReadingRun`, its reader count and budget together, which each reader
registers with its dump's owner (D327), and an archive's compressed entry for its decode, until it ends, however it
ends. Each counts a run once, whoever passes it, and sums the runs' readers and bytes for its pools and decoders; the
largest budget decides the arm. A run's end trims them to what those left need, the last's to the default budget and no
decoder, a decode outliving it too. Why: two runs overwrote each other's count and budget. Rejected: a reader
registering itself alone, budgets being a run's (`KD21`); the sum deciding the arm, two runs on one neither was planned
for; reads seen past the last count announced, the budget the last run's. Reopens: runs at once read past their bills, a
small one beside a large able to hold a parcel and decoder past its own. Code: `source/runs.rs`, `announce_read_loop`.
Evidence: `runs/tests.rs`, `two_runs_reading_at_once_each_keep_a_decoder_a_reader`.

### D327 An opened dump's sources read into its owner's pools, one a read unit, and travel paired with it
`pgdt_io::open` answers the root source and a `Holdings` as one `OwnedSource`; every source of the dump is built over
it, which holds its pools: stored bytes' one, entries' plaintext another, its compressed sources' one decode budget
(D332). Runs register, park, state read size and wait to it alone, the guard telling an entry's pass. A source built
over one pairs with it (sealed `BuiltOver`); a wrapper keeps its inner's and one over none takes a fresh one
(`Ownerless`), on unchecked contracts; any a fresh one, the suite alone (`unseated`). Why: each entry held a pool sized
to the whole run, read by one reader; a decode holds its plaintext while asking for input (D5). Rejected: one pool; an
accessor or the pool's hints on `ByteRangeSource`; the owner beside the source; a hand-over replaying runs. Reopens: an
archive's figure slower for one free list. Code: `source/holdings/`. Evidence: `bills.rs`, `holdings/tests.rs`.

### D332 Every compressed source of a dump draws from its owner's one decode budget
Every compressed source built over an owner (D327), a first pass among them, draws from the one `DecodeBudget` it holds:
a chunk pool, a parcel cache, the standing decoders. A parcel retained or in flight, and a decoder standing, is keyed by
its stream's index, the `Arc` its source decodes by, and its number; one a pass files ahead (D295) by its filing till
the index is built. What a reader is charged and the arm it takes are its stream's own (`StreamCharge`); the parcel pool
counts its slots at the widest parcel decoded into it. Why: a query's plan holds a source a block, each filling every
seated run's bytes. Rejected: the budget divided among live sources, starving the one read; a key by the stream's name,
two indexes of it cut apart; a charge at the widest stream open, sending a narrow one's down the piecewise arm. Reopens:
a smaller run after a wide stream's short of slots. Code: `Holdings::decoding`, `parcels.rs`, `charge.rs`. Evidence:
`bills.rs`, `every_compressed_source_of_a_dump_draws_from_one_budget`.

### D343 A piece read by chunks holds the parcel it is in from one to the next, by a read its reader asks for
An uncompressed custom entry in a file compressed whole is read in chunks copied out of a parcel no view keeps, so its
advice is `PartitionRead::Holding`, and an `INSERT` run's piece reads by chunks over any source. Its `ReaderThread` has
the file's read keep that parcel, the one it is billed, let go before another is claimed and where its chunk is dropped
to wait or park (D5, D162), no framed byte asked for past the chunk's or a block head's. No other's does, nor the
leader's on a run's piece. Why: unheld it is one gone by, dropped and decoded again (D342). Rejected: the last framed
read's view kept, each read claiming still; `BlockingRead::holding` a default, a wrapper holding none in silence; an
entry telling no place; a run read a parcel at a time, every row drawn for (D191). Where a source declines a reader's
own read (D280) none is held and a run's fold tells no place. Code: `ParcelHold`, `ReaderThread::let_go`,
`Pieces::tells`. Evidence: `tests/parcels_alive.rs`, `a_reader_waiting_or_parked_holds_no_parcel`.

### D342 A fold tells its source how far it has come, and a compressed one keeps the parcels still wanted
`hint_folded` states the byte a fold has come to, at its end ahead of the wait for the rest. The parcel cache drops, by
use, those behind it and other streams', then those ahead nobody wants, inside a pallet or the first of several both its
reads have taken and nobody views, then the other firsts, furthest first, and with them any not behind a first pass
filed (D295) that is unread; the one it stands in last, until read. Begun over an open stream (D345), all not behind are
wanted. With no fold, by use. Why: a block ends with more decoded past it than is kept, and a pallet's first is read
twice, by its piece and for the last line before. Rejected: on the advice, whose asking announces nothing (D7); the
order read off the parcel decoded; more parcels kept, past the bill; the furthest ahead first, or such a first kept; a
pallet's only parcel dropped so, the next block's. Reopens: a fold over several streams. Code:
`Retention::first_dropped`, `interior.rs`'s `Folded`. Evidence: `parcels_alive.rs`, `parcels/tests.rs`.

### D330 What a dump is, is asked of the opened dump, its indexes by stream with it, a source answering for reads alone
`OpenedDump`, which a dump's owner carries (D327), answers what identifies it (`Identity`), a directory's files, what a
reader of its entries is charged (D306) and each compressed stream's index, laid out as the cache's table.
`ByteRangeSource` keeps what a reader and a planner ask. A compressed source files its codec, and a first pass over the
file what answers its index until it hands over, called with the table unlocked, a pass handing over under the lock it
answers under. A fetched compressed source is built over its transport's owner, a dump having one. Why: a source over
another would forward all of it, a forgotten forward compiling and answering a default. Rejected: an index filed by
value, stale as a pass reads on or copied at each read. Code: `source/holdings/dump.rs`, `source/identity.rs`. Evidence:
`holdings/dump/tests.rs`.

### D163 Lines and statistics past the room park the latest readers; a line alone is admitted once they have
Where lines and statistics hold past the room, the standing readers after the earliest busy line park, latest first, as
few as cover it (one more, D340): the carve's fall (`Terms`) less what each parked keeps, to its batch term, a
sub-stream its batch, views re-owned; a line alone past it is admitted once they have parked or left. A park holds no
read (D162). Why: the floor is the room and what others free (D161); a park gives back at once, a give-up at its
holder's next draw. Rejected: admitting it first; parking only behind a line alone; asking a reader whose line waits,
which waits on it, or one at a yield, unpolled under a merge; emitting its batch, which a consumer may hold; dropping
it, rewinding its rows; crediting its span whole, admitting past the room, or the chunk alone, past need; keeping views
no carve states (`KD23`), or a read, credited; never asking one holding rows; crediting an unscaled term (`KD21`). Code:
`ledger/park.rs`, `draw_absorbed`, `replay`. Evidence: `ledger/tests.rs`, `tests/ledger.rs`.

### D4 A budget is solved against a source's cost, never divided by it
`WorkerMemory` carries a per-worker term, a shared pool term (`affords`, `at`) and a line (D340), or a pass's (D344):
the parcel pool's retention list is flat below `POOL_DEPTH` and a parcel per reader above, which no scalar expresses.
`BufferPool` is bounded in bytes, floored at one slot; a parcel one reader's budget cannot hold is never decoded whole,
never shrunk (`StreamCharge::affordable`, D15). A pool each of whose readers holds one buffer while it reads seats them
(`Seats::depth`): the parcel pool and the owner's chunk pools are `POOL_DEPTH` or the readers still reading deep, the
parcel pool deeper while a first pass files ahead (D344), the decode budget's chunk pool `POOL_DEPTH`, its readers
seated by the parcel pool. Rejected: a plain chunk pool held at `POOL_DEPTH`, its readers past four waiting on slots the
budget affords (`measure.py --slot-recipe`); capping plain mapping readers at the slots, which builds that ceiling in.
Evidence: `reserve`, `parallel-peak-rss`, `local/tests.rs`.

### D344 A first pass is billed once, its parcels ahead with it, and each worker beside it a parcel and a read
A mapping pass runs one first pass at a time, so its bill (`WorkerMemory`) is that pass once: two decodes, scratch, and,
past one worker, the parcels ahead (`PARCELS_AHEAD`) and a read's buffer, past two a line (D340); and each worker beside
it a parcel and the buffer a read crossing out of one is joined in. Gzip's tasks are billed apart (`TasksAhead`), one
for each worker but the pass's and, filing ahead, one reader: a thread that scans leaves held what its task decoded. By
its `RowWork`, a run neither gathering nor checking its rows files nothing ahead, and an archive's replay runs a pass a
reader. The carve, the advice and `runs_ahead` are one formula. A park lends no parcel ahead and no task. Rejected: a
pass a worker; one reader billed until several are seated, a back-fill reading in that budget (`KD267`); a thread billed
the dearer of a task and a parcel. Left: a fetched pass's (`KD235`). Code: `worker_memory.rs`, `EntryCharge::memory`.
Evidence: `one_pass_is_billed_once_whatever_the_count`, `tests/ahead.rs`.

### D5 A wait is a permission the read loop grants
`NeverWait` is the default and allocates past the budget. Only the interior split grants `MayWait` (`granting_wait`,
around a `COPY` region and an `INSERT` run), restoring it on exit, and each top-level loop announces `NeverWait`
(`announce_read_loop`), a dropped region's included: each leader worker holds one read, so a blocked one waits on a
sibling that finishes. A loop retaining into a batch holds the buffers it would wait on, and the parcel pool never waits
whatever the loop said, nor does an indexed fetched source's read, its buffer taken on the runtime's own task
(`obtain_now`). Rejected: gating on `Parallelism`.

### D6 `ByteRangeSource` mirrors `object_store` and is dyn-compatible
`read_range`/`extent`, and `Identity`'s `modified` (D330), mirror `object_store`'s `get_range`/`head`, so a remote
source is additive behind a feature without the dependency; futures are boxed, so the trait is dyn-compatible and
wrappers compose. `extent()` is `Exact` or `Open`, a type rather than a size beside a flag, so each site needing the end
says what it does without one. Rejected: generics per command; `enum AnySource`; `size()` beside a flag each site must
remember; a counting pre-pass; an `Unscanned` tail to the bound, which each save re-reads, or open-ended, a case for
every span consumer.

### D280 A source's synchronous read is optional, one body with its async read; a fetched source declines
`blocking_read` hands a reader's blocking thread a read made there: a chunk is read and scanned on one thread. A source
giving one answers async reads by that body on a blocking thread, or inline over a directory's decoded `toc.dat`, so the
two cannot drift: the plain file; the local compressed file, decoding on the caller's thread (D14); a local first pass,
its frontier on the caller's thread, or its own where it runs ahead, under its lock until it hands over, then the
indexed source's (D126); an archive's entry. A tar's member has two (D314). Rejected: one on every source, a fetched one
holding its reader's thread on the network and racing the run's cancellation; a second body beside the async one, free
to disagree; a first pass declining, a crossing on that source's one reader. Reopens: a reading pricing a fetched
reader's crossing. Code: `ByteRangeSource::blocking_read`. Evidence:
`a_blocking_read_answers_what_the_async_read_answers_on_either_arm`,
`a_local_pass_reads_on_the_calling_thread_until_it_hands_over`.

### D281 One thread reads and scans a chunk: a reader's synchronous stretches are jobs on a thread it keeps
A reader holds a `ReaderThread`, each synchronous stretch a job on it: a chunk's scan, then the next chunk's read (D280)
and draw, scanning on where the draw waits on nothing. A draw that would wait, park or give up ends the job, a pending
one reaching the runtime registered, as every other await does (D157, D158, D163). Why: a chunk scanned in another cache
domain than wrote it pays the crossing in its line search (`threading.md`); one thread places it on any topology. A
parcel another thread decoded, a first pass's ahead (D295) too, pays it. Rejected: a read job and a scan job a chunk
(`chunk-size`); a pending draw dropped and redrawn, a later line taking its room; affinity or a scheduler knob (D1,
D12); a pool per domain; a `Holder` in `ChunkedRunPiece`. Reopens: a placement sitting reading a reader's chunks
crossing domains on its kept thread as a pool's did. Code: `kept/reader.rs`, `read_here`, `draw_here`, `Holder::begin`.
Evidence: the readers' `…_on_one_thread` and `…_ends_on_a_draw_that_waits` tests.

### D7 `partitions()` says where and at what cost, never whether
The same file is worth cutting for extraction and not for discovery, so the caller decides. Past a region of open
extent no pass places (D345), and one ending in the chunk its caller holds (D341), the scheduler refuses only a
source advising one partition and on memory: a budget affording one reader, and a floor against the file's remainder,
erring serial. It is asked at a chunk and under a budget, as what a reader costs is at a chunk, and answers for those,
announcing nothing: a plan is made while another run reads the source. Rejected: `Anywhere` as "stay serial"; a plan
announcing its terms before it asks, which resizes that run's pools and moves the arm its reads take. Evidence:
`a_plans_question_is_answered_under_its_own_terms_and_moves_no_pool`.

### D8 The cut is one pallet wide, sized apart from the charge
`BOUNDARIED_PARTITION_PALLETS = 1`, and every source's cut (`piece_end`) is sized apart from its charge
(`partition_bytes`), so a change to one cannot move the other: a plain file's piece is `PLAIN_PARTITION_CHUNKS` chunks
within `POOL_MAX_BYTES`, capping a tail read's re-read, and its reader is billed the one chunk it holds
(`Partitioning::anywhere`). A wider cut saves no decode of a tail read's parcel, a miss on one in flight costing none
(`ParcelCache::claim`), and costs granularity. Rejected: a wider cut; deriving the width from the charge; a plain piece
billed whole, which stopped its readers at the default budget over a bill nothing held. A wider cut would spread what a
piece waits for its neighbour's parcel, its reader freed meanwhile (D340). Evidence: `partition/tests.rs`,
`parallel-scan-throughput`.

### D325 Each read of a piece's own rows ends where the parcel it begins in does, so a piece holds the parcel it is in
A parcel-path source's advice carries where its parcels start beside its pallets (`PartitionRead::Whole`), and a `COPY`
piece reads its rows a parcel at a time, a chunk at a time past its limit. Each read is a slice, so no parcel a piece is
in is dropped to be decoded again, whatever the cache drops first (D342), and none is put together out of two, in a
buffer a parcel long which a reader is billed as a chunk. Rejected: billing that buffer, a charge on every run for a
copy none needs; chunks past the first read, the parcel viewed by none between two; the cache told which parcels are
read, a second record of the bill; the parcel's end a method of the source, which each source reading through another
must pass on and one that does not answers wrong in silence. An `INSERT` run's piece reads by chunks, none crossing its
limit, its parcel held by its read (D343). Code: `PartitionRead::next_len`, `Reads::len`, `own_reads_to`. Evidence:
`own_reads_stay_in_their_parcels`, `tests/parcels_alive.rs`, `zstd-resident`.

### D10 mmap, `fadvise` and double-buffered readahead are refused
Positioned reads on `spawn_blocking` or a reader's own thread (D280), one chunk at a time, into pooled buffers. Refused:
mmap, `fadvise` and double-buffered readahead, since a cold `COPY` scan already sits at the device's delivery on every
device measured; mmap also bypasses the trait, faults uninterruptibly and errors as `SIGBUS`.
`SCAN_CHUNK_DEFAULT_SIZE_BYTES` is shipped, not probed: rotational detection is masked in containers and undefined over
LVM/NFS. Reopens: parse CPU exceeding read time, which an `INSERT` run on the NVMe meets (`KD9`) and a default `parse`
there may (P23). Evidence: `scan-throughput-*`, `chunk-size`, `allocator`.

### D11 Limit discovery takes a root; the seam is crate-private
`discover_memory_limit_in` reads the cgroup limit (RT3, RT5) under a filesystem root, because the arms worth pinning are
ones no machine is more than one of; an embedder discovers at `/` (`Allowance::discover`) or states an allowance, so the
root-taking readers are crate-private (D106). With no limit found, `pgdt` caps a source recommending a charge at half of
`MemAvailable` (RT8), untuned, and not one recommending none; a request carving that estimate (`carve_estimate`, the
provider's) carves half as an allowance. With `MemAvailable` unreadable `DEFAULT_MEMORY_BUDGET` is the estimate,
unstated not being unlimited: a cap, which a carving request draws down by what others drew. Rejected: an env var
overriding the root; the seam public for tests alone; refusing such a recommendation; the default as a cap per scan,
which multiplies; carving the estimate once a line is charged, so a one-byte line costs the margin and
`MEMORY_UNPOOLED_BOUND` in readers.

### D12 Workers are `spawn_blocking`; no runtime flavour is imposed
The library keeps `tokio` at `rt`+`sync` and imposes no runtime flavour, its work being `spawn_blocking`; `pgdt`'s own
commands run `current_thread`, so thread count follows dispatched work, not CPUs, and `sql` runs DataFusion's. Rejected:
a thread pool of our own; `rayon`. Consequence: cancellation is cooperative (D26).

### D13 The allocator is the binary's choice; the one binary composes DataFusion's CLI and links mimalloc
No `#[global_allocator]` in a library. `pgdt` is the one binary, composing `datafusion-cli-pgdump` as `sql`
unconditionally so every figure times what ships, and links mimalloc as that CLI does, without `override`: C keeps
libc's `malloc` (`KD109`). Its purge delay is the binary's default (D166). Rejected: the platform allocator, or
`override`, off DataFusion's path; `mallopt(M_ARENA_MAX)`, binding C's arenas alone (RT10) and overwriting
`MALLOC_ARENA_MAX`; DataFusion behind a feature, or a second binary; a library constant re-set for a term one allocator
alone holds. Reopens: a contention figure; a mimalloc-only gate failure no library change or option reaches. Evidence:
`allocator`.

### D166 `pgdt` sets mimalloc's purge delay first in `main`, a default the environment overrides
`alloc::configure` sets `PURGE_DELAY_MS` before a second thread exists, `MIMALLOC_PURGE_DELAY` overriding it; an
embedder linking mimalloc keeps its own. Why: what a scan frees stays resident until its purge, so the delay bounds it
for every buffer at once, D165 billing what it keeps; a zero delay pays each purge in system time on scans decoding
rows, this one buying much of it back. Rejected: mimalloc's default, keeping more; zero; a shorter delay, resolved
slower on more rows; a longer one, keeping more on the reference run, unless `RETAINED_BOUND`'s grid is re-read; a delay
fitted under one run's allowance; setting it at compile time (v3's `options.c` has no define, and neither
`libmimalloc-sys` nor `mimalloc` an option); setting the variable in `main`, read as the process loaded; pricing it in
`instructions:u`, blind to a purge's `madvise` and faults. Reopens: a figure where another delay's speed outweighs what
it keeps. Evidence: `purge-delay`, `purge-delay-resident`, `runs/p33.32.1-query-grid-20261118-0341/`.

### D165 What the allocator keeps of what it frees is one bound the binary states, held beside every arrangement
What mimalloc keeps under `pgdt`'s purge delay is one bound the binary states (`RETAINED_BOUND`); an embedder states its
allocator's, or none. It comes off the margin's ceiling, the ledger's room and the floor. It is read off a reader-count
grid as `MEMORY_UNPOOLED_BOUND` is (D3). Why: the allocator is the binary's (D13); what it keeps moves with the cut, not
the count. Rejected: a term per reader; the count one run's allowance carves; a library constant; the margin, which runs
overrun; off all but the floor, as a grant, a holding ignored there being an OOM kill (D161); a floor term read at a
carved floor, a parked one keeping what its readers freed. Reopens: a workload keeping more; a parked floor run at the
shipped delay, no repartition, two steps under it over a zero delay; P23 re-fitting `MEMORY_UNPOOLED_BOUND` and
`MEMORY_RESERVE` net of it. Code: `alloc.rs`, `ArrangementRequest::retained`. Evidence:
`runs/p33.34-delay-readers-20261118/`, `runs/p33.7-strict-floor-20261119-0050/`, `arrangement/tests.rs`.
