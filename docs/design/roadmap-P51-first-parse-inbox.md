# P51 inbox — facts filed for its grilling

Evidence found in earlier phases that P51 (a first parse shared among readers) will need.
**This is a queue, not a document**: when P51 is grilled, walk every entry, fold
it into the spec or discard it as stale, and delete this file. See
`docs/process.md`, "Inboxes: facts filed by destination".

Each entry says what the fact is, why *this* phase cares, and where it came
from — go re-check the origin rather than trusting an entry that has aged.

---

## Only gzip's framing is inflated ahead

**Fact.** `pgdt-gzip-seek`'s serial pass and pallet decode read a zlib stream
([`decisions.md`](decisions.md), "D305"); `Parallel::resume` refuses its index, and
`Parallel::new` reads gzip. What ties the parallel pass to a member: a speculation looks for
a BGZF chain and a member's magic (`speculate/members.rs`, `find.rs`), reads an
eight-byte trailer and goes on to another member (`speculate.rs`), and its decoder takes
a symbol only with 64 bits held from its first (`native/inflate.rs`, `SYMBOL_LOOKAHEAD`), where a
zlib trailer holds 32, so a speculation reaching a stream's end is refused; a decode's
trailer event, and what compares it, hold a CRC-32 and a length (`chunk.rs`, `parallel.rs`).
The serial pass meets none of these: its walk of a static block needs no bits past a
symbol, and an entry's first pass steps that one at its frontier. The pass around the frontier is a gzip file's too
("D326"), so an entry inflated ahead needs another frontier and no other pass. Its read awaits a task for the frontier
alone: a decode behind it that waits is a panic (`first_pass/pass.rs`, `serve_behind`), so one inflating ahead there
needs that await too.

**Why P51 cares.** A custom archive's gzip entry inflating ahead needs each of these taught
zlib's framing.

**Origin.** The zlib framing's landing, 2026-12-13
([`decisions.md`](decisions.md), "D305").

---

## A first parse of one stream is bounded by its rows' statistics, on one thread

