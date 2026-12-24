# P50 inbox — facts filed for its grilling

Evidence found in earlier phases that P50 (archives read at speed) will need.
**This is a queue, not a document**: when P50 is grilled, walk every entry, fold
it into the spec or discard it as stale, and delete this file. See
`docs/process.md`, "Inboxes: facts filed by destination".

Each entry says what the fact is, why *this* phase cares, and where it came
from — go re-check the origin rather than trusting an entry that has aged.

---

## Both koji archives are kept

**Fact.** Both are of the same replica, 74 tables holding rows, 19,575,829,920 of them, each held to the plain dump's
counts, columns and types, and no field's value compared. Under `/mnt/ssd/fedora/scratch/pgdump_query/`:

- `koji-custom/koji-2026-07-23.custom.dump`, 112,914,627,082 bytes: `pg_dump -Fc`, gzip, every place stated. Its run is
  `runs/koji-custom-20261213-1530/`, whose `full/koji.pgdt` is cache format 122, which a later build refuses: a parse
  makes another.
- `koji-tar/koji-2026-07-23.tar.zst`, 71,373,530,523 bytes: `pg_dump -Ft | zstd` at its default level, one frame stating
  no length; `dry.tar.zst` beside it is six of its tables. `runs/koji-tar-20261215-1636/` made it, and the cache there
  is format 128, which a later build refuses. **Its complete map and index is
  `runs/p55.8-koji-tar-20261220-1232/full/cache/koji.pgdt`**, 6,683,767,701 bytes at format 135, made at the default
  share, 10%: 31,138 pallets of 31,155 parcels, 17 of them of two, all in `public.archive_rpm_components`. It is 9.4%
  of the dump, as the cache at 15% was, every byte written once: one file at the parse's end, whose last save, synced,
  took under half a second, and a peak resident the same as at 15%, each under `strace`
  (`runs/p54.9-koji-tar-20261217-1555/` at 15%, `runs/p55.8-koji-tar-20261220-1232/` at 10%, each's `HANDOFF.md`
  saying what its outputs are). Two caches of one dump do not compare byte for byte, each opening with its own id: the
  koji recipe compares what `info --json --detail` says of each.

Each run directory holds its `run.sh`, the `pgdt` it ran, what `info --json` said, and a `compare.py` against the plain
dump's `koji-order/info.json`; the first two made their archive too. The custom one's `compare.py` exits 1 over any
archive of the replica, the plain dump holding no `COPY` of `public.sessions`, which an archive lists empty.

**Why P50 cares.** No other archive in hand is large enough to split. The tar with its cache is also read with no parse
of hours first, for as long as the cache's format stands, which holds a table of indexes by stream already
(`CacheFile::streams`) so that P50's rows need not move it. What another
`--checkpoint-budget` would leave out of it is arithmetic over its windows (`runs/p55.7-share-20261220/out.txt`).

**Origin.** The checks by hand, 2026-12-13, 2026-12-15 and 2026-12-20, and the maintainer's word, 2026-12-16.

---

## What the cache and the parcel leave P50

**Fact.** Built, and what an indexed entry is to fit:

- **The table of indexes is `CacheFile::streams`**, a stream keyed by its entry's name, the file's own by none, and a
  load and a save take every stream in it. What hands a save an entry's index, and a source its own back, is unbuilt,
  and moves no format.
- **The budget rides on the window store** (`WindowStore::budgeted`, "D319"), so whoever opens a pass states it once:
  an entry, a stream of its own, wants one `PassWindows`, its `passed` counted from the entry's start.
- **`Partitioning::counted_from` moves a file's advice to a stretch of it**, the one place an arm over part of a file
  takes its file's cuts (a tar's member); an entry answering its own pallets needs none.
- **A pallet is keyed by its index and number** in the parcel cache; `PalletTask`'s equality compares its index's
  whole parcel start list, so a pallet of a partial index and of the complete one are unequal.
- **A source no run is registered with keeps no decoder standing** ("D324"): whoever reads a compressed source outside
  a pass or a plan registers a run first, or decodes a pallet of several parcels from its start at each read.
