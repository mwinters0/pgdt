# P51 — A first parse shared among readers

**Specified**, grilled with the maintainer 2026-12-27, and complete; its notes are
[`../status/roadmap-P51-first-parse-notes.md`](../status/roadmap-P51-first-parse-notes.md).

## What it does, and why

Until a compressed stream's first decode meets its end, its length is unknown, so one reader scans it and gathers its
statistics: an archive's entry, and a plain dump through gzip, zstd or lz4, alike. At the default level that reader's
work on the rows is the floor and the decode beside it the lesser part. A gzip dump's tasks inflating ahead gain it
little there, and a zstd or lz4 dump gains nothing from a second worker.

P51 has one decode go forward while several readers scan its text, folded in file order as an indexed block's pieces
are, by one scheduler for both. It is every compressed dump's gain and not an archive's alone. It rebuilds the loop
that hands a block's pieces out, so it also takes what is known to be wrong in that loop.

**It is a phase of the archive arc** ([`roadmap.md`](roadmap.md), "The archive arc"): what it joins and removes comes
first, and each thing it takes on rests on a named finding, cited where it is settled below.

## What it joins, removes and adds

- **Joins**: a `COPY` block's loop and an `INSERT` run's, one fold for both; the fold of an indexed block and of a
  stream still being indexed, one scheduler.
- **Removes**: the decline of an open extent and its report as a source's bound; a first pass's "one partition until
  the end"; the drained window and its re-anchoring; the bill of a whole pass to every worker of a zstd or lz4 first
  parse; the condition that a block merges its row groups only while no piece is alive.
- **Adds**: a driver that runs a pass's frontier ahead of its readers. One worker, and a block whose rows nothing
  reads field by field, keep the decode inside the reader's read, so a pass has two drivers.

## Settled

### How a stream's text reaches its readers

- **Handed, and nothing else.** One forward decode runs ahead of the scan on a thread it keeps, and readers take its
  text, which crosses threads once. A gzip task's text crosses twice, the pass's thread copying it into the parcel
  ("D347"). One supplier of text serves every codec and every entry. *Rejected:* fused, the gzip task that inflated a chunk scanning it, which
  crosses nothing: its prototype read slower than handed at every count, and where its handicap was small still spent
  more CPU and held more ("What the prototype read"). *Reopens:* a crossing found to cost more than that probe read.
- **A reader is handed a piece of the stream's text and scans it itself**, resynchronising at a line end as a block's
  piece does. Pieces ahead of the leader are guessed to lie inside the open block, and what lies past its terminator
  is discarded and read by the serial scan. *Rejected:* the leader scanning structure and handing out rows cut at line
  starts, which guesses nothing but cannot serve an indexed block, whose readers each decode their own text, so is a
  second scheduler.
- **The text meets its readers in the owner's parcel cache** ([`decisions.md`](decisions.md), "D332"). A pass files
  each parcel it decodes under its stream and number; a reader of an open stream claims one as a reader of an indexed
  one does. Who fills a parcel is the only difference: its reader from a checkpoint, or the frontier. *Rejected:* a
  queue of the pass's own, a second store of the same text with its own bound and bill.
- **Text is shared wherever a block's rows are read field by field, gathered or checked.** One reader, the decode
  inside its read, stays only where a block is neither tracked nor checked, as every block is at the metadata level
  short of a strict parse: there a crossing costs about what the whole scan does. A strict check is the work a
  crossing is weighed against, as gathering is.
- **What the threading decisions keep**: the decode's state stays on one thread ("D126"), and a reader scans a parcel
  on the thread it keeps ("D281"). **What they give up**: a zstd or lz4 frontier decodes ahead of its readers at the
  more than one worker where rows are gathered or checked, which "D295" refused on a sitting read at the metadata
  level, and a parcel is scanned in another thread than decoded it.

### The scheduler

