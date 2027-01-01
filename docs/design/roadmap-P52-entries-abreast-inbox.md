# P52 inbox — facts filed for its grilling

Evidence found in earlier phases that P52 (entries read beside one another) will need.
**This is a queue, not a document**: when P52 is grilled, walk every entry, fold
it into the spec or discard it as stale, and delete this file. See
`docs/process.md`, "Inboxes: facts filed by destination".

Each entry says what the fact is, why *this* phase cares, and where it came
from — go re-check the origin rather than trusting an entry that has aged.

---

## A cache's saves are one owner's

**Fact.** `CacheStore` (`crates/pgdt-dump/src/cache/file/write.rs`) is the one owner of a cache's file and its
journal, each call having it alone under the writer's lock in memory, which readers reach through `Shared`, as a first
pass's windows do (`WindowKeeper`). A save's frames may come in any order
(`the_frames_of_a_save_may_come_in_any_order`), and the save frame ending them is what makes them the map's. An
archive's entries are one frame, written whole at each save that placed one ("D318", "Reopens").

**Why P52 cares.** Its readers may each add an entry's frames as it closes, through that owner and never to a file of
their own, one owner writing the save frame once theirs are in; saving an entry as it closes is where rewriting the
entries' frame whole could show.

**Origin.** The cache written once, wrapped 2026-12-17. *Contingent on* `CacheStore` and the journal's frames.

---

## One table is over half of koji's archive

**Fact.** Of the data in a gzip archive of the koji replica, `buildroot_listing` is 55.9% and `task` 33.2%, the next
table 2.2%. Of the plain dump's text the same two are 45% and 49%, so `task`, the smaller entry, decodes to the more
(`runs/koji-custom-20261213-1530/full/compare.txt`).

**Why P52 cares.** A reader an entry stops scaling near two on such an archive, which is why a large entry is split as
well as entries spread. Stored and decoded sizes rank the two differently, so a schedule by either is
wrong about the other.

**Origin.** The koji archive's check by hand, 2026-12-13.

---

## A held statement's draws each count an entry's shared name

**Fact.** A position in an entry holds its name by a shared count, so each one a draw
makes for the ledger is an atomic count (`crates/pgdt-dump/src/scan/chunked.rs`,
`draw_here`; `Holder::begin`). An `INSERT` statement held past its chunk is joined and
drawn for a line at a time (D157), so there that is paid a line, where a `COPY` block
pays it a chunk.

**Why P52 cares.** An `--inserts` archive's entries read beside one another count on one
name an entry, from every thread reading a piece of it. No count of it exists: a plain
dump's positions hold no name.

**Origin.** Pricing a block's own source, 2026-12-13: over a plain dump the test for an entry alone is a
rise of the metadata level over held statements, accepted (`runs/callgrind-41.3-20261213/`).

---

## An archive's bill counts one first pass while mapping, and one a reader in a replay

**Fact.** The file's source of a compressed archive recommends what its widest stream allows ("D336") and is billed
the larger, at each count, of the widest indexed entry's readers and first passes: one for a mapping pass, which reads one
entry at a time, with the parcels it keeps ahead and a parcel for each worker beside it where it gathers or checks rows,
a read buffer a worker where it does not, and one for each reader of a
replay ("D344"; `EntryCharge::memory`, asked with `RowWork`). So a replay's batch span is narrowed for readers an entry
with no index yet, its one sub-stream, never seats, and an allowance lowers the count of an archive wholly indexed as
though each reader ran a pass. A gzip file of a directory bills a mapping pass its tasks
beside, one for each worker past two where rows are gathered or checked and past one where not. lz4's pass is charged at its
legacy maximum ("D285"), zstd's at the first entry's window.

**Why P52 cares.** Once entries are read beside one another a mapping pass runs several first passes, each keeping
parcels ahead, and is billed one; the recommendation, by one stream, is too low; which entry sizes the bill, where their
windows differ, is this phase's. **What each keeps ahead is a candidate for less**: three whatever its readers ("D295"),
84 MiB a pass, so eight passes of one reader each, sixteen threads by P51's count, hold 672 MiB in parcels ahead alone,
and 224 at one each. As many ahead as a pass has readers, up to three, keeps the bill a function of the count. It rests on
2 jobs alone, where one ahead read level with three over four files, two of those cells noisy, and some text was decoded
twice, unattributed; at 4 jobs and up one ahead read 3 to 15% slower over lz4 and the archive, and two at 3 jobs is unread
(`runs/51.8.2-parcels-ahead/`).