- **The baseline before P50 is one sitting of two builds** against `807b824b`, the commit before pallets were read a
  parcel at a time (`runs/p55.9-compressed-reads-20261220-1811/`): `gzip-first-pass`, `frame-first-pass`,
  `gzip-resident`'s indexed leg and `zstd-resident` at five reps, none slower, an A/A separating none. The `long`
  frame's first pass reads faster, unattributed, and its two indexed cells are uncompared, the parent refusing them at
  the figure's allowance. The `INSERT` parse is slower by one to two percent of user CPU, accepted, unattributed, no
  repair owed ([`../status/history/2026-12-20.md`](../status/history/2026-12-20.md), "55.6.1 reviewed: the slowdown is
  real and accepted").
- **What the cache's redrawing cost a first pass is read only for zstd's windows' compression** ("D114"): the
  published `gzip-first-pass`, `frame-first-pass` and `gzip-resident` were taken before the lock, the journal and the
  budget, and the sitting above reads only what followed them.

**Why P50 cares.** Its settled lines put each indexed entry in that table, a pass's budget and a pallet's key on these
items, and it times its own reads against that baseline.

**Origin.** The cache written once and the pallet read a parcel at a time, wrapped 2026-12-17 and 2026-12-21.
*Contingent on* the items named.

---

## The local first pass is concrete over the dump's file

**Fact.** The gzip, zstd and lz4 crates are fed slices and number a stream from
0, but `pgdt-io`'s local arms hold a `DumpFile`: `CodecPass::refill_from_file`
takes one, `codec_over` wants the index's compressed end to equal the file's stored
size, and a first pass's hand-over reopens the file by path
(`source/compressed/first_pass.rs`). gzip's `Parallel` wants its stream's exact
compressed length, which a custom entry states nowhere. The fetched arms read
any `ByteRangeSource`, recommend one worker and decline a blocking read.

**Why P50 cares.** Splitting an entry reuses those arms only once what they read
is an entry's de-framed stream rather than a file. A checkpoint resumed inside a
custom entry also needs its chunk's place in the file, chunk sizes varying by
method ([`postgres-invariants.md`](postgres-invariants.md), I111).

The entry source reuses none of them: it feeds each crate's serial pass itself, over a
trait of its own (`source/compressed/stream.rs`). It is itself over any `ByteRangeSource`, reading on its
caller's thread where its file gives a `blocking_read` and awaiting where it declines
(`source/entry.rs`, `EntryRead`, `fill`). So compressed bytes reach a decode three ways: a `DumpFile`, a fetched
source's windows, and an entry's stream.

An archive fetched, and one of compressed entries under a whole-file compression, are refused where the scan meets
them (`ArchiveRefusal::Remote`, `Compressed`; `crates/pgdt-dump/src/archive.rs`).

**Why P50 cares, besides.** What replaces `DumpFile` as a stream's stored bytes decides whether those two archives,
P53's, are sources composed or arms added.

**Origin.** The archive formats' grilling, 2026-12-12, the compressed entries' landing, and a review of the arc,
2026-12-21. *Contingent on* those files.

---

## A compressed entry is one reader's, and a read going back decodes it all again

**Fact.** An entry's source keeps one decode and no checkpoint
([`decisions.md`](decisions.md), "D306"; `crates/pgdt-io/src/source/entry/decode.rs`): a read
behind its last answer, a reader resumed from being parked, a repeat query and each back-fill
decode the entry from its start. All a plan keeps of one is one sub-stream's
(`Partitioning::by_one_reader`), two sub-streams otherwise taking turns at one decode. What it
runs is each codec's whole forward pass at the widest spacing, so zstd's walk and history ring
are paid for checkpoints nobody keeps.

**Why P50 cares.** A selective query over a large entry decodes up to its last kept run on
one core, and a resumed token decodes to where it stopped. Checkpoints would make either a
pallet's, and the marker is what to lift then.

**Origin.** The compressed entries' landing, 2026-12-13
([`decisions.md`](decisions.md), "D306"). *Contingent on* that file.

---

## Two readers of one entry each walk what lies before them

**Fact.** An uncompressed entry's offset is found by walking its chunks from its start or
from a place a read ended at (`crates/pgdt-io/src/source/entry.rs`), so the source advises
one partition. A block's kept runs of row groups are segments apart all the same, which
`distribute` spreads over the sub-streams (`stream/replay/partition.rs`), and each of those
walks the entry up to its own first. A repeat query, and each back-fill, walks it again.

**Why P50 cares.** A selective query over a large entry reads the file's bytes up to its
last kept run once a sub-stream. Whether a source's single partition should hold its
pruned runs together, or the places found be kept past the source, is this phase's.

**Origin.** The uncompressed entries' landing, 2026-12-13. *Contingent on* both files.

---

## No test holds an entry wide enough to split, and no archive's memory is measured

**Fact.** Every archive fixture's entries are small, and what rewrites one
(`crates/pgdt-fixtures/src/reframed.rs`) keeps its rows, so no compressed entry past a
checkpoint's spacing is read by any test. What a reader of an entry holds is arithmetic:
a compressed one's charge sums its decode and buffers
(`crates/pgdt-io/src/source/entry.rs`, `reader_bytes`), and an uncompressed one's leaves out
the framed bytes it reads through, `FRAMED_READ` at most.

**Why P50 cares.** Splitting an entry needs one generated by its test, as every wide input
is, never committed. "Resident stays inside the charge" needs the charge whole first.

**Origin.** The archive formats' wrap, 2026-12-13. *Contingent on* both files.

---

## The grilling's own notes are on the maintainer's machine

**Fact.** `runs/p50-grill-probe/CHECKPOINT.md`, ignored by git and on that machine alone, holds what this phase's
grilling left when the cache's redrawing was split from it: what is left of its tree, the probes by hand it rests on, their scripts and
output beside it (first parses by level and codec, koji's custom archive, a text crossing cache domains, windows
compressed), and the code facts read for it, each to be read against the code again.

Its code facts predate the cache written once and the pallet read a parcel at a time: it says cache format 128, a
"unit", `hint_parallelism`, one `compression` index a cache and an inbox of five entries, and names both phases' specs,
deleted since.

**Why P50 cares.** Its grilling goes on from that file, and deletes it when it ends.

**Origin.** P50's grilling, 2026-12-16. *Contingent on* the file being there: without it, the spec and this inbox are
the record.

---

## A share that binds leaves a parcel start where it withdraws a checkpoint

**Fact.** A checkpoint the budget withdraws stays as its parcel's start ([`decisions.md`](decisions.md), "D319",
"D320"), and a fetched read takes one parcel's compressed extent, in its stream's offsets (`Parcels::compressed`,
"D323").