- **A rolling fold.** Pieces tile a block lazily at the source's boundaries, as many in flight as the width counts, and
  they fold in file order as they finish. Nothing drains, every piece but a block's first resynchronises, and none is
  re-anchored. It reopens "D52"'s refusal of splitting ahead of the leader. *Rejected:* windows kept, the last piece
  leaving its unfinished line to the next window's first, which keeps a barrier and gives a window's last piece an
  ending of its own; pieces of several pallets, which spread the wait and "D8" refused. Why a queue and not a barrier:
  an open stream has no window to cut, its text arriving a parcel at a time, and P52's pieces of several entries fit a
  queue in file order.
- **A piece counts against the width until its own rows are read**, over a source cut at its pallets: with only its last
  line left, in its neighbour's parcel, it frees its reader to decode, one such piece out past the width at most. It is
  a block's part of `KD252`, and a run's once its loop is the fold's. *Rejected:* one piece more out whatever the pieces
  are doing, a worker past the count stated wherever none waits, and two pieces where a block is entered at one; every
  piece whose rows are read, which a slow piece would no longer stop; that line finished by the fold out of what the
  neighbour skips, a second path for a joined line; the source saying which reader waits, a method on it.
- **A block whose end neither the map nor its own source states is entered one piece wide, and read one piece wider at
  each piece folded** with no terminator, up to the width, so the pieces out past its end are no more than it has
  folded, and one over a source cut at its pallets, where a piece whose own rows are read counts no more. A block of a
  few pieces takes about three or four piece-times where a full window took one. *Rejected:* the width doubled at each
  piece folded, twenty-four out by a block's fifth; no ramp, every reader's first chunk read past each block of a few
  pieces; siblings stopped at the terminator, the waste being each sibling's first chunk.
- **A block whose end is stated is entered at the width, and no piece of it is cut past that end**: one read again, by
  its map, and an archive's block whose entry's length is known, by its source. The end says where cutting stops and how
  wide the block is entered, never whether it is offered, and each refusal stays what it is, a changed file's among
  them.
- **A block whose end is in the chunk the leader holds is the leader's**, read on by the serial loop, so a dump of
  blocks shorter than a chunk is read about twice at most and not two chunks a block; an `INSERT` run is held to the
  same. A block or run that chunk does not hold whole costs at most about two chunks past itself: a dump of blocks just
  over one chunk is read about three times, one of several chunks about twice. *Rejected:* the leader's chunk handed to
  the first piece as well, which brings those three times down to two over an eighth of a piece's width, for a parcel
  held beside the readers that no charge bills.
- **A compressed dump of blocks a few pallets long is no slower at four readers than at one**, though each piece read
  past a block's end is a decode, of a pallet the next block reads too. It is a slice before the open stream's, which
  files its parcels in the same cache.
- **No parcel a reader is in the middle of is dropped for the place a fold tells**, so blocks over pallets of several
  parcels are read no slower than where the parcels are dropped by use alone. It holds for an `INSERT` run's piece, which
  reads by chunks from its start, before a run's fold tells its place. **And for a framed entry's**, an uncompressed
  custom archive's inside a whole-file codec, whose piece reads by chunks while its place is told: such a piece holds
  the parcel it is in from one chunk to the next, the one its reader is billed. It holds one and lets go before it claims
  another, wherever its loop drops a chunk to wait, a park or a draw, and as it ends; over a file that is not compressed
  it holds nothing between reads ("D5"). *Rejected:* the drop by use alone put back, four
  readers slower than one again over blocks a few pallets long; the cache told which parcels are being read, a second
  record of what a reader is billed for; a framed entry telling no place, a first then decoded again at nearly every
  pallet, and its parcels ordered by use alone in an open stream.