**Origin.** The compressed entries' landing, 2026-12-13
([`decisions.md`](decisions.md), "D306"). *Contingent on* that file.

---

## A short `.gz` entry costs more at several workers than at one

**Fact.** Over a directory of 3,000 `.gz` files of 20 KB of text each, a gathering parse at 4 jobs is 3% slower than
before a file of one reach was shared, and at 24 jobs 7%, some 13 and 27 microseconds of wall time an entry, one job
being level (`runs/51.10-gzip-bill/README.txt`, 4). Unattributed: such a file's pass now files its one parcel ahead of a
lone reader, as a custom archive's does, and a hand across threads costs about that much.

**Why P52 cares.** Entries read beside one another give each worker an entry of its own, where a short one gains nothing by
a pass going ahead: whether it does could be asked of the entry's stored size, as an archive's unstated count is of its
widest unread one's (`cores::sharing`, "D336"), which keeps an archive of short entries at one worker and not one of
them beside a long one.

**Origin.** Gzip's bill, 2026-12-29. *Contingent on* `Reading::decodes_ahead` (`source/entry/compressed.rs`).

---

## First passes abreast share one chunk pool and split the tasks ahead evenly

**Fact.** Each first pass running over an archive takes its chunks from the one decode budget's pool, four slots
whatever reads it (`POOL_DEPTH`, fewer where the bytes are short; "D332"), and an even share of the tasks the runs afford ahead, its archive's
passes counted (`FirstPass::ahead_tasks`, `Holdings::passes`; "D333"). A share is taken as a pass begins, by a stream
that may be too short to run a task or run none, as lz4's and zstd's, and given back as it ends.

**Why P52 cares.** Its readers run passes beside one another as a rule, where today a scan reads one entry at a time.
Readers past the pool's depth wait on it under a granted wait and allocate past it otherwise, and a gzip entry beside
short ones gives up tasks nothing else runs.

**Origin.** A directory's entries read by index, 2026-12-24. *Contingent on* both functions.

---

## One compressed file makes a directory's unstated `--jobs` its compressed files'

**Fact.** The count recommended is the archive's, and one entry of rows being compressed
makes it what the widest compressed stream allows (`OpenedDump::entry_workers`), so the
uncompressed files of a directory somebody compressed in part are read under it: probed as a plain
file is while it is a ceiling, a compressed entry stored in over a MiB being unread and the run
gathering or checking rows, and otherwise by that many, unprobed: one while the compressed ones
are short, and up to every CPU once they are indexed, off a hard disk included
([`decisions.md`](decisions.md), "D311", "D336"). That ceiling is what the widest unread compressed
entry can feed ("D2"), so a large uncompressed file beside one stored in 2 MiB is probed up to three workers and no
further, where alone it is probed up to every CPU: accepted, the rule across kinds being this phase's.

**Why P52 cares.** Its unstated counts are by archive, and readers across entries of both
kinds are seated by neither's rule.

**Origin.** The review of what an archive is charged to decode, 2026-12-14. *Contingent on* that file.

---

## An archive stating no place hands out its entries one at a time

**Fact.** Where no place is stated, an entry's start is the end of the one before it, so a
parse of a custom archive learns it by reading that one to its end, and a query by walking each ahead of its own
([`decisions.md`](decisions.md), "D307"; `crates/pgdt-mapping/src/backfill/places.rs`). A walk
passes a chunk over only past what one 64 KiB read holds
(`crates/pgdt-io/src/source/entry/walk.rs`, `FRAMED_READ`), so over chunks of 4 KiB or a row
(I111) it reads the whole file, and one read is in flight at a time. A tar's walk reads
a member's header and its last byte, which says the file holds it, but decodes what lies between them
under a whole-file compression. Its speed is unmeasured.

**Why P52 cares.** Entries read beside one another need their places ahead of the readers: a
walk running before them is a second reading of the file where the chunks are short, and of half of it where they
are v19's, 128 KiB (I111), a walk asking `FRAMED_READ` at each where its length alone would do. Such an archive may have to stay one reader's.

**Origin.** The unplaced archives' landing, 2026-12-13. *Contingent on* both files.

---

