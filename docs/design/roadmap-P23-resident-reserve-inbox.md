# P23 inbox — facts filed for its grilling

Evidence that P23 (statistics coverage and the resident reserve) will need.
**This is a queue, not a document**: when P23 is grilled, walk every entry,
fold it into the spec or discard it as stale, and delete this file. See
`docs/process.md`, "Inboxes: facts filed by destination".

---

## mimalloc reads back every option by name

**Fact.** mimalloc 3.3.2 exports `mi_options_print_out(out, arg)`
(`src/options.c`), which writes each option's name and value as mimalloc holds
it, through a caller's output function. `libmimalloc-sys` 0.1.49 does not
declare it, nor v3's purge options (`UF6`). `pgdt` reaches the one option it
sets, the purge delay, through a C shim compiled against mimalloc's own header
(`crates/pgdt/src/alloc/purge.c`, built by `crates/pgdt/build.rs`), so the
compiler names it; reading a further option back, or all of them through
`mi_options_print_out`, is one more shim function, with no index to count.

**Why P23 cares.** If P23 confirms the pallet mimalloc keeps by switching an
option off, or sets one as the remedy, the instrument has to show the option
reached mimalloc rather than assume it. Whether it reads back the options it
switches or every one is P23's call; neither needs a hand-counted index or a
test guarding one.

**Origin.** 2026-10-06
([`../status/history/2026-10-06.md`](../status/history/2026-10-06.md),
"30.8's read-back goes with it"); the shim, 2026-11-19
(`crates/pgdt/src/alloc/purge.c`). *Contingent
on* mimalloc still exporting `mi_options_print_out`, and on
`libmimalloc-sys` still exporting its include directory.

---

## The pallet mimalloc keeps of a 128 MiB block

