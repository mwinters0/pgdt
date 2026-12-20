# P55 — A pallet read a parcel at a time

Settled with the maintainer at its grilling. It opens with no sitting: its resident line compares two legs of one
sitting, its charge is held as arithmetic, and `cache-written`'s table as it began is the reading before.

## What it does, and why first

One spacing sets two things: where a decode of a compressed stream may begin, and how much of it a reader holds
decoded. A checkpoint ends a pallet, a reader decodes a pallet whole into a slot as long as the file's widest, and the
budget ([`decisions.md`](decisions.md), "D319") leaving one checkpoint out widens every slot. So a smaller cache is
bought with resident memory, and zstd, whose windows are large, makes a large cache at a spacing chosen for what a
reader holds. P55 sets the two apart: **the number of checkpoints can be reduced, through the budget's settings,
without what a run holds resident having to rise**, the maintainer's goal for it. It was split from P50 at that
phase's grilling and comes ahead of it, as P54 did: P50's settled lines rest on a pallet being what is held, and every
zstd dump gains by this alone.

## Settled

- **A pallet is a run of parcels.** Every parcel's start is in the index, a pallet's first included: its plaintext and
  compressed offsets and its CRC-32, a checkpoint holding where a decode begins and its window and no check. A place
  the spacing owes whose window the budget does not afford stays as a parcel's start alone. A parcel is what a
  slot holds, what a reader is charged, and what is checked before a row of it is served; a pallet is where a decode
  may begin. Where the budget leaves nothing out a parcel is a pallet, as today, so for every codec but zstd the two are
  expected to stay one value, by no rule naming a codec.
- **A reader inside a pallet of several parcels keeps its decoder from one parcel to the next**, and a read landing
  inside a pallet, no decoder standing there, decodes from the pallet's start: the budget's trade, a smaller cache for
  more decoded before a row.
- **Readers are cut apart at checkpoints carrying a window**, so wider pallets give a file fewer pieces.
- **The cache's format moves**, so koji's tar is parsed again before its cache is read
  ([`roadmap-P50-archive-speed-inbox.md`](roadmap-P50-archive-speed-inbox.md), "Both koji archives are kept").
- *Rejected*: parcels cut anywhere with no check of their own, the pallet's one check compared as a reader leaves it,
  rows already out, which D128 refused as a flipped bit giving wrong rows; no parcel at all, every reader of every
  codec a decoder and a chunk, which moves every codec's tested path and figure and loses the retained parcel that
  answers a read behind.
- **zstd has two lengths, the other codecs one.** A parcel ends at every multiple of the shipped spacing, in every
  codec; a zstd checkpoint is owed, and judged against the budget, at every twelve of its first frame's windows where
  that is wider ("D286"), the budget thinning from there. So a dump of large windows holds parcels no longer than
  another codec's at the default share, its cache unchanged, and the twelve windows still bound what a first pass
  spends judging: a place judged and not afforded has had its window compressed as far as the room left
  (`PassWindows::place`). *Rejected*: the budget alone thinning from the shipped spacing, a `long` frame's pass judging
  about thirty-six places for each it keeps and compressing several times its text, by arithmetic; zstd's spacing left
  whole, a `long` frame's slot staying twelve of its windows.
- **`--checkpoint-budget` is the one setting of a cache's size, and `--memory` of what is held**; no flag states a
  spacing. **Its default is 10%, confirmed by the maintainer** from 55.6's figures, 55.7 changing it: a ceiling an
  ordinary dump may meet, not one set past every dump. 15% was chosen because one checkpoint left out widened every
  slot, which this phase removes; what is left is the seek, a little at a share leaving out a few places and more at
  one leaving out many (`cache-written`). A dump written at zstd's level 3 loses next to none at 10%; one written
  higher is smaller while its windows are stored at level 1 whatever wrote it, so many from level 9 up lose some
  (`../status/history/2026-12-20.md`, "The default share reviewed: 10%"). *Rejected*: 12%, the least whole share leaving
  koji's tar whole, which dumps written at level 19 pass too; 15% kept. **No format moves with it**: an index records
  the share it was placed within, and one begun at another is read and gone on with at its own.