## Three modules are named for partitioning, and two functions for the cut

**Fact.** `pgdt-io`'s `partition.rs` holds a source's advice, `pgdt-query`'s `stream/partitions.rs` the handle an
embedder pulls partitions through, and `stream/replay/partition.rs` the plan that cuts blocks into segments; `pgdt_io::cut`
and `cut_blocks` both split work. Two of three cold readers could not tell the modules apart, and one the functions
([`arc-shape-forecast.md`](arc-shape-forecast.md), "What a cold reader said").

**Why P52 cares.** It reworks how readers are spread across entries, in those files, and a name meaning two things is
renamed in the phase that touches its file ([`roadmap.md`](roadmap.md), "The archive arc").

**Origin.** P50's grilling, 2026-12-24. *Contingent on* the three files keeping their names.

---

## P51 leaves one fold, readers seated as parcels arrive, and an open stream a ceiling

**Fact.** One fold reads a block and a run, `run_region` (`crates/pgdt-mapping/src/interior.rs`), pieces in flight up
to a width and folded in file order with nothing drained ("D52", "D199"); a first parse's text is filed in the owner's
parcel cache by its pass and claimed by readers seated as parcels are ready ("D295", "D345"); an unstated count
over an open stream is a ceiling at what its length can feed, up to the quota ("D2"), where an indexed file keeps a
count; the dump's owner is told how many of a fold's workers are scanning, a gzip pass taking the rest as tasks
("D346"); and a first pass is billed what it holds, once, and its readers their parcels ("D344"). An entry's pass begins
at a read and never at a cut: begun by the leader's first cut, off its thread, it cost an archive of 3,000 small tables
some 20 microseconds of processor time an entry (`runs/51.8.1-entry-fold/`).

**Why P52 cares.** Its readers across entries are pieces in that queue. What its sketch has an
archive recommend, its widest stream's count, is that ceiling, and "First passes abreast share one chunk pool and split the tasks ahead
evenly" (above) against the tasks' division.

**Origin.** P51's grilling, 2026-12-27, and built so. *Contingent on* `run_region` staying the one fold.

---

## A fold's place is one stream's, and another stream's parcels are dropped first

**Fact.** The parcel cache holds one place, the last a fold told it, in one stream (`Retention::folded`), and drops every
other stream's parcels ahead of any the fold is still to come to (`Retention::first_dropped`; "D342"), but one a first
pass filed that no read has come for, kept as those are. Each compressed
entry is a stream of its own ("D332"); a tar's members inside a whole-file codec are one.

**Why P52 cares.** Pieces of several entries folded in file order fit P51's queue, and there the next entry's parcels,
which the fold comes to next, are the first dropped once a piece has read them, or where the entry is indexed already. What a source is told, a place within its stream, is unchanged by
that; how the cache orders streams is not said.

**Origin.** The review of the fold's place, 2026-12-27. *Contingent on* `Retention::first_dropped` holding one stream's place.

---

## A custom archive of many small tables is read over eight times

**Fact.** A first parse of a zstd custom archive of 3,000 small tables reads its file 8.57 times over, at every count,
where the same tables in a tar are read 1.02 times (`runs/51.8.3-archive-insert-run/README.txt`). Unattributed, and no
later change's: a trace of the reads by offset would name it.

**Why P52 cares.** Readers across entries multiply whatever each entry reads twice, and over HTTP (P53) each such read is
a download.

**Origin.** An archive's `INSERT` run shared, 2026-12-28. *Contingent on* no change since to how an entry is opened.

---

## Two shapes of entry that gain nothing from readers

**Fact.** An archive's `INSERT` entry of one parcel or two takes as long at any count as at one job, where a `COPY` entry
of two takes little over half the time (`runs/cid/51.10.4-cap/README.txt`, 4); a run's first piece being its leader's
alone ("D199") is the candidate. A directory's `.gz` file of one wide block gains from one job to three and nothing
from three to four (`runs/51.9.2-gzip-entry/README.txt`). Both are unattributed: the pieces out by offset would say of the
first, and how its threads were divided at each moment of the second.

**Why P52 cares.** A worker given to such an entry does more on the next one, so what each shape can use is what its
schedule asks of an entry.

**Origin.** The ceiling over a short stream, 2026-12-30, and a directory's `.gz` entry, 2026-12-29. *Contingent on* "D199"
and "D346".