**Why P50 cares.** Its settled line keeps a custom entry's places at each checkpoint, written when a checkpoint was
every place a read began at: a parcel inside a pallet then has no place of its own in the file, which a read fetching
its extent would want.

**Origin.** A review of the arc, 2026-12-21. *Contingent on* "D320" and "D323".

## An uncompressed custom entry's de-framed copy is a second read unit

**Fact.** A custom archive's uncompressed entry is read by copying its rows out of framed reads, `FRAMED_READ` at most,
into a slot the length of the read asked for (`crates/pgdt-io/src/source/entry.rs`, `EntryRead::read_at_most`): two
read units, where `BufferPool` describes one. One pool serving both has a reader holding its slot while it waits for a
framed read under a wait granted beside it ("D5"), and a framed read taking a free chunk. P56 holds a pool per read
unit, its entries' plaintext apart from the stored bytes ([`roadmap-P56-one-owner.md`](roadmap-P56-one-owner.md),
"Settled").

**Why P50 cares.** "The opened dump owns one budget, one chunk pool and one parcel cache" holds only if such an entry,
cut at its places, is read without that copy; otherwise its plaintext needs the decoded side's pool, as P56's
plaintext pool gives it, once the entry's own decode is gone.

**Origin.** The review of 56.3's calls, 2026-12-22. *Contingent on* `EntryRead::read_at_most`'s copy.

---

## No figure reads an archive

**Fact.** No shape or figure under `scripts/measurement/` names a custom, directory or tar dump, so no sitting times an
archive's read: P56's archive pools falling to two are pinned by `crates/pgdt-query/tests/bills.rs` alone. Each wrap
of the arc rebuilds its baseline, the commit before P56, from git ([`roadmap.md`](roadmap.md), "P50"), so a figure
landed by P50 times P56's archive change too, wherever that build runs the figure's command.

**Why P50 cares.** Its "what is checked and timed" designs the archive figure, which workload it times (an entry's
first read, a read again by index, many entries under one query) being P50's question, by the maintainer's word. The
figure is the phase's first slice, so every later slice is read by it, and a figure new to two builds has an A/A of its
own before it gates ([`measurements.md`](measurements.md), "The apparatus", "A gate holds every cell to the change").
Its must-pass wants a twin line as P51's has, an archive cell beside its plain twin's in one sitting on one build: a
cell slower than its twin is what a wrap files for P58 ([`roadmap.md`](roadmap.md), "P50").

**Origin.** P56's wrap sitting, 2026-12-23. *Contingent on* the register having no archive shape.
