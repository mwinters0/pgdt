# P53 inbox — facts filed for its grilling

Evidence found in earlier phases that P53 (archives read wherever a dump is) will need.
**This is a queue, not a document**: when P53 is grilled, walk every entry, fold
it into the spec or discard it as stale, and delete this file. See
`docs/process.md`, "Inboxes: facts filed by destination".

Each entry says what the fact is, why *this* phase cares, and where it came
from — go re-check the origin rather than trusting an entry that has aged.

---

## A read dropped past an entry's rows is an error, not the interrupt

**Fact.** A pass reads an entry out past its rows to compare its checks
(`crates/pgdt-dump/src/block_source.rs`, `read_out`), and a parse reads the large objects' end
(`crates/pgdt-mapping/src/backfill/places.rs`, `finish`, `read_on`, `tar_ends_whole`), an
`INSERT` run's end being read so too (`unread.rs`, `inserts_whole`). None asks whether the error it
meets is the interrupt's, as a pass's other reads do (`cancelled_read`, `forward.rs`), so
a source that drops a read for one has it answered as a failure, what was read not saved.

**Why P53 cares.** Only a fetched source drops a read, and this phase reads an archive through
one; until then nothing reaches it.

**Origin.** A repoint, 2026-12-13. *Contingent on* both files.

---

## A fetched pallet is read a request a parcel, and nothing prices the requests

**Fact.** A fetched read landing inside a pallet of several parcels fetches each parcel before it, one request each,
from where its decoder stands (`FetchedCompressedSource::by_standing`, "D323"), and a read behind on the fetched
piecewise arm begins its pallet again. Every sitting of the parcel path was local: no figure prices a request, nor what
a binding share's wider pallets cost a fetched read. A custom archive's compressed entry keeps a place at each parcel's
start and not each pallet's alone ("D334"), so the extent of one parcel is known there too.

**Why P53 cares.** It reads an archive over HTTP, through the same arms, and a share leaving places out turns one
fetch into several; whether a fetched read should take a pallet's extent in one request when it lands inside one is
its call.

**Origin.** The pallet read a parcel at a time, wrapped 2026-12-21. *Contingent on* `fetched.rs`.

---

## What a cold reader asked of the page an outside reader starts from

**Fact.** Three readers given the README and the crates alone each found a query's whole path and each asked for the
same four things ([`arc-shape-forecast.md`](arc-shape-forecast.md), "What a cold reader said"): a page walking one
query down the layers, plain, compressed and archive; a glossary with the field's word beside ours; doc comments
opening with what the item does; and a picture of what wraps what, the byte sources and the memory objects, which of
those blocks and which only counts. The one given [`concepts.md`](concepts.md) wanted a row a concept with a plain
sentence, and the scripts' concepts elsewhere. Each stopped at memory: no `MemoryReservation`, an account of our own.
Three more at P50's wrap asked for the same, and all three for `replay` to be called a scan. Three at P51's asked for it
again, two for the rename and two for `stream/replay.rs` split, and all three met two types called `Draw`.

**Why P53 cares.** Its last slice before its sitting writes that page and replaces the forecast with it; holds the reviewers' path, the
provider down to the line the byte sources are read through, to the comment rule
([`../process.md`](../process.md), "The decision register"); and is held to the same blind read. Whether a data source
should reserve from DataFusion's pool is a question put to the reviewers, no mechanism moving in the arc.

**Origin.** P50's grilling, 2026-12-24; the reports are `runs/blind-read-20261224/`. *Contingent on* the forecast
standing.

---

## The repoint takes on a comment's form from this phase's wrap

**Fact.** A doc comment opens with one plain sentence saying what its item is or does, the repo's rule from 2026-12-24
for every comment written or edited. What stood before it converges by the arc's slices, in the files they touch, and
by this phase's pass; nothing sweeps the rest, and no script reads prose.

**Why P53 cares.** At its wrap the `repoint` skill's blind read of source comments takes the form on beside the
claims, so the rest of the tree converges a repoint at a time. That amends a skill, which the maintainer agreed to
then.

**Origin.** P50's grilling, 2026-12-24. *Contingent on* the rule's text in `process.md`.

---

## A decode fed windows of bytes through the read contract is returned to here