- **A parcel somebody still wants is kept past one nobody does.** Over pallets of several parcels each pallet's first is
  wanted twice, by its own piece and by the last line of the piece before, and those a piece has gone by are wanted by
  nobody; dropped by nearness to the fold, it is decoded again at nearly every pallet, and a reader can lose its place
  in another for it. So a drain drops, in order: by use, the parcels behind the fold and other streams'; by use, those
  ahead that nobody wants, one inside a pallet that a piece has gone by and, in a pallet of several parcels, its first
  once both those reads have come for it and nobody views it; then each pallet's first, the furthest first. Where a
  pallet is one parcel every parcel is a first, and by the condition those past a block's end that its pieces have read
  would go nearest first, the next block's third among them. The one the fold stands in
  is wanted, and dropped last, while the fold is strictly inside it and no read has come for it since; at its very start
  it is wanted only until its own piece takes it, which a block entered one piece wide may not have cut yet. It amends
  "D342", keeps as many parcels, and leaves a source no fold reads dropping by use. *Rejected:* no piece past the width
  over such pallets, a reader waiting again where a decode is dearest and the first decoded twice still; room for that
  decode beside the readers', the bill wider by one; a first both have taken kept until the fold is past it, one still
  wanted decoded again for it; such a first dropped while it is viewed, which frees no slot and puts one more parcel
  past the bill; the source told that a place is a block's end, so that a claim made before it is forgotten there, level
  on every file with the condition's scope and a wider contract for it, reopened if an open stream's short blocks are
  found to decode parcels again past an end. Who wants a parcel, until when, and what is unread is
  [2026-12-28](../status/history/2026-12-28.md)'s, "Who wants a retained parcel". **It binds an open stream too**: no
  parcel a pass filed and no reader has taken is dropped for one nobody wants, wherever it lies in its pallet, and the
  parcels kept are those a piece begins in, a pallet's first or not.
- **The probe times a lap**, the pieces folded while one width held, where it timed a drained window ("D201", "D202").
  The table its margin was read off is sat again.
- **A piece's row groups are merged up as it is absorbed.** Groups are cut by offset, so a piece made at a finer size
  nests in its block's coarser ones, and a block merges whenever it passes its cap. The result is today's, group for
  group. *Rejected:* the fold draining at each doubling of the group size, a reason to drain nothing else has.
- **The fold answers as the serial scan does**: it closes `KD177` and `KD191`. A compressed first parse answers
  serially today, and would otherwise carry both to parses that are right now.
- **A run's loop is the fold's**, written once for a block and a run.

### Counts and the charge

- **`--jobs N` counts every thread the pass keeps busy, the decode among them.** One worker is today's serial pass,
  crossing nothing. *Rejected:* N readers and a decode beside them.
- **Gzip's workers divide themselves.** A worker scans where text is ready and inflates ahead where none is, the fold
  saying how many of its workers are scanning and the pass taking the rest as tasks. *Rejected:* a fixed split, the
  best one moving with the count and with how dear a table's rows are.
- **An unstated count over an open stream is a ceiling at the CPU quota, its logical cores, where rows are gathered
  or checked.** A reader is seated when a parcel is ready for it and the rest stay parked, as a plain file's readers above its width
  are ("D162"). A stream held at its decode seats the few it can feed. It amends "D2"'s refusal of a compressed
  ceiling for an open stream alone, and "D336"'s one worker for an unread entry. **It can cost a default first parse of
  a zstd or lz4 dump, or a compressed archive, statistics its one worker keeps**, under an allowance that does not seat the
  whole ceiling, the workers being carved first ("D85"): accepted, who has first claim there being P22's. *Rejected:* the
  quota as a count, which bills workers a stream held at its decode has no work for.
- **That ceiling is no more than the stream's parcels can occupy**, a reader for each and one for the pass, by the bytes
  it is stored in and a packing of 24 times: about a reader a MiB, and one worker where that is one parcel, for a whole
  dump and an archive's entry alike, an archive going by the widest of its streams. It narrows "at the CPU quota" above:
  a stream too short to be cut supplies the rest no work, and "a count the file cannot supply work for must not be
  multiplied into a budget request" ([`roadmap.md`](roadmap.md), "Standing rules"). *Rejected:* the quota whatever the
  length, or from 1 MiB up, either billing 24 workers for a table one reader has whole; a packing of 6, which ordinary
  tables pass; the entry alone, a dump's length bounding its statistics too, the same bytes then recommended 24 workers
  as a dump and three as a directory's file.
