# P50 inbox — facts filed for its grilling

Evidence found in earlier phases that P50 (archives read at speed) will need.
**This is a queue, not a document**: when P50 is grilled, walk every entry, fold
it into the spec or discard it as stale, and delete this file. See
`docs/process.md`, "Inboxes: facts filed by destination".

Each entry says what the fact is, why *this* phase cares, and where it came
from — go re-check the origin rather than trusting an entry that has aged.

---

## Every source sizes itself as the run's only source

**Fact.** `DecodeBudget` apportions the whole stated budget to its own pools
(`source/compressed/blocks.rs`), and a gzip first pass spawns up to `jobs − 1`
tasks (`source/compressed/first_pass.rs`). Each source answers for its own defaults
(`roadmap.md`, "A default runs as fast as the allocation permits"), as though
it were the only one.

**Why P50 cares.** N entries, or a directory's N files, opened as N sources make
N claims on `--jobs` and `--memory`; this phase decides who apportions them. The
aggregate is inferred from the per-source sites, not observed.

**Origin.** An architecture review at `ec20c8fd`, 2026-11-20. *Contingent on*
`crates/pgdt-io/src/source/compressed/blocks.rs`.

---

## One table is over half of koji's archive

**Fact.** Of the data in a gzip archive of the koji replica, `buildroot_listing` is 55.9% and `task` 33.2%, the next
table 2.2%. Of the plain dump's text the same two are 45% and 49%, so `task`, the smaller entry, decodes to the more
(`runs/koji-custom-20261213-1530/full/compare.txt`).

**Why P50 cares.** A reader an entry stops scaling near two on such an archive, which is why a large entry is split as
well as entries spread. Stored and decoded sizes rank the two differently, so a schedule by either is
wrong about the other.

**Origin.** The koji archive's check by hand, 2026-12-13.

---

## Both koji archives are kept

**Fact.** Both are of the same replica, 74 tables holding rows, 19,575,829,920 of them, each held to the plain dump's
counts, columns and types, and no field's value compared. Under `/mnt/ssd/fedora/scratch/pgdump_query/`:

- `koji-custom/koji-2026-07-23.custom.dump`, 112,914,627,082 bytes: `pg_dump -Fc`, gzip, every place stated. Its run is
  `runs/koji-custom-20261213-1530/`, whose `full/koji.pgdt` is cache format 122, which a later build refuses: a parse
  makes another.
- `koji-tar/koji-2026-07-23.tar.zst`, 71,373,530,523 bytes: `pg_dump -Ft | zstd` at its default level, one frame stating
  no length; `dry.tar.zst` beside it is six of its tables. Its run is `runs/koji-tar-20261215-1636/`, whose
  `full/koji.pgdt`, 65,352,275,051 bytes at format 128, is its complete map and index.

Each run directory holds the `run.sh` that made its archive and parsed it, the `pgdt` it ran, `info.json`, and a
`compare.py` against the plain dump's `koji-order/info.json`; the custom one's exits 1 over any archive of the replica,
the plain dump holding no `COPY` of `public.sessions`, which an archive lists empty.

**Why P50 cares.** No other archive in hand is large enough to split. The tar with its cache is also what shows `KD244`,
its second large table lying past the first, and what a save of its windows costs (below), neither needing a parse first.
A cache format this phase moves makes that cache unreadable, so what needs it is read before.

**Origin.** The two checks by hand, 2026-12-13 and 2026-12-15, and the maintainer's word, 2026-12-16.

---

## The cache holds exactly one compression index

**Fact.** `CacheFile::compression` is one `CompressionIndex`, and the window
section is its windows in checkpoint order, each followed by its CRC-32, with no
table, positions being running sums, the file refused unless it ends at the last of those
(`crates/pgdt-dump/src/cache/file/windows.rs`). `WindowProvider` is asked by
checkpoint number alone. Every save rewrites the whole section (D114). A
checkpoint at a stream's start has no window, so an entry under one spacing
(D113) records none.

**Why P50 cares.** An index for each large entry needs a format holding many,
and what a save rewrites is then the whole archive's windows.

**Origin.** The archive formats' grilling, 2026-12-12. *Contingent on* that file.

---

## Over a large zstd file, a save is the copy of its windows

**Fact.** koji's tar through zstd, parsed once, leaves a cache nine tenths the archive's size, all of it but some 15 MB the
windows, 2 MiB a checkpoint. Its parse read the archive once and, but for an early small save, two window sections: one after
`buildroot_listing`, and the whole of it after the last table, over nine minutes on the HDD with nothing on stderr. The three
account for the bytes the process read (`runs/koji-tar-20261215-1636/full/progress`, `koji-tar-parse.log`). What sets the
copy's rate, the disk or the CRC-32s, is unattributed. That is what reopens
[`decisions.md`](decisions.md), "D114": a save's copy of the section, not the index's, setting its duration. A plain
dump through zstd is saved by the same code, so the archive has no part in it.

**Why P50 cares.** It gives the cache an index for each large entry, so it redraws the section every save rewrites, and a
zstd archive's entries save windows as wide. Whether a save appends what is new, and whether a parse says it is saving, is
settled there or before it.

**Origin.** The koji tar's check by hand, 2026-12-15. *Contingent on* `crates/pgdt-dump/src/cache/file/windows.rs`.

---

## Only gzip's framing is inflated ahead, or persisted