- **A person is warned of few places to read from by what made them few** (55.7.1), in every codec a budget reaches:
  where the writer alone leaves a pallet past twice the shipped spacing, its window spacing checkpoints wider or a
  parcel of its own being that wide, the writer's warning, whatever the budget left out; else the budget's, only where
  it left out at least as many places as it kept; else none, `info` saying pallets and parcels already. The note that a
  stated budget declined the parcel path is silent only where one of those warnings speaks. Why: today one place left
  out among thousands says few are held, wherever checkpoints are 48 MiB apart, and a file whose writer spaced them
  wider is told to parse again within a larger budget, which leaves it warned still. *Rejected*: the cause alone put
  right, one place left out still warning; the warning as it is.
- **It reaches gzip, zstd and lz4**, the codecs a first pass places checkpoints in, **on the local arm and the fetched
  one**, a fetched read taking a parcel's compressed extent where it took a pallet's, on the piecewise arm as on the
  parcel path. **It leaves four things as they are**:
  - `.xz`, whose blocks are its writer's and in which no pass places anything (`KD242`, unowned).
  - A pallet its writer made wide, a gzip writer's long dynamic deflate block or a zstd run with no place to stop: one wide
    parcel, warned as today ("D19"), a parcel ending only where a checkpoint could have been.
  - The piecewise arm: a budget too small for one parcel is still read by one reader (`KD35`, unowned). The decoder a
    reader keeps here is what would close it, and a figure over the count is what it still owes. Its reader is charged
    its decoder and window beside its chunk, where today the chunk alone is ([`KD251`](../status/deficiencies.md)).
  - Windows holding only what the next pallet refers to ("D319", "Reopens"): the other way to a smaller zstd cache, at
    no cost to a seek, and what to look at next if the default share still makes too large a cache.
- **A reader keeps one decoder at most**, charged as the decode a reader is charged today, so no charge rises, and
  dropped as its reader parks or finishes. How a read finds it, by where it stands or through the reader's own
  `BlockingRead`, is its slice's.
- **A run registers its readers with its source**, a run being one scan of a table by a query or one mapping pass: its
  reader count and byte budget together, from its first read until its last reader ends, an error or a cancellation
  included, paired as `ParkedReader` pairs a park, in place of `hint_parallelism`, which keeps the last count and budget
  announced. Runs reading at once have their readers and bytes summed for the pools and the decoders; the parcel path is
  taken where the largest single run's budget affords it. Planning registers nothing and asks with its budget as an
  argument. As a run ends the source trims to what the runs left need, and after the last keeps four parcels at most and
  no decoder; `complete_reads` still compares what it owes, and drops no other reader's decoder. The other hints stay
  the last announced, a parse and a scan never overlapping in our front ends. The price: a small run beside a large one
  may hold a reader's parcel and decoder past its own budget, and a query repeated after a wide scan may decode parcels
  that scan had left. *Rejected*: each reader registering, a pass moving its count as it goes and budgets being carved a
  run (`KD21` stays); the sum choosing the path, moving two runs onto one neither was planned for; 55.4.1's count of
  reads seen at once past the last announced, which leaves the budget the last run's, for every reader.
- **A cache is made at its share**, as today ("D319"): a pass resumed goes on at the share its index records and says
  so, and lowering the flag shrinks no cache, a smaller one being another parse. A command making a finished cache
  smaller is filed and not this phase's ([`roadmap.md`](roadmap.md), "Future — wanted, unscheduled").
- **It is a phase of its own, ahead of P50**, grilled to its end and sliced before P50's grilling goes on, which waits
  for its wrap as it waited for P54's.