- **A source's recommendation is asked with whether the pass gathers or checks rows**, so a pass doing neither keeps
  today's counts: gzip its physical cores, the others one. **A fetched source keeps one**, "D2" standing.
- **Text ahead of the scan is bounded by a few parcels whatever the count**, one number for every run, read and not
  assumed ("What is checked"). A run whose allowance does not hold the pass ahead and one reader is one worker.
  *Rejected:* a depth that gives way to the allowance, though a run held to one worker by it could be over twice as fast
  one parcel ahead: why, and what reopens it, is "D295".
- **Where each codec's bill leaves such a run is worked out as gzip's is billed**: the stretch of allowances in which three
  parcels ahead seat fewer than three readers, four workers with the pass's, and one ahead would seat more, by arithmetic
  and no reading. Past three readers a depth seating more of them counts for nothing here. Gzip's holds 1 GiB, and three
  stays there too: "D295".
- **A run its budget alone keeps from running ahead says so**: `scan arrangement` names the budget where a budget of any
  size would seat another reader, whether or not an allowance carves one, over an indexed file whose block it does not
  hold among them; and the source, with no bytes, where none would. A stream held by both, a fetched one under a small
  allowance, names the source. **A reader with no piece to take is not seated**: where an index states the pieces, a
  table is short only of readers its stream has pieces for, an entry's or a member's own whole range counted, else the
  dump's.
- **That line says of a run what is the run's.** What leaves a table fewer readers for its own sake goes unsaid and sets
  no `ceiling=`: an archive's entry or member, of a stream of its own or of a file that is cut into more, that is one
  piece, or no more than the readers seated where the count asked for is not all seated, the lone entry of an archive
  among them; and a table whose rows are passed by in a run asked to gather or check any, whether or not it comes to
  one, where that is why its first pass keeps one reader, and not over a source as short whoever's rows it reads. A
  block read through the dump's own file, a tar's member and a custom archive's uncompressed entry among them, is told
  the source where that whole file is one piece or is not cut at all, as a fetched tar is; and over a dump of more
  pieces, all seated, a ceiling is said alone and a count not at all. A table first read after the run's own pass has
  ended goes unsaid too, the budget having been carved for a pass that is gone. *Rejected:* a run whose every table was
  passed by saying so as its pass ends, or at its first table by the DDL, no `--jobs` or `--memory` changing it.
- **Its bytes are what the run's own bill comes to at the count typed**, named with the budget where the budget is under
  that and it would pay for that count over the table said, and an embedder's budget carved of no request has the
  table's own. With no `--jobs` it therefore names none, a larger allowance raising the count with the budget; and
  blocks read again after the pass name them only where that bill pays for their readers. They pay for the count typed,
  more than a file of fewer pieces needs. *Rejected:* the source named for a block the budget does not hold, with what
  one reader of it holds, which seats nobody more, or with what every reader does, under the wrong cause; the bill of
  the first table short, less than a wider one behind it needs; the bytes at the lesser of the count and the pieces, a
  number of no field beside it, and an archive's unread entries stating none; a line a table.
- **The bill is what is held.** The pass, once: its forward decode, the decode behind it and its scratch, as one pass is
  charged today, and the parcels it holds ahead of the scan. A seated reader: the parcel it scans and its carry. A
  reader not seated: nothing, credited as a parked reader is. A piece out past the width: the line it carries, once a
  pass, and no reader's bill, holding neither parcel nor decoder while it waits; and a decode of its own, where that line
  outruns its neighbour's first parcel, only in the run and at the moment that makes one. The ceiling is cut to the
  readers the allowance affords, as any count is. It closes `KD235`; `KD157` stays unowned unless the bill closes it. A
  fold's width is solved against the same formula. *Rejected:* every worker billed a pass; one reader billed until several
  are seated, a run's back-fill after its pass reading inside the same budget; that decode billed in every run, which
  almost none makes, a default `.xz` parse then losing statistics in a small container.

