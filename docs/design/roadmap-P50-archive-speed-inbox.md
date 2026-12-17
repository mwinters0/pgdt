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
  `runs/p54.9-koji-tar-20261217-1555/full/cache/koji.pgdt`**, 6,687,456,890 bytes at format 132, every unit at the
  shipped spacing.

Each run directory holds its `run.sh`, the `pgdt` it ran, what `info --json` said, and a `compare.py` against the plain
dump's `koji-order/info.json`; the first two made their archive too. The custom one's `compare.py` exits 1 over any
archive of the replica, the plain dump holding no `COPY` of `public.sessions`, which an archive lists empty.

**Why P50 cares.** No other archive in hand is large enough to split. The tar with its cache is also read with no parse
of hours first, for as long as the cache's format stands, and P54 leaves it so that P50's rows need not move it
([`roadmap-P54-cache-written-once.md`](roadmap-P54-cache-written-once.md), "Slices"). Its windows say what a
`--checkpoint-budget` would leave out of it: one under 12% leaves out some (`share.py` there, `full/share.txt`).

**Origin.** The three checks by hand, 2026-12-13, 2026-12-15 and 2026-12-17, and the maintainer's word, 2026-12-16.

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
trait of its own (`source/compressed/stream.rs`).

**Origin.** The archive formats' grilling, 2026-12-12, and the compressed entries' landing. *Contingent on* both files.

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
unit's, and the marker is what to lift then.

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

## A unit is both where a decode may begin and what a reader holds decoded

**Fact.** One spacing sets both. A checkpoint ends a unit, and the block path decodes a unit whole into a slot as long
as the file's widest and retains it (`crates/pgdt-io/src/source/compressed/blocks.rs`, "D15"), so the spacing
("D113", "D286") trades seek time against a cache's size and a reader's memory at once, and a checkpoint the budget
leaves out ("D319") widens every slot. The piecewise arm already separates them, decoding a unit a chunk at a time,
but through one live decoder a source, so by one reader (`KD35`); its marker says a `UnitRead` allows one each. A
reader would then hold its decoder and a small block in place of a unit: for zstd about three declared windows
("D287"), for gzip and lz4 far less than either.

What separating them leaves, or costs:

- The spacing still trades seek time against the cache's size: a block is reached by decoding its unit up to it.
- A unit has one check. The block path compares it before any of the unit is served, the piecewise arm as it leaves
  the unit, rows already out; a check a block is a change of the cache's format.
- A read behind the decoder begins the unit again, where a retained unit answers it.
- Cuts stay at checkpoints, so a wider spacing gives a small file fewer pieces.
- Nothing has read many readers' piecewise decode against the block path's.

**Why P50 cares.** It settles who owns the block cache and that a reader decodes the unit it scans
([`roadmap-P50-indexed-entries.md`](roadmap-P50-indexed-entries.md), "Settled"), and both rest on a unit being what
is held. The question is whether a block is smaller than a checkpoint's spacing, and, if so, what the spacing and
`--checkpoint-budget`'s default then are, memory no longer weighing on either. P54 ships both without it, the
maintainer deferring the trade to here.

**Origin.** The maintainer's question over P54.8's budget, 2026-12-17. *Contingent on* `blocks.rs`, and on `KD35`
being open.

---

## The grilling's own notes are on the maintainer's machine

**Fact.** `runs/p50-grill-probe/CHECKPOINT.md`, ignored by git and on that machine alone, holds what this phase's
grilling left when P54 was split from it: what is left of its tree, the probes by hand it rests on, their scripts and
output beside it (first parses by level and codec, koji's custom archive, a text crossing cache domains, windows
compressed), and the code facts read for it, each to be read against the code again.

**Why P50 cares.** Its grilling goes on from that file once P54 wraps, and deletes it when it ends.

**Origin.** P50's grilling, 2026-12-16. *Contingent on* the file being there: without it, the spec and this inbox are
the record.