**Fact.** Until a compressed stream's first decode meets its end, its length is unknown and one reader scans it and
gathers its statistics (`crates/pgdt-mapping/src/interior.rs`, `arranged`; `first_pass.rs`, "One partition until the
end"), an entry of an archive and a plain dump through gzip, zstd or lz4 alike. At the default level that thread is
the floor, the decode beside it the lesser part. koji's gzip archive spends four fifths of its parse in
`buildroot_listing`, and read at the metadata level that entry goes by some ten times faster. `control_gz.gz`
at 12 jobs is inflated ahead and gains under a third of its default parse, where `control.sql` at 12 jobs gains seven
eighths of its own. Probes by hand, no figure: `runs/p50-grill-probe/` (`results.txt`, two reps a leg;
`koji-meta.rate`, the archive's bytes read by second) beside `runs/koji-custom-20261213-1530/full/progress`.

**Why P51 cares.** On koji neither entries read beside one another nor a gzip entry inflated ahead moves much: the
first is held by its longest entry, the second by the scan. What does is the decoded text of one stream handed to
several scanning readers, which is every compressed dump's gain and not an archive's alone.

**Origin.** P50's grilling, 2026-12-16.

---

## What a text's crossing to another cache domain costs, against what its rows do

**Fact.** A 1 MiB chunk written by a thread in one L3 domain and searched for its line ends by one in another costs the
search about four times what it does within the domain over lines of 240 bytes, 0.09 ns a byte more, and next to nothing
more over lines of 20 bytes (`runs/p50-grill-probe/crossing.c`, `crossing.txt`, three reps a leg, pinned; no figure).
Against that, a default parse of `control` spends about 1.5 ns a byte on a plain dump's rows, and koji's
`buildroot_listing` about 20. The metadata level's whole scan is about 0.1.

Three settled decisions bear on it. D281 has one thread read and scan a chunk. D126 keeps a first pass's frontier on one
thread, which a decode handed from reader to reader would undo. D295 refused a thread decoding ahead of the scan, on a
sitting whose every leg stated `--statistics-level metadata` (`scripts/measurement/shapes.py`, `FRAME_PASS`), where the
scan is nearly nothing; its `Reopens` names "a scan made dearer", and the default level's is.

**Why P51 cares.** At the data level a crossing costs some 6% of the rows' own work at `control`'s shape, less at
koji's, and is paid by the readers, who are many, not by the decode, which is one. At the metadata level it costs about
what the whole scan does. Four workers fill no one domain of the reference machine, three cores each. A gzip task
ahead of the frontier has the text of its chunk on its own thread already, and could scan it there with no crossing,
where today the frontier copies it out.

**Origin.** P50's grilling, 2026-12-16.

---

## A read stopped inside an entry begins it again on one reader

**Fact.** An entry's index is saved only when a read of the entry finishes
([`decisions.md`](decisions.md), "D333"), so a parse stopped inside one reads
it again from its first byte, by one reader. A plain compressed file's stopped first pass does keep its index as far as
it got, its scan resuming at a later block's start and its frontier at the last checkpoint
(`crates/pgdt-mapping/src/forward.rs`, `first_pass.rs`), but reads what lies behind the frontier by one reader too
("One partition until the end"). No reader takes an indexed part by several readers and the rest by a first pass.
A custom entry's places are filed only as its pass meets the end, the last of them that end
([`decisions.md`](decisions.md), "D334"), so a partial index of one would need them open-ended.

**Why P51 cares.** It gives a first read several readers. A reader of an indexed part and an unindexed rest is what
would make a partial index of an entry worth saving, and koji's `buildroot_listing`, two hours of one reader, is where
a stopped parse loses most.

**Origin.** P50's grilling, 2026-12-16, the maintainer agreeing an entry's partial index is not P50's.

---

## Readers splitting a compressed block wait at each window's end

**Fact.** A window's last piece finishes its line in the next window's first pallet, decoding a parcel of it alone while
its siblings are done (`KD252`; `crates/pgdt-mapping/src/interior.rs`, `run_region`). Over zstd at the default share two
readers take nearly one's time, and a share leaving pallets of four or five parcels spreads the wait
([`measurements.md`](measurements.md), "What a zstd or lz4 scan holds against its charge"). The `.xz` `parse`'s column
has the same shape and is not read for it. A query's replay cuts sub-streams once and has no windows.

**Why P51 cares.** It owns `KD252`: its fold of a stream whose end is unknown is cut in the same loop, which declines
an open extent today (`arranged`), and one scheduler serves both. Its design chooses
among the last piece leaving its unfinished line to the next window, pieces of several pallets, which "D8" refused
without weighing this, and the next window begun before one drains, which "D52" refused as speculative splitting. Each
moves every compressed `parse`, `.xz`'s default count among them ("D2" resting on its dip at two), and readers that stop
waiting fill the parcel they are billed.

**Origin.** The review of a binding share's resident, 2026-12-19. *Contingent on* `run_region`'s windows.

---

## Blocks smaller than a window are read orders of magnitude over

**Fact.** The leader cuts a window of up to `workers` partitions from a block's start, drains every piece, and `merge`
drops all past the first terminator, which the serial scan then reads again (`KD22`; `crates/pgdt-mapping/src/interior.rs`,
`scan_region`). Over a 57.6 MiB plain dump of 2,000 `COPY` blocks of some 29 KB, a probe and no figure, four workers read
149 times the file and took 19 times one worker's wall time, eight 268 times and 34
([`../status/history/2026-09-12.md`](../status/history/2026-09-12.md)); the probe predates today's window and is to be
taken again. No flag is needed to meet it on a compressed file, whose default is a worker a core, and no fixture shows
it, each being smaller than one partition. Neither the cut's width nor the floor is the fix: the leader learns a block's
extent before it commits a window.

**Why P51 cares.** `KD22` is promoted by a phase taking up leader scheduling, and P51 rebuilds this loop as the one
scheduler of both folds. Its grilling decides whether it owns the entry. Three more sit where it works: `KD177` and
`KD191`, a refusal the split words or orders otherwise than the serial scan does, and `KD235`, a zstd or lz4 first pass
billing every worker a whole pass, promoted by a phase reworking how a serial pass is charged.

**Origin.** The hygiene pass before P51, 2026-12-26, the maintainer agreeing it is no out-of-band item.