- **P54's four stale figures are not taken first**, by the maintainer's word: a reading of this phase that concerns
  is read against a build of an earlier commit
  ([`../status/roadmap-P54-cache-written-once-notes.md`](../status/roadmap-P54-cache-written-once-notes.md), "What
  is unread").

## Where the new parts live

No concept is added and nothing new crosses a crate: "The byte sources" widens by a pallet's parcels
([`concepts.md`](concepts.md)), each part beside its other half, "D68" untouched.

- **A place kept without its window, a parcel's end and its check, and a pallet's decode stopping at a parcel's end and
  going on**: each codec's leaf crate, `pgdt-gzip-seek`, `pgdt-zstd-seek` and `pgdt-lz4-seek`, where its index, its
  forward pass and its pallet decode are. A leaf hears whether a place's window was kept, as it does today, and learns
  of no budget.
- **A run's registration**: `pgdt-io`'s source trait and its pools' `Seats`, whose guard `pgdt-mapping`'s passes and
  `pgdt-query`'s replay hold.
- **Their persisted form; the parcel as what the codec trait answers; the parcel cache keyed by parcel, and its charge;
  a reader's kept decoder; both arms**: `pgdt-io`'s `source/compressed/`.
- **zstd's two lengths**: `pgdt-zstd-seek`'s spacing rule, beside `pgdt-io`'s shipped spacing.
- **The format's version**: `pgdt-model`'s root. `pgdt-dump`'s cache holds a place without a window already, a gzip
  member's start being one.
- **What `info` and the manual say of a pallet and a parcel**: `pgdt` and `docs/manual/`, the read buffers clearing the
  largest parcel where they cleared the largest pallet.

## What must pass

Held by tests, for each of the three codecs, on the local arm and the fetched one:

- A pallet of several parcels gives the rows the same file gives with every checkpoint kept, at any count of readers.
- A damaged parcel is refused before a row of it is served.
- A read landing inside a pallet, a read behind, and two readers inside one pallet each answer.
- **A file's charge is the same at any share**: the goal, held as arithmetic over the charge.
- A zstd dump of large windows is charged parcels of the shipped spacing.
- Two runs reading one source at once each keep a decoder a reader, and no more; one run's end, or a partition's, drops
  no decoder of another still reading; a run ended by an error or a cancellation is registered no longer; planning a
  query moves nothing under a run reading.
- No piece's first read crosses a parcel's end, so none is put together in a buffer as long as a parcel, which no charge
  holds: a piece of several parcels, entered at its first parcel's start or inside it, over parcels of one length and of
  several.
- One index a file and a share, at any count of readers and from a resumed pass ("D128"), its parcels' ends in it.

Timed, small being the standing rule's ([`roadmap.md`](roadmap.md), "Standing rules"):

- `zstd-resident` gains a leg at a share that binds, holding resident inside the bounds the default share's leg
  holds, and its `long` leg's parcel path falls from pallets to parcels. Each is judged against its bill, so neither
  waits on a reading from before. **The binding leg holds where its bill is the default's and what it holds past that
  bill is inside `MEMORY_UNPOOLED_BOUND`, as any cell's is, not where it reads no higher than the default's**, whose
  readers wait at each window's end and leave a parcel they are billed unfilled (`KD252`). What stays unattributed of
  the difference holds nothing back.
- `cache-written` taken again at more shares, its table as this phase began being the reading before: at the default
  share a repeat query no slower past small, and at 5% under the 1.9 times it reads today, or reading by parcel bought
  a seek nothing.
- A first pass no slower past small, and an `.xz` scan, which is left alone and reads through the same parcel cache:
  one sitting of two builds, `gzip-first-pass`, `frame-first-pass` and `parallel-scan-throughput` against this
  phase's parent commit, taken once, at the phase's end, and never after it. 55.6 took it before 55.4.1 to 55.4.4 landed, so
  55.9 takes the gzip, zstd and lz4 reads again behind them, the baseline the maintainer wants before P50
  (`../status/history/2026-12-20.md`, "The compressed reads timed again before P50, as 55.9").
- A run registering its readers: one scan by `measure.py --count-pair`, 55.4.2 and 55.4.3 each against its own parent,
  no hot path 3% or more up in instructions over the two; two scans at once by hand, no figure, against `c0435c83`, the
  last commit to change code before them: `UNION ALL` over two tables of one dump in ten alternating pairs, the median
  less than 3% slower, the parcels decoded counted beside it (`runs/p55.4.1-decoders/two.sh` is 55.4.1's). Failing
  either, 55.4.3 stays unticked and goes to the maintainer. One scan's wall clock is 55.6.1's.
- By hand, no figure: koji's tar parsed again at the default the phase sets, for its cache's size and its peak
  resident beside 54.9's (`runs/p54.9-koji-tar-20261217-1555/`), the cache P50 then reads.

**The default becomes 10%**, `zstd-resident`'s binding leg holding and the maintainer having confirmed the number.

Held by tests, for 55.7.1: a budget that left out one place of many warns of nothing, at either zstd spacing; one that
left out as many as it kept warns of the budget; a frame whose window spaces checkpoints past the line warns of its
writer with places left out and without; and a budget declining the parcel path is noted wherever no such warning is.

## What the code and the record say today

Read 2026-12-17, each to be read against the code again.

- **A slot is as long as the file's widest pallet, and every reader's charge is in those**: `n` readers are charged
  `n` pallets, chunks and decodes and `max(4, n) - 1` pallets retained (`ParcelCache::worker_memory`,
  `WorkerMemory::at`), so one checkpoint left out anywhere doubles every slot, or declines the parcel path for one
  reader (`KD35`).
- **A checkpoint the budget leaves out leaves nothing** (`Forward::withdraw`): no offset, no check. Its place was one a
  decode could stop at, and its compressed offset and the CRC-32 of the text before it were in hand.
- **zstd's spacing is the larger of the shipped one and twelve of its first frame's windows**
  (`pgdt_zstd_seek::spacing`, "D286"), so a `long` frame's pallet, and slot, is twelve of its windows.
- **The default share is 15%** (`CheckpointBudget::DEFAULT`); koji's tar keeps every one of its 31,155 checkpoints
  inside it, windows of 2 MiB each, its cache 9.4% of the dump.
- **No read names its reader**, an offset and a length alone (`ByteRangeSource`); a local reader does keep one
  `BlockingRead` of its own (`ReaderThread`), which the compressed source answers with its one shared decode.
- **No decode runs from one pallet into the next**; each begins at a checkpoint, reading its stored window, a zstd one
  loaded as a dictionary. A worker's first read of a piece is a pallet whole, a slice; each after it a chunk, its last
  landing in the next pallet, which its neighbour decodes once for both.
- **Reads go behind where a reader stood** for a parked reader's chunk, a held line read back, an `INSERT` run's
  statement head and a back-fill, each answered by a retained pallet on the parcel path and, piecewise, by reading the
  pallet out to its check and beginning it again.
- **A fetched read takes a pallet's whole compressed extent**, charged at the file's widest
  (`FetchedCompressedSource`), so a wider pallet raises a fetched reader's charge too.
- **What the record has read of it**: a share leaving out near half a zstd dump's checkpoints nearly doubles a repeat
  query over it, each row's pallet twice as wide and decoded whole (`cache-written`); a `long` frame's parcel path holds
  four of its pallets at one reader (`zstd-resident`); no figure times the piecewise arm, `reserve` reading its resident
  alone; and `--checkpoint-budget` is classed as intent, not hardware (`every_numeric_flag_is_classified`), which
  holds only while it moves no reader's memory.

## Slices

| Slice | What it delivers |
|---|---|
| 55.1 | The index holds a pallet's parcels: in each of the three leaf crates a place the budget leaves out kept without its window, with its check; its persisted form; `info` saying parcels and pallets. A pallet still decoded whole, each parcel's check compared inside it |
| 55.1.1 | Every parcel its own start: a checkpoint its window and no check, each parcel's offsets and CRC-32 in one list, a pallet's first included, so a withdrawal drops a checkpoint alone; its persisted form |
| 55.2 | zstd's two lengths: a parcel's end at every shipped spacing, a checkpoint owed every twelve windows ("D286"); the index alone, no reader changed |
| 55.3 | A pallet's decode stops at a parcel's end and goes on, in each leaf crate, held there against the pallet decoded whole |
| 55.4 | The local arm reads by parcel: the parcel cache keyed by parcel, the slot the largest parcel, a reader's kept decoder, the charge by parcel; the tests of rows, a damaged parcel, a read inside a pallet, a read behind, two readers in one pallet, and a file's charge the same at any share |
| 55.4.1 | No more decoders alive than readers still reading: those standing between parcels trimmed to the readers less the decodes in a reader's hand, a pallet of one parcel's included, on either arm; held by a test that counts both |
| 55.4.2 | Planning changes nothing in a source: the budget a range would be cut under is an argument of `partitions`, on every source, and neither `span_term` nor `plan_partitions` announces one |
| 55.4.3 | A run registers its readers: its count and budget together, from its first read to its last reader's end, in `hint_parallelism`'s place and the count of reads past the last one announced with it; held to its two gates, and `zstd-resident` taken again |
| 55.4.4 | A piece's first read ends where its parcel does, on either arm, held by a test over parcels of one length and of several; `zstd-resident` taken again |
| 55.5 | The fetched arm's parcel path reads by parcel, a parcel's compressed extent fetched and charged |
| 55.5.1 | The fetched piecewise arm fetches by parcel, and the piecewise arm is charged its decoder and window beside its chunk |
| 55.6 | The figures: `zstd-resident` with a leg at a share that binds, `cache-written` at more shares, and the one sitting of two builds, `gzip-first-pass`, `frame-first-pass` and `parallel-scan-throughput` against the phase's parent |
| 55.6.1 | The `INSERT` parse against the phase's parent with every function aligned, one sitting after 55.4.4: `insert_run`'s warm pairs read pooled over every worker count, as 55.6's notes pool them, the criterion stated before the sitting; slower still, its size read and accepted, features still to come moving these numbers further (`../status/history/2026-12-20.md`, "55.6.1 reviewed: the slowdown is real and accepted") |
| 55.7 | The default share: 10%; "D319" rewritten to it; the flag's help and the manual, which say what `pg_dump --compress` writes does not reach the default, and that a file read over HTTP holds a pallet |
| 55.7.1 | The warning of few places to read from goes by its cause: the writer's where the writer's spacing is past the line, the budget's only where it left out at least as many places as it kept; the declined parcel path's note silent only where one speaks ("D19"); the manual |
| 55.8 | koji's tar parsed again by hand at that default: its cache's size and its peak resident beside 54.9's |
| 55.9 | The gzip, zstd and lz4 reads against the phase's parent, each timed run over a copy of its own (`M408`): `gzip-first-pass` and `frame-first-pass` for the first parse, and for a read over a finished index `zstd-resident` at five reps and new gzip legs, a strict parse at 1, 4 and 24 workers; one sitting of two builds after 55.7 |

Each makes the next one's mistakes visible. 55.1 and 55.2 change what an index holds and nothing that reads one, so
`info` shows a file's parcels before a reader depends on them. 55.3 is new and whole inside the leaf crates, each with
its own oracle; 55.4 reworks the tested path every compressed read takes, and the two are two reviews. 55.5 is 55.4's
shape on the other arm, once the first is held, and 55.5.1 its piecewise arm, which 55.5 left fetching a pallet
(`../status/history/2026-12-18.md`, "55.5's piecewise window reviewed"). 55.4.1 is what 55.4 left of "A reader keeps one
decoder at most", which 55.6's readings found, and lands before 55.7, whose share rests on what a run holds not rising
(`../status/history/2026-12-19.md`, "55.6's decoders reviewed"). 55.4.2 and 55.4.3 give it a count to hold to, the
asking settled before what is asked of changes ("55.4.1's count of readers grilled" there). 55.4.4 is what 55.4 left of
a reader's hold staying what it is charged ("The binding share's resident reviewed" there). 55.6.1 follows them, so that
one sitting covers all four (`../status/history/2026-12-19.md`, "The `INSERT` parse reviewed"). 55.6 reads what 55.7
decides, and the maintainer has confirmed it. 55.7.1 follows at once, the lower default being what makes a place left out
common. 55.9 follows 55.7, so that
it times the defaults P50 inherits; a slowdown it finds is told from the share's by a parse with the old share stated.
The format's version moves at 55.1, 55.1.1 and 55.2. A slice changing what a person meets corrects the manual in the same change. If 55.1 swells, its seam is by codec.