**Fact.** P50 has a decode pull its stream's bytes through one positioned read, a file's or a de-framed entry's, and
rejected for itself the tidier form: every decode fed windows of bytes read through the read contract, on either
driver, a file's own positioned read going, so the local and fetched arms differ only in how a window arrives. It moves
the gated local path through pooled chunks and changes what a decode is charged, so its slice 50.12 probed it first, on
a local zstd file's indexed decode, on a throwaway build
(`runs/p50.12-fed-windows-20261225-1210/`, `probe.py`'s docstring saying what would have refused each form):

- **Windows of a chunk cost no instructions**, a few thousandths of a percent fewer than the tree. Their resident set is
  not settled: a sitting of three reps put it past the criterion, one of ten did not, and the ten could hardly have.
- **Windows of a parcel's whole extent, as the fetched arm takes them, cost about 0.03% more**, the zeroing of buffers
  the pool will not keep, being longer than its slot. That refuses the form without a pool of a second unit. What more
  they held resident was less than what more they were charged, but at one reader.
- **The query's wall time is open**: its median was the higher with either window, the reps overlapping.

What building it showed the form needs:

- **A window is given back before the next is asked for, and before its decoder stands**, or a granted wait never ends
  on a pool each reader holds a buffer of ([`decisions.md`](decisions.md), "D5").
- **A read entering a pallet part-way is fed a parcel at a time**, or a window of the whole extent is the pallet's.
- **A compressed file's owner gains a pool of stored bytes**, where today it holds none.
- **An entry's windows are of de-framed bytes**, which come into the plaintext's pool; its framed bytes already come
  through the read contract. The probe did not build this, nor a piecewise read, a first pass or another codec.

**Why P53 cares.** An entry over HTTP wants windows of de-framed bytes, so the fetched arm meets the question in any
case, and the maintainer wants the tidier form wherever it is available: this phase's grilling decides it, on this
reading. If it takes the form, the resident set by live bytes and the query's wall time are read of the build that
lands.

**Origin.** P50's grilling, 2026-12-24, and 50.12. *Contingent on* `CompressedFileSource` pulling through `Positioned`.

---

## A compressed source over another would wait on its own pool

**Fact.** Every compressed source of a dump answers its reads out of its owner's one decode budget
([`decisions.md`](decisions.md), "D332"). A read across parcels, a piecewise read and a first pass's each hold a chunk of
that budget's pool while they decode. A source whose stored bytes are another compressed source's plaintext, an
archive's compressed entries inside a compressed file, would ask that pool for the inner read's chunk while holding its
own: under a granted wait, and one slot, that never ends ("D5"). A nested decode is also a second decoder in one
reader's hand, where the standing decoders are counted one a reader.

**Why P53 cares.** It lifts the refusal of `pg_dump -Fc | gzip`, the source over itself
([`roadmap.md`](roadmap.md), "P53"). The wait wants a pool a level or an
inner read that never waits, and the second decoder a charge.

**Origin.** P50's one decode budget, 2026-12-24. *Contingent on* `Holdings::decoding`.

---

## An uncompressed custom entry is one partition over a file giving no synchronous read

**Fact.** Each reader of an uncompressed entry keeps where its own last read ended, in the synchronous read it was given
([`decisions.md`](decisions.md), "D335"). An awaited read names no reader, so an entry's share one place, and over a file
declining a synchronous read, as a remote one does, `EntrySource::partitions` advises one partition for one reader, its
places known or not.

**Why P53 cares.** It reads an archive over HTTP, where one of uncompressed entries, plain or compressed whole, is then
one reader's on every read. Splitting it wants a place a reader: a read handle for the awaited path, or the framed
stretch of a piece fetched as a window.

**Origin.** The uncompressed entries' places, 2026-12-25. *Contingent on* `crates/pgdt-io/src/source/entry.rs`.

---

## Four gated figures no sitting of the arc has taken since P56's

**Fact.** P50's and P51's sittings against `4a9aa2d5` (`runs/p50.13-sitting-20261225-1412/READING.md`,
`runs/cid/51.13-sitting/READING.md`) left out `long-line-resident`, past the arc's cut, and `reserve`, `xzseek-checks`
and `xzseek-decoder-reuse`, which no two-build sitting has timed, so that each of the three owes an A/A first
([`measurements.md`](measurements.md), "The apparatus"). `zstd-resident`'s four readers within 2% read on `system` 0.3
MiB inside `MEMORY_UNPOOLED_BOUND` in P50's and 69.9 inside in P51's; the figure bands the shipped build alone, so
nothing refuses a cell past it there.

**Why P53 cares.** Its sitting takes every gated figure, and is the first of the arc to read P50's change and P51's in
these.

**Origin.** P50's sitting, 2026-12-25, and P51's, 2026-12-31.

---

## A custom entry's zlib stream inflated ahead wants de-framed bytes fed to its tasks

**Fact.** `pgdt-gzip-seek`'s serial pass and pallet decode read a zlib stream
([`decisions.md`](decisions.md), "D305"), and its parallel pass reads gzip alone: `Parallel::resume` refuses a zlib
index, a speculation looks for a BGZF chain and a member's magic (`speculate/members.rs`, `find.rs`), reads an
eight-byte trailer and goes on to another member (`speculate.rs`), and takes a symbol only with 64 bits held from its
first (`native/inflate.rs`, `SYMBOL_LOOKAHEAD`), where a zlib trailer holds 32; a decode's trailer event, and what
compares it, hold a CRC-32 and a length (`reach.rs`, `parallel.rs`). A read behind a frontier that waits is a panic
(`first_pass/pass.rs`, `serve_behind`), so a pass inflating ahead there needs the await a frontier's read has.
Framing is the smaller part. A custom entry states no length ("D331", whose `Reopens` is a pass cut into chunks over
a stream stating none), and its bytes are framed in chunks each stating only its own length (I111), so a task ahead
cannot be handed an offset in the stream unless the frames before it are walked: its tasks need de-framed bytes fed to
them, as a fetched file's tasks read one download beside its frontier (`first_pass/download.rs`). A directory
archive's `.gz` file has tasks ahead already.

**Why P53 cares.** It decides when a fetched entry wants windows of de-framed bytes ("A decode fed windows of bytes
through the read contract is returned to here"), and that feed is what this wants: with it, an entry inflated ahead is
the framing above. Without it a gzip archive of one large table is held at one inflate, level with its twin at four
workers and well behind at twelve and more
([`roadmap-P58-cost-of-shape-inbox.md`](roadmap-P58-cost-of-shape-inbox.md), "A gzip archive of one large table falls
behind its twin past four workers"). P51 leaves it: its trigger, the archive slower than its twin at four workers, was
read and is not tripped ([`measurements.md`](measurements.md), "What a first parse's readers buy over a compressed
stream").

**Origin.** The zlib framing's landing, 2026-12-13, and P51's grilling, 2026-12-27. *Contingent on* each site named.

---

## An archive's sources hold no parcel over a fetched file

**Fact.** A piece read by chunks over a fetched compressed file holds the parcel it is in by
`ByteRangeSource::read_holding`, made on the runtime ("D343"). A tar's member, a custom archive's entry and a
directory's file answer it `None`, no archive being fetched (`archive::met`), so an `INSERT` run read there in pieces
would decode, and download, some parcels again, and its fold tells no place (`ReaderThread::holds_for`).

**Why P53 cares.** It reads an archive over HTTP. A member's is its file's, at its own offsets, as its other reads are;
an entry's is its walk's over that file's, which holds one place for all its readers where the file gives no
synchronous read (`EntrySource::fill`), so it is one reader's until that moves.

**Origin.** The fetched dump's shared first parse, 2026-12-31. *Contingent on* `read_holding`.

---

## What a sitting of every gated figure meets

**Fact.** The harness builds `gzip-resident`'s gate twin and `zstd-resident`'s `introspect` leg with a figure's inputs
already staged on tmpfs, and a build is refused short of 16 GiB of available memory (`scripts/memory_limits.py`). Built
ahead from the same commit, both are found fresh. A sitting of hours runs as a system unit of its own, an agent's session
having a `/tmp` and `/var/tmp` no container sees (`runs/cid/51.13-sitting/launch.sh`), and there a gzip input still to be
generated needs `TMPDIR` set to a directory under `runs/`. `READING.md` beside it is made by that directory's scripts, which take a
run directory: cells beside earlier sittings', and the hand paragraphs quoting a number a fold took out.

**Why P53 cares.** Its sitting is the longest of the arc, over every gated figure, and each of these stops one partway.

**Origin.** P51's sitting, 2026-12-31. *Contingent on* the harness building those two legs where it does.