### Which streams

- **In**: a local gzip, zstd or lz4 dump; a custom or directory archive's compressed entry; a tar, or an uncompressed
  custom archive, inside a whole-file codec, its member delegating as it does today; a fetched compressed dump under a
  stated count; an `INSERT` run in any of them. No figure is owed for the member or the fetched dump.
- **Out**: an `.xz` of one block the budget cannot hold, read in pieces, no finding of it failing a reader being on
  file. It is noted in [`roadmap.md`](roadmap.md), "Future — wanted, unscheduled".

### What it leaves

- **An entry's partial index.** A stopped block is read again by the shared fold, so what a partial index would save
  is the smaller part. "D333" says so once the fold reads an open stream, with what reopens it: a stopped parse of an
  entry found to cost more than its shared first parse.
- **A custom entry's zlib stream inflated ahead**, unless its trigger trips ("What is checked"). It is larger than its
  sketch: a custom entry states no length ("D331"), and its bytes are framed in chunks each stating only its own
  length, so tasks ahead need de-framed bytes fed to them. P53's inbox holds it.
- **A framed entry's idle reader**, an uncompressed custom archive's inside a whole-file codec, once its places are
  known: its pieces count against the width until they are folded, and `KD252` keeps it. It is cut at the first place
  kept at or past each pallet's start, places being a checkpoint's spacing apart, so a piece needs its neighbour's
  parcel for rows of its own. *Rejected:* the piece uncounted at its last own pallet's end, a worker past the count with
  rows still to scan; a cut at the place before each pallet's start, every piece then beginning in the parcel before its
  own.
- **An uncompressed custom entry's first read**, one reader's in a bare archive and in one compressed whole alike: it is
  cut at places that read itself finds, and "D335" refuses a walk of their own for them.
- **An indexed file's default.** "D2"'s refusal of a compressed ceiling is reworded as a block's part of `KD252` closes,
  the dip it rests on going, and the sitting's `.xz` column is filed to P58's inbox as the reading its `Reopens` asks
  for.

### Names

- **The split's "window" goes** with the drained window; a checkpoint's keeps the word.
- **A gzip task's 4 MiB of compressed bytes is its reach**, "chunk" left to a read and to `pg_dump`'s archives. It is
  the one rename entering a leaf crate.
- **"Frontier" is the decode's alone.** The two `Pass` types stay, prose qualifying each.

## Where it lives

No concept is added ([`concepts.md`](concepts.md)).

- **The mapping pass**, `pgdt-mapping`'s `interior/`: the fold, the ramp, one loop for a block and a run, the lap.
- **The byte sources**, `pgdt-io`'s `source/compressed/` and `pgdt-gzip-seek`'s `parallel/`: the frontier driven
  ahead, a pass's parcels filed in the parcel cache, a gzip task's text handed on, the reach.
- **Memory and parallelism**, `pgdt-io`'s `partition.rs`, `cores.rs`, `parallelism.rs` and `arrangement.rs`: the cut
  of a stream still being indexed, answered as the pass places it, beside the advice a source gives; the
  recommendation asked with whether rows are gathered; an open stream's ceiling; the bill.
- **How many of a fold's workers are scanning travels through the dump's owner** ("D327"), where a run states its read
  size and a pass takes its tasks. *Rejected:* a method on the source, widening the read contract for one codec. How far a
  fold has come is told the source all the same ("D342"): a count is the same to every source of a dump, and a place is an
  offset each source puts in its own file.
- **Statistics**, `pgdt-mapping`'s `statistics/gather/`: a piece's groups merged up at its absorb.
- **Figures** and **The memory model**, under `scripts/measurement/`: the new figure, and the charge model that moves
  with the bill.

