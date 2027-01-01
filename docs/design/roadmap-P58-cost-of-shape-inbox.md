# P58 inbox — facts filed for its grilling

Evidence found in earlier phases that P58 (the shape read against what it costs) will need.
**This is a queue, not a document**: when P58 is grilled, walk every entry, fold
it into the spec or discard it as stale, and delete this file. See
`docs/process.md`, "Inboxes: facts filed by destination".

Each entry says what the fact is, why *this* phase cares, and where it came
from — go re-check the origin rather than trusting an entry that has aged.

---

## P56's wrap accepted three groups of slower cells

**Fact.** Against the commit before P56, `4a9aa2d5`, the tree at `d712d814` reads slower by 5% or more in three groups
(`runs/p56-wrap-sitting-20261222-1939/READING.md`, each cell's reading; the readings `runs/measure-20261222T200032/`),
each accepted by the maintainer and none attributed:

- **A long `bytea` line's parse, at every length**, a constant share of the length under a diff touching no decoder,
  code placement in the shipped build ranked first by that shape and named by nothing; every other type over the same
  lengths is level or faster, and the DataFusion CLI's `long_int8array_*` query slower. `measure.py --count-pair
  4a9aa2d5..d712d814` over a `long_bytea` strict parse says whether it is instructions.
- **Warm runs over many blocks**, in `per-block-quadratic`, `peak-rss`, `rss-attribution` and `map-only`. The phase
  moved `block_source`, the mapping pass and the replay, so a cost per block is a candidate the code could name. P50's
  sitting repeats the group and not its cells: `per-block-quadratic`'s 2000 blocks alone is slower in both, its reps
  apart in each, and the 4000 are faster in one and slower in the other, which no steady cost per block gives.
- **Two scattered cells**: `purge-delay`'s DataFusion CLI query at 24 jobs, of wide spread, and `zstd-resident`'s lz4
  parcel path at 24 readers.

**Why P58 cares.** They are the first cells it attributes. The first two each name the instrument or the code that
would settle them, and a later phase of the arc reads its figures against the same commit, so each of its sittings
reads these cells again.

**Origin.** P56's wrap sitting, 2026-12-23 (`runs/p56-wrap-sitting-20261222-1939/READING.md`). *Contingent on* no
later phase of the arc reading a group level against `4a9aa2d5`.

---

## P50 accepted its archive cells, and found what two of them are

**Fact.** Against `4a9aa2d5`, the tree at `34730d76` misses or passes the arc's rule in these cells, each accepted by the
maintainer (`runs/p50.13-sitting-20261225-1412/READING.md`, the figure `archive-entries` but where named). What is
attributed was read by hand, no figure (`runs/p50.14-causes-20261225/README.md`).

- **A zstd archive's first parse is 8% slower**: the entry is read by the pass its plain twin is, and costs what the
  twin does. It pays for the index, which its first repeat query wins back several times over. A pass doing less for
  entries alone was refused, being the second mechanism P50 took out.
- **A gzip archive's first parse is 1.37 times its twin's** at the metadata level, one reader's inflate beside a
  parallel pass. P51 holds the cell to no slower and does not close it, its own line being read at the data level; what
  closes it is the entry inflated ahead ([`roadmap-P53-archive-reach-inbox.md`](roadmap-P53-archive-reach-inbox.md), "A
  custom entry's zlib stream inflated ahead wants de-framed bytes fed to its tasks").
- **The query of 32 entries holds 41% more, is 6% slower and spends more CPU.** What it holds is a reader's whole
  parcels, inside its allowance. The CPU is P50's, P56 having lowered it by about as much, in two parts: parcels decoded
  again (`KD258`), about a quarter of the rise, and contention, the builds being level on four CPUs and apart on
  twenty-four. What they contend for is not named; page faults and the allocator's purging are ruled out.
- **Two gzip cells the sitting read slower and the probes do not**: `gzip-resident`'s finished index at one reader, +6%
  over three pairs, is level over five runs a build at equal instructions; a gzip archive's repeat query, 5% behind its
  twin over five pairs, is 2% behind over six.
- **`dynamic-filter-join`'s startup cell**, one millisecond in twenty-two, level in `dynamic-filter-topk`.

**Why P58 cares.** The contention is the one whose cause is open, and is where a wide machine's CPU goes in a query of
many tables. The probe's scripts are beside its README, and a run on four CPUs against one on all is what shows it.

**Origin.** 50.14, 2026-12-25. *Contingent on* P53's sitting, which reads every one of these cells again.

---

## The `INSERT` parse is one to two percent slower than it was before the parcels

**Fact.** `insert_run`'s warm `parse` took 1.3% more user CPU at `9d7e8dcf` than at `807b824b`, before P55, 32 of 40
pairs slower, and as much read again, a new copy of the binary a run and the A/A level
(`runs/p55.6.1-fresh-copies-20261220-0123/`, `README.txt`). The maintainer accepted it, unattributed, features still to
come being able to move it further. It is no added work, the two running one count of instructions in 0.8% to 0.9% more
cycles (`runs/p55.6.1-insert-aligned-20261219-2025/2-count.log`), nor where functions start, both builds being aligned.

**Why P58 cares.** It is a cost in the code before P56, which no sitting of the arc can show. A bisect of `807b824b` to
`9d7e8dcf` under the same reading would name the commit; a step of 1% wants about 80 pairs.

**Origin.** The compressed blocks' parcels, reviewed 2026-12-20. *Contingent on* the `INSERT` scan standing as it did.

---

## A lone reader narrowed over a gzip dump of many tables reads slower, unattributed

**Fact.** With a lone reader's batch span narrowed to what its budget leaves, a typed query of 32 tables of a gzip dump
took about twice as long by the medians, slower in nine pairs of eleven, and gave back little memory; the unchanged
build alone ranged fourfold over the same pairs (`runs/m428-lone-span-20261227/`, `readings.log`, and `README.txt`,
which expected no movement, those scans holding parcels). The scans narrowed there are those whose budget declines the
parcel path. One such scan alone is no slower, and the unchanged build at small batches in every scan is not slow
(`discriminate.log`), so neither the batch's size nor a lone scan is the cause. The same query of a gzip custom archive
is level, and of a zstd dump unread, both builds ranging from 12 to 46 s.

**Why P58 cares.** It attributes this query's CPU already (above, `KD258`), and this reading is what holds a lone
reader's narrowing to a plain dump (`KD220`, "D84"). An `introspect` build's `slots_parcel_*`, both arms, says whether
the narrowed scans' parcels are decoded again. The cause found and removed, the condition goes.

**Origin.** The review of a lone reader's narrowing, 2026-12-27. *Contingent on* a lone reader keeping its span whole over a gzip dump
(`BlockSources::batch_span`); the arm that narrows it is that method answering `true` for every source.

---

## A gzip archive of one large table falls behind its twin past four workers

**Fact.** At the data level a gzip custom archive of `control` first parses level with its `.gz` twin at four jobs and
takes about twice as long at 12 and more at 24: the archive is held at its one inflate while the twin's tasks inflate
ahead ([`measurements.md`](measurements.md), "What a first parse's readers buy over a compressed stream"). The
maintainer accepted both cells at P51's grilling, the gap wanting an archive, one large table of cheap rows and a wide
machine at once.

**Why P58 cares.** It is an archive cell accepted slower than its plain twin, which the arc files here
([`roadmap.md`](roadmap.md), "The archive arc"). Its cause is named and its remedy filed to P53, so what is left for
this phase is whether the remedy was taken.

**Origin.** P51's grilling, 2026-12-27, P51's sitting reading the same. *Contingent on* P53 leaving the entry's inflate
ahead untaken.

---

## The kept koji archive caches are of cache format 139, which a build from 51.6 on refuses

**Fact.** Slice 51.6 moved the format to 140 for a fault in an `INSERT` run's checkpoints. The two archives hold no such
run, so the caches are right, but only a build of format 139 reads them; `runs/51.4.6-held-parcel/pgdt-now` is one.

**Why P58 cares.** Its search by profile reads both archives. With a later build each is parsed again first, at about
2 h 45 min.

**Origin.** 51.6, 2026-12-28. *Contingent on* neither having been
parsed again since.

---

## A gzip dump's metadata-level first parse is held by one thread, over a third of it a copy

**Fact.** Where nothing reads its rows, a gzip dump's first parse is scanned by the thread that takes the tasks' text, and
each read copies that text into the scan's chunk buffer. Over one 1.5 GiB block at 12 and 24 jobs, 37% and 38% of that
thread's samples are the copy, and at 24 its samples come to about the whole wall. At 4 jobs it is 9%, most of the rest
the thread's own inflating. The share is an upper bound on what the copy costs: without it the scan is the first to touch
text another core wrote. Read by hand, one profile a count and no figure (`runs/51.9-split-review/perf-metadata.log`, the
command in `README.txt` beside it).

**Why P58 cares.** It is a cost already in the code before P56, which its search by profile looks for, on the workload
that maps a dump and gathers nothing.

**Origin.** The review of 51.9's split, 2026-12-29. *Contingent on* a lone reader's text still being copied into its
chunk buffer (`Shared::read_here`). "D347" keeps the copy into a parcel, for what a parcel would hold; this read files
no parcel, so its ground is not this one's.

---

## An `.xz` file's `parse` gains at every count, which is what "D2" waited on to weigh a ceiling

**Fact.** `parallel-scan-throughput`'s `.xz` column, one `COPY` block of 24 MiB parcels at the metadata level, is faster
at each count than at the last, from one worker to the 23 its allowance seats ([`measurements.md`](measurements.md),
"What a second scan worker buys, and where the plain path stops"). Before "D340" two readers took one's time. Past
twelve the gain is small: twice the readers buy about a seventh. An unstated count is the source's recommendation, 23
there, and reads within that row's range.

**Why P58 cares.** An indexed compressed file recommends the CPU quota as a count, where a plain one recommends a
ceiling the pass probes ([`decisions.md`](decisions.md), "D2"). The curve has no dip left to stop a climb at two, so a
ceiling could be probed; whether the few percent the last readers buy are worth their bill, a parcel and a decode each,
is the question it opens. One file of one shape is read, and no strict parse and no query.

**Origin.** P51's sitting, 2026-12-31 (`runs/cid/51.13-sitting/READING.md`). *Contingent on* no later change to the fold
or the parcel cache.

---

## P51 accepted its slower cells, two of them attributed

**Fact.** Against `4a9aa2d5`, the tree at `d388501e` reads slower, or behind its plain twin, in these cells, each accepted
by the maintainer (`runs/cid/51.13-sitting/READING.md`). What is attributed was read by hand, no figure
(`runs/cid/51.14-plain-copy/README.txt`).

- **A plain dump's metadata-level `parse`, warm, at 8 to 24 stated jobs, by 9 to 19%.** The rolling fold's ("D52"): the
  same bytes copied out of tmpfs at more cycles each, in the copy itself and no lock or page fault. That memory is what the
  copies contend for is inferred and no counter read. Four workers were the fastest count before it and are still. A run
  stating no count, a cold one and one that gathers are not slower.
- **`held-unit-join`'s unstated leg, by about 5%**, 8% in user CPU. The joined `INSERT` loop's ("D199"): a cut inside a
  statement past a read chunk has the rest of it read twice, 0.47 GB of this input's 3.2. The baseline landed no cut in one,
  the input's long rows starting a piece's width apart. `insert_run`, holding none, is level.
- **A zstd archive's metadata-level first parse, by 7%**, and its data-level one at one job by 5%: P50's cell, above.
- **A gzip archive's first parse, 1.40 times its twin's at the metadata level** and four jobs: P50's cell, above. Its
  data-level ones past four workers are their own entry, above.
- **The typed query over `arrays`, by 7% in the sitting** and under 2% by the median of six pairs by hand, on level
  instructions; P50's sitting read it 2% slower.
- **Scattered cells**: `map-only` at 1000 and 4000 blocks, `dynamic-filter-topk` with its filter on, `gzip-resident`'s BGZF
  wall at 24 jobs, `per-block-quadratic`'s one block, and the walls of `peak-rss` and `rss-attribution` at 4000 blocks.
  `peak-rss`'s was slower in three pairs of three, as at P56's and not at P50's, on level instructions.

**Why P58 cares.** The first two name what a remedy would have to change. Two were refused for the plain one: windows that
drain kept beside the fold for one case, and fewer readers than a stated count. The blocks' group is the one P56's entry leaves open.

**Origin.** 51.14, 2027-01-01. *Contingent on* P53's sitting, which reads every one of these cells again.

---

## A gzip dump of blocks a few pallets long gains nothing past four jobs

**Fact.** Over 20 blocks of some 137 MiB, a gzip dump's gathering first parse takes as long at 24 jobs as at 4, where one
block of 1.5 GiB takes half the time (`runs/51.9-gzip-fold/README.txt`). What a block costs to enter, one piece wide and
widened by one a fold ("D341"), would account for it, and nothing traced it.

**Why P58 cares.** It is a cost of the shape, on a dump of many middling tables, where `first-parse-readers` reads one
large block a file.

**Origin.** The fold over a gzip dump, 2026-12-29. *Contingent on* "D341".