**Fact.** `pgdt-gzip-seek`'s serial pass and unit decode read a zlib stream
([`decisions.md`](decisions.md), "D305"); `Parallel::resume` refuses its index, and
`Parallel::new` reads gzip. What ties the parallel pass to a member: a speculation looks for
a BGZF chain and a member's magic (`speculate/members.rs`, `find.rs`), reads an
eight-byte trailer and goes on to another member (`speculate.rs`), and its decoder takes
a symbol only with 64 bits held from its first (`native/inflate.rs`, `SYMBOL_LOOKAHEAD`), where a
zlib trailer holds 32, so a speculation reaching a stream's end is refused; a decode's
trailer event, and what compares it, hold a CRC-32 and a length (`chunk.rs`, `parallel.rs`).
The serial pass meets none of these: its walk of a static block needs no bits past a
symbol. `GzipIndex`'s persisted parts state no framing and no Adler-32
(`deflate/checkpoints.rs`).

**Why P50 cares.** A gzip entry's first pass inflating ahead needs each of these taught
zlib's framing, and a saved index of one needs both fields, the units' Adler-32 being what a
resumed pass compares the trailer by.

**Origin.** The zlib framing's landing, 2026-12-13
([`decisions.md`](decisions.md), "D305").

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

## A held statement's draws each count an entry's shared name

**Fact.** A position in an entry holds its name by a shared count, so each one a draw
makes for the ledger is an atomic count (`crates/pgdt-dump/src/scan/chunked.rs`,
`draw_here`; `Holder::begin`). An `INSERT` statement held past its chunk is joined and
drawn for a line at a time (D157), so there that is paid a line, where a `COPY` block
pays it a chunk.

**Why P50 cares.** An `--inserts` archive's entries read beside one another count on one
name an entry, from every thread reading a piece of it. No count of it exists: a plain
dump's positions hold no name.

**Origin.** Pricing a block's own source, 2026-12-13: over a plain dump the test for an entry alone is a
rise of the metadata level over held statements, accepted (`runs/callgrind-41.3-20261213/`).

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

## A stated `--jobs` bills each worker an entry's decode a parse never runs

**Fact.** The file's source of a compressed archive recommends one worker and charges each a
decode (`crates/pgdt-io/src/source/local.rs`, `default_workers`, `default_worker_memory`). A
stated count is carved as stated, though a mapping pass reads one entry at a time, so its
pieces' chunks are cut for decodes that do not run, and a query's batch span is
narrowed for readers its one sub-stream an entry never seats. lz4's is charged at its legacy maximum
("D285"), zstd's at the first entry's window.

**Why P50 cares.** Once entries are read beside one another the charge a worker is right and
the recommendation wrong; which entry sizes it, where their windows differ, is this phase's.

**Origin.** The compressed entries' landing, 2026-12-13
([`decisions.md`](decisions.md), "D306"). *Contingent on* that file.

---

## One compressed file makes a directory's unstated `--jobs` one reader

**Fact.** The count recommended is the archive's, and one entry of rows being compressed
makes it one (`crates/pgdt-io/src/source/local.rs`, `default_workers`), so the uncompressed
files of a directory somebody compressed in part are read by one reader too, until
`--jobs` is stated ([`decisions.md`](decisions.md), "D311"): a plain block's count is
an archive's none of whose files of rows is compressed.

**Why P50 cares.** Its unstated counts are by archive, a compressed one a count and an
uncompressed one a probed ceiling; a directory holding both is neither.

**Origin.** The review of what an archive is charged to decode, 2026-12-14. *Contingent on* that file.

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

## An archive stating no place hands out its entries one at a time

**Fact.** Where no place is stated, an entry's start is the end of the one before it, so a
parse of a custom archive learns it by reading that one to its end, and a query by walking each ahead of its own
([`decisions.md`](decisions.md), "D307"; `crates/pgdt-mapping/src/backfill/places.rs`). A walk
passes a chunk over only past what one 64 KiB read holds
(`crates/pgdt-io/src/source/entry/walk.rs`, `FRAMED_READ`), so over chunks of 4 KiB or a row
(I111) it reads the whole file, and one read is in flight at a time. A tar's walk reads
headers alone, each entry's end known once its header is, but decodes what lies between them
under a whole-file compression. Its speed is unmeasured.

**Why P50 cares.** Entries read beside one another need their places ahead of the readers: a
walk running before them is a second reading of the file where the chunks are short, and all
but free where they are v19's. Such an archive may have to stay one reader's.

**Origin.** The unplaced archives' landing, 2026-12-13. *Contingent on* both files.

---

## A read dropped past an entry's rows is an error, not the interrupt

**Fact.** A pass reads an entry out past its rows to compare its checks
(`crates/pgdt-dump/src/block_source.rs`, `read_out`), and a parse reads the large objects' end
(`crates/pgdt-mapping/src/backfill/places.rs`, `finish`, `read_on`, `tar_ends_whole`), an
`INSERT` run's end being read so too (`unread.rs`, `inserts_whole`). None asks whether the error it
meets is the interrupt's, as a pass's other reads do (`cancelled_read`, `forward.rs`), so
a source that drops a read for one has it answered as a failure, what was read not saved.

**Why P50 cares.** Only a fetched source drops a read, and this phase reads an archive through
one; until then nothing reaches it.

**Origin.** A repoint, 2026-12-13. *Contingent on* both files.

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