## What is checked

- **The figure `first-parse-readers`**, "What a first parse's readers buy over a compressed stream": the data level,
  warm, over `control`'s gzip, zstd and lz4 dumps and its gzip and zstd custom archives, at 1, 4, 12 and 24 jobs, the
  plain dump at the same counts beside them. No figure times a data-level first parse of a compressed file today.
- ***Must pass***:
  - a gzip archive of one large table parses first no slower than its `.gz` twin at four jobs and the data level,
    past the figure's noise and 3%;
  - a gzip and an lz4 dump's default first parse gains from one worker to four, twenty-four no worse a worker;
  - a zstd dump's is no slower at any count than at one, its decode its floor;
  - a stream held at its decode, zstd's, lz4's or an entry's, is at twenty-four no slower than at four, past noise
    and 3%;
  - a shared first parse holds inside its bill at 4 and 24 jobs, read by new data-level first-pass legs in
    `gzip-resident` and `zstd-resident`;
  - the metadata level's first passes are no slower than they were, `archive-entries`' cells among them;
  - a plain dump pays nothing.
- **The archive's trigger**: the gzip archive behind its twin at four jobs and the data level, read by a one-build
  re-take of the figure once the shared fold has landed. Tripped, a short grilling specifies the entry's inflate
  ahead as slices of this phase; not tripped, P53's inbox keeps it. The 12- and 24-job cells trigger nothing: the
  maintainer accepted them at this grilling, their cause one inflate, and P58's inbox holds them.
- **`KD22` closes on a test**: a counting source under the fold, over dumps of blocks from a sixteenth of a chunk to
  half a piece, at two, four and twenty-four readers, reads no more than about twice the file, but for blocks from one
  chunk to two, about three times just past one; and over dumps of `INSERT` runs from a sixteenth of a chunk to two
  chunks, about twice at most for a run the leader's chunk holds whole.
- **How many parcels a pass keeps ahead**: one, two and three, by hand and in no figure, at 2, 4, 8 and 24 jobs, over
  `control`'s zstd, lz4 and gzip archive and a dump of blocks a few pallets long. The least whose median is no more than
  3% over three's in every cell is taken, its reps enough that the ranges could show 3%, a cell too noisy to say counting
  against it. 24 is among them because text queued ahead is the one thing that grew where the prototype read slower.
- **No piece is cut past a stated end**, read by the same source over a block read again and over an archive's unread
  one.
- **Blocks a few pallets long over `.xz`** are read at four readers no slower than at one, by hand and in no figure, the
  parcels decoded again counted before and after.
- **Blocks over pallets of several parcels** are back-filled no slower than by the tree before the fold's place was
  told, by hand and in no figure, and a test counts their decodes; and, once each pallet's first is kept, no slower than
  by the tree before the phase. An uncompressed custom archive inside a zstd file is one of them, no slower than by
  51.4.1's build, the last to tell no place.
- **Each cache a shared parse writes is the serial reader's**, by `pgdt info --json --detail`, over the fixtures, an
  `--inserts` dump's among them: a run owes no figure leg, `first-parse-readers` reading none, and the `INSERT` parse's
  own figures hold the plain path at the sitting.
- **Its sitting names**, beside every gated figure of fifteen minutes or less: `parallel-scan-throughput`,
  `zstd-resident`, `parallel-peak-rss`, `gzip-first-pass`, `backfill-reread` and `first-parse-readers`.
  `long-line-resident` is left to P53's gate, the suite's ledger and streamed-line tests holding what the fold changes
  of a held line. No setting figure is named.

## What the prototype read

A prototype was measured before the design was fixed, by hand and in no figure: `runs/p51-proto/` on the machine that
sat it, `stage2.md` its reading, `README.txt` the rule it was held to, written before the first run. One binary ran
today's reader, handed and fused by a switch, three reps a cell, and each cache it wrote was the serial reader's.