**Fact.** At 128 MiB blocks in `-m 1536m` and `-m 2g`, the instrument build
reads two terms above the charge. The program's live high-water exceeds
Rust's share of `Billed` (a reader's parcel slot and chunk buffer plus the
pool's list; the decoder footprint is C's) by one pallet from two readers up,
on both builds, at `27593d2c`; at `5629ecfa` it does so at five readers alone,
in two reps of three (`runs/measure-20261021T151351/`), and at `eac49121` from
two readers up: the parcel the leader's chunk pinned in those builds, which it
lets go of (`ChunkedScanner::let_go`). With it gone, one rep in six at 1900 and
at 2700 MiB still peaks about 100 MiB over the other five, inside
`MEMORY_UNPOOLED_BOUND` and unattributed (`runs/m462-leader-chunk/tight.log`).
Peak RSS less Rust's live high-water and glibc's is, on the shipped build in
four reps of six, the process's non-heap baseline plus about one pallet, which the `system` twins never show (`KD34`): neither
term alone leaves the `-m 1536m` leg short of the margin. glibc's high-water
is within a few MiB of the decoder footprint, so it is not C. Readings:
`runs/measure-20261005T193210/` (`--alone`, not publishable; each instrument
rep's report under `instrument/`). Read in `libmimalloc-sys` 0.1.49's
mimalloc 3.3.2 (`c_src/mimalloc/v3/src/`), source and not a reading, the
candidates are two:

- **`purge_delay`** (1000 ms): a 128 MiB block is an arena's huge singleton
  page, not a direct mmap (only an object past `arena_max_object_size`, 2 GiB,
  is), retired at once on its owner's free and kept committed until a purge,
  which runs only from an allocator call, at most once per delay/10 — there
  is no timer. A purge decommits (`MADV_DONTNEED`), so resident drops at
  once; `0` purges inside the free, `-1` never.
- **A cross-thread free**: a block freed by a thread not owning its page
  waits on the page's `xthread_free` list until its owner collects, unless
  the page is abandoned (`free.c`, `mi_free_block_mt`); `purge_delay` does
  not reach it. `pgdt` frees cross-thread on every path — each read and each
  parse is its own `spawn_blocking` task but a mapping pass's piece's, both on
  one thread the piece keeps (`docs/design/decisions.md`, "D281"), and a block's last `Arc` drops on
  whichever task evicts it or ends a scan holding its
  view (`source/compressed/parcels.rs`, `ParcelCache::slot`, `claim`; `source/pool.rs`, `PooledBuffer`'s
  `Drop`); a
  straddling first read's chunk buffer, never pooled, likewise.

An option is set by `MIMALLOC_<NAME>` at init or `mi_option_set` at any time,
each purge reading the delay afresh; upstream DataFusion sets none. The
release build's statistics keep `purged` and `purge_calls` but no
abandonment or reclaim count (`crates/pgdt/src/introspect.rs`, `readings_of`), so
neither candidate is confirmed by any reading the instrument takes. Peak RSS
less the live and glibc high-waters is the retention reading; mimalloc's
committed high-water is not resident at a moment, and `Billed` whole carries
C's footprint the counter cannot see.

**Why P23 cares.** It re-fits `MEMORY_RESERVE` and `MEMORY_UNPOOLED_BOUND`
under mimalloc. A remedy for the retained pallet must first be confirmed by
switching the candidate off with mimalloc's own option, and is chosen in D13's order: a library change suiting both
allocators first, an option as a default the environment overrides second
([`decisions.md`](decisions.md), "D13"). `pgdt` sets the purge delay as its
default (D13), so this phase re-fits the constants under the delay that
ships.

**Origin.** The diagnostic sitting on the instrument build, 2026-10-05, at `27593d2c`
([`../status/history/2026-10-05.md`](../status/history/2026-10-05.md),
"30.7's sitting"). *Contingent on* mimalloc 3.3.2 and the parcel cache's
eviction paths as they stand.

---

## The reserve stops absorbing a carried line

**Fact.** The line a reader carries across chunks was charged to no term,
`MEMORY_RESERVE` absorbing it under a 64 MiB line limit, when the `reserve`
figure was read. It is now charged to a ledger carved from the allowance
([`decisions.md`](decisions.md), "D157") and bounded only by I71's bound
([`decisions.md`](decisions.md), "D164").

**Why P23 cares.** The reserve's premise loses a term it was read over, so
re-setting it against the `reserve` figure (`KD34`) prices the reserve without
the carried line.

**Origin.** The line ledger's grilling, 2026-10-31.

---

## The reference dump's query run holds past the predicted resident at every purge delay

**Fact.** `margin_allowance` (`pgdt-io`'s `memory`) holds a run's predicted resident, its charge
plus `MEMORY_UNPOOLED_BOUND`, to `100 − MEMORY_MARGIN_PERCENT` percent of the
allowance. The query run on the reference dump — `pgdt sql`'s `count(*)` and
`sum(octet_length(msg))` over the `.xz` block holding its longest line under
`SET pgdump.memory`, eight readers carved — peaks past that share at every
purge delay read, the zero delay
included, there by about a quarter of a gigabyte, and at 100 ms within a third
of a percent of the allowance itself
(`runs/p33.32-query-delays-20261117-0959/readings.txt`,
`runs/p33.32-query-above-100-20261117-1334/readings.txt`). Its live Rust heap
is under the allowance; the rest is the held line's mapping, liblzma's
decoders and what mimalloc keeps unpurged
(`runs/p33.7-query-hand-run-20261117-0320/`). At the zero delay about 555 MiB
of its peak lies outside the `introspect` build's block tracker: the
`introspect` report's `mallinfo_*` lines beside the mapping's size at the peak
would attribute it.

**Why P23 cares.** It is `KD34`'s class read on a real dump: what a compressed
`query` holds past its charge, which `MEMORY_UNPOOLED_BOUND` is meant to
bound. The re-fit under the delay that ships (above) has this reading beside
its generated grid, and a bound that covers it lowers the margin's ceiling and
so this run's carve. The purge delay is chosen on throughput and what it keeps
is a term the binary states and bills, `pgdt`'s `RETAINED_BOUND`
([`decisions.md`](decisions.md), "D165"), so a bound re-fit here reads what is
left past it: the remainder net of that stated term, which is part of the
predicted resident beside the charge, and never the term again under "the
allocators' per-thread retention" the bound's rustdoc names. The floor takes
off `MEMORY_RESERVE` rather than this bound ([`decisions.md`](decisions.md),
"D161"), and the reserve was last
read at mimalloc's own delay, so its re-take is read net of the term too.
`measure.py`'s
`charge_model_problem` still reads a cell's remainder against the bound with
that term in it. Nor is a run's excess where its scan
exposes fewer partitions than `target_partitions` the bound's to cover: that is
the repartition's copies, `KD174`.

**Origin.** The purge delay's readings, reviewed with the maintainer, 2026-11-17; the
term netted out and `KD174` set apart reviewed with them, 2026-11-18.
*Contingent on* mimalloc 3.3.2 and the ledger's line charge at the plan's
factor ([`decisions.md`](decisions.md), "D160").

## What the purge delay keeps at the floor is unread past one carved parse

**Fact.** D165 bills `RETAINED_BOUND` at the floor in full, keeping it there for
a parked floor, one whose readers parked down to one having freed what they
held ([`decisions.md`](decisions.md), "D165"). The one floor run taken is
carved, not parked: a strict `pgdt parse` of the reference dump at
813 MiB, one reader and no repartition, kept a few percent of the bound at
the 100 ms delay over zero, one rep a leg
(`runs/p33.7-strict-floor-20261119-0050/readings.txt`). The bound's own grid is
`pgdt sql` alone, a repartition above its scan
(`runs/p33.34-delay-readers-20261118/readings.txt`). Under mimalloc 3.3.2 a
delayed purge is process-wide: whichever thread next frees or abandons a page
purges the expired arena ranges (`arena.c`, `mi_arenas_try_purge`), so a
parked reader's freed pages are not obviously kept by its parking. An arena's
purge expiry is armed at its first pending free and never extended
(`mi_arena_schedule_purge`), and a zero delay purges inside the free, so a
delay keeps at most the free rate times the delay. Nothing has read a parked
floor.

**Why P23 cares.** It re-fits `MEMORY_RESERVE` and `MEMORY_UNPOOLED_BOUND`
net of this term, and the three are billed together on the floor: with the
reserve they set the smallest `--memory` a strict parse of the reference dump
passes under: above 640 MiB the floor is the allowance less `MEMORY_RESERVE`,
`WorkerMemory::at(1)`, `RETAINED_BOUND` and the statistics held, `at(1)` on
the `.xz` read off a refusal by resuming a copy of a refused cache lower
(`runs/p33.7-strict-floor-20261119-0050/HANDOFF.md`), and 813 MiB is the
smallest whole MiB whose floor holds two read chunks, the most a parse holds
of any line (D138). Re-derive it when any of those terms moves. So the
grid that re-fits them takes D165's floor runs too: carved and parked, at the
shipped delay and zero, `parse` and `sql`, with `parse` parked from several
readers so that a bound per command — `parse` holding no DataFusion plan and so
no repartition, and its caller already stating `ArrangementRequest::retained`
— is read rather than assumed. A parked floor two steps under the bound over a
zero delay is D165's `Reopens`.

**Origin.** The strict floor run, reviewed with the maintainer, 2026-11-19.
*Contingent on* mimalloc 3.3.2 and the 100 ms `PURGE_DELAY_MS`.

---

## What the bill leaves the floor, and what a replay holds undrawn

**Fact.** Under `pgdt`'s bill the cap never binds on a run with an allowance,
and statistics gather nothing at or below 720 MiB, `RETAINED_BOUND` exceeding
`MEMORY_RESERVE − MEMORY_UNPOOLED_BOUND`; `memory.rs`'s account of the bands is
the library's and leaves the bill out. A parse's floor subtracts the statistics
its cache handed it, so a back-fill growing the cache makes the next parse
refuse more lines (D161). A replay holds a line's bytes with no draw in two
places: a drawn row a filter drops keeps its bytes in the carry and the
retained chunks until its chunk's events end, across a yield, at most one line
per sub-stream; and a row cut before waits for its re-draw with the line in its
carry, which it cannot give up (D159).

**Why P23 cares.** It re-fits the reserve and the unpooled bound against what
is resident: both bands move with that fit, and both undrawn holdings are
resident no term bills. Statistics yielding to nothing at the floor is P26's to
move, if it moves what statistics may hold.

**Origin.** The line ledger's wrap, 2026-11-19, read off `arrangement.rs`,
`memory.rs` and `stream/replay.rs` at `6f5f8228`.

---

## What `long-line-resident` leaves unattributed

**Fact.** A four-worker long-line parse is slower than a one-worker one at
every length and kind (`runs/long-line-resident-20261118-2206/log`'s wall
clocks, which no figure publishes). A parse grows slowly with its line, which
the figure states, unattributed. A four-partition query over escaped text or
`bytea` holds less than four lines and four copies, increasingly with the line.
Under the resident wrapper a query over escaped text is slower than at
`93428ef7`, and a strict parse over `bytea` slower at `543e5877` than at
`4cb97fd4`. What the 100 ms delay keeps over zero on the query run at one, two,
six and seven readers is confounded by UF5's repartition, the two peaks falling
at different moments (`runs/p33.34-delay-readers-20261118/`).

**Why P23 cares.** Each is resident or time a re-fit reads beside its grid, and
each names what would attribute it: a `--profile-recipe` profile of a
four-worker parse over `long_text_512`; the `introspect` build's live peak at
512 MiB and at the bound, for whether the growth is Rust's heap; the same for
whether each partition's copy is live at the peak; a `--count-pair` over each
slower pass; both delays with `target_partitions` at the carved count.

**Origin.** The `long-line-resident` re-takes and the delay grid, 2026-11-18.

---

## A real dump's coverage under 8 GB

**Fact.** At `112a7d4a`, `pgdt parse` of Datanommer's `.xz` under `-m 8g`
resolves a statistics allowance it fills before the file ends: the latest 35
TimescaleDB chunks, 13 older ones written after them, and `users_messages`
decline (`runs/m335-datanommer-parse-20261202/parse.log`), and a back-fill of
them under `-m 15g` declines nothing, holding about a third as much again
(`runs/m335-datanommer-reparse-20261202/parse.log`). A one-day query on the
hypertable then reads those 48 chunks whole, minutes where full statistics take
seconds, and the newest chunks are the ones a user asks of first
(`runs/m335-datanommer-query-20261202/`).

**Why P23 cares.** It is `KD33` on the reference dump, in the container a user
reported running: a granularity derived from the dump's length is held to
covering this file under 8 GB, and the decline's order — the file's tail,
which here is the newest data — is what a remedy that still declines somewhere
has to choose against.

**Origin.** `M335`, 2026-12-02
([`../status/history/2026-12-02.md`](../status/history/2026-12-02.md), "M335:
the parent's excess is its pruned descendants' header reads"). *Contingent on*
statistics' sizing at `112a7d4a` and the dump's block layout.

---

## Retention billed twice empties `pgdt`'s floor, refusing compressed input

**Fact.** `pgdt` bills `RETAINED_BOUND` (`crates/pgdt/src/alloc.rs`) off the
floor (D165) on top of `MEMORY_RESERVE`, whose `MEMORY_UNPOOLED_BOUND` was read
with allocator retention and a decoder's unbilled state inside it
(`crates/pgdt-io/src/memory.rs`). So `one_reader_leaves` holds nothing until the
allowance passes one reader's whole charge by `MEMORY_RESERVE + RETAINED_BOUND`,
and the margin's room nothing until `margin_allowance` passes `RETAINED_BOUND`:
arithmetic between the constants. Below both, a line held past its chunk is
refused (D161), and so, since 18.5.3, is every compressed input, a decode being
a charge the floor holds; a small container reads no gzip dump at all. The
lower of the two sets the refusal's least allowance: the cap's near
`MEMORY_RESERVE + RETAINED_BOUND` past one reader's charge, the margin's near
720 MiB, so a large-block file's refusal ends near 720 MiB and a small-block
one's below it; past it a large-block file reads, its parcel path declined
(`runs/p18.5.3-decoder-floor/refused-tests.log`, `band-probe.txt`).

**Why P23 cares.** D165's reopen already names P23 re-fitting
`MEMORY_UNPOOLED_BOUND` and `MEMORY_RESERVE` net of `RETAINED_BOUND`; that
re-fit is now what sets the least allowance any compressed read in `pgdt` is
admitted at, not only the margin, so the band is a figure P23 should report.

**Origin.** 2026-12-09
([`../status/history/2026-12-09.md`](../status/history/2026-12-09.md),
"Decisions reviewed: 18.5.3 under `pgdt`'s retained bound"); the margin's
route, 18.5.3's landing. *Contingent on* D165 billing retention off the floor,
and the reserve, the margin and the unpooled bound at `867c5535`.

---

## The `reserve` axis runs into the floor

**Fact.** `RESERVE_LIMITS` (`scripts/measurement/shapes.py`) was chosen for the
counts the stored sitting reads, at `3a34f062`, before `RETAINED_BOUND` was
billed off the floor (D165). On the shipped build at `19f9f5a0`, `512m` and
`544m` are refused at planning for both inputs, "Retention billed twice empties
`pgdt`'s floor" being why; a refusal exits non-zero and is not a kill, so
`timing.py` ends a sitting there (`KILL_TOLERANT`). The 24 MiB family resolves
4, 5, 11 and 18 readers at `1g`, `1088m`, `1536m` and `2g`, against the table's
10, 11, 17 and 24; the 128 MiB family 1, 1, 1 and 4, two distinct counts
against `RESERVE_FIT_MIN_COUNTS`' three. Each limit's intent is in
`RESERVE_LIMITS`' comment, and none holds: no bottom leg at the rule's worst
headroom, no below-depth 24 MiB count, no 128 MiB fit.

**Why P23 cares.** P23 re-takes `reserve` against the constants it re-fits net
of `RETAINED_BOUND`, so it re-derives the axis from those intents first, and
decides whether a planning refusal is a reading the figure records, as a kill
is, rather than an apparatus failure.

**Origin.** The repoint of 2026-12-21, reviewed that day
([`../status/history/2026-12-21.md`](../status/history/2026-12-21.md),
"Decisions reviewed: P55's wrap repoint findings"): each limit's arrangement
read by a contained `pgdt parse` on the 12-20 release-image build. *Contingent
on* `RETAINED_BOUND`, `MEMORY_RESERVE` and the decode floor at `19f9f5a0`.

---

## Two peaks a first parse leaves unattributed

**Fact.** Over `.xz` blocks of 128 MiB, four readers stood 281 MiB over their bill in one rep of three, past
`MEMORY_UNPOOLED_BOUND` (`runs/51.3.1-freed-reader/README.txt`, `tight.log`). 128 were the leader's parcel, which a split
no longer holds, about 34 what one job stands over its own bill, and about 119 are unattributed, a parcel freed and kept by mimalloc
(`KD34`) the candidate. A fetched gzip dump's gathering parse at eight jobs, inside its bill, peaks some 100 MiB above
the local one, 56 of them its download's pieces and the rest unattributed (`runs/cid/51.11-fetched/bill.log`); the copy of
a piece (`KD152`) is a candidate.

**Why P23 cares.** The bound is what it re-fits, and the first went past it, by less than the parcel a split has since let
go. The `introspect` build's block tracker says of the first whether the bytes are live, and a reading of the
fetched pass's allocations names the second.

**Origin.** The rolling fold's freed reader, 2026-12-27, and the fetched dump shared, 2026-12-31. *Contingent on* no
re-take of `tight.log`'s arrangement since.