- **Handed read faster than fused on gzip at every count**, and beat today's reader at four workers on gzip and lz4.
- **The metadata level was level in every cell.**
- **Zstd, lz4 and a gzip entry each stop at their one decode**, and lz4 and the entry read slower at 12 and 24 jobs
  than at 4, unattributed. All a larger count changed there was how much text queued ahead of the scan.
- **Gzip's best split of its workers moved with the count.**
- **A task's text handed on uncopied was not read there**: the handed arm copied it to the frontier and handed it off from
  there, crossing twice (`stage1.md` in the same directory).
- **The gzip archive was level with its twin at four jobs and behind it at 12 and 24**, held at its one inflate.

## Slices

The scheduler lands first, on indexed blocks, where the suite and the figures show a mistake before an open stream
uses it. **Slice 1 exists to produce evidence**, and slices 13 and 14 are the two every phase of the arc ends on.
*Rejected:* the open stream first, on today's window loop.

1. **The before**: `first-parse-readers` and the data-level first-pass legs of `gzip-resident` and `zstd-resident`,
   taken on today's tree; `KD22`'s probe re-taken by hand. No product code.
2. **A piece's groups merged up at its absorb.**
3. **The rolling fold over a block**, the probe timing laps. Then 51.3.1, **a piece whose own rows are read leaves its
   reader free to decode** (`KD252`).
4. **The ramp**, with the counting-source test, and `KD22`'s probe re-taken after it. Then 51.4.1, **one piece wider a
   fold, a block ending in the leader's chunk left to it, and one whose end is stated entered at the width** (`KD22`, a
   block's part); 51.4.2, **blocks a few pallets long no slower at four readers than at one**, the parcels decoded
   again counted first; 51.4.3, **no parcel a reader is in the middle of dropped for the fold's place**; 51.4.4, **a
   parcel still wanted kept past one nobody wants** (`KD258`, a fold's part); 51.4.5, **its last condition held to pallets
   of several parcels**; and 51.4.6, **a framed entry's piece holding the parcel it is in**.
5. **The fold answers as the serial scan does** (`KD177`, `KD191`).
6. **A run's loop joined to the fold**, a short run read as a short block is (`KD252`, `KD22`), its pieces' parcels held
   to 51.4.3's rule.
7. **A pass decodes ahead on its kept thread and files its parcels**, none dropped untaken for one nobody wants; "one
   partition until the end" goes. Then 51.7.1, **a zstd, lz4 or entry's first pass billed what it holds**, the
   recommendation asked with the level (`KD235`): before 8, whose width the old bill would hold to one reader at four jobs.
8. **The fold over an open stream**: a zstd or lz4 dump, and the `COPY` blocks of a tar's member inside one. Then 51.8.1,
   **an archive's entry whose pass is one decode**; 51.8.2, **how far ahead the pass runs**, read; and 51.8.3, **an
   archive's `INSERT` run, first read**, a bare archive's with it, one loop serving a run whatever source holds it.
9. **Gzip**: the fold over a gzip dump, its workers dividing themselves. Then 51.9.1, **a task's text handed on uncopied**,
   read, the copy kept by its reading ("D347"); 51.9.2, **a directory's `.gz` entry**, shared as a dump is; and 51.9.3,
   **the reach**, a rename.
10. **Gzip's first pass billed what it holds**, a dump's and an entry's, a file of one reach among them; and where each
    codec's bill leaves a run one worker, worked out. Then 51.10.1, **a piece out past the width billed**; 51.10.2, **the
    ceiling**; 51.10.4, **that ceiling capped by what a stream's length can feed**; after it 51.10.3, **a run its budget
    holds to one reader saying so**; 51.10.5, **no bytes named that no allowance provides**; and 51.10.6, **that line the
    run's and no one table's**.
11. **A fetched source under a stated count.**
12. **The figure re-taken**, one build: the archive's trigger read.
13. **The sitting and its reading.**
14. **The maintainer's settling of each cell.**
