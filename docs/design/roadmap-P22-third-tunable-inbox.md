# P22 inbox — facts filed for its grilling

Evidence that P22 (the third tunable) will need. **This is a queue, not a
document**: when P22 is grilled, walk every entry, fold it into the spec or
discard it as stale, and delete this file. See `docs/process.md`, "Inboxes:
facts filed by destination".

---

## The starve band is priced, and it kills

**Fact.** The 2026-09-16 attribution sitting ran the two starve-band legs this
phase's sketch asked 20.8 to price — an allowance at or above
`5 × (MEMORY_RESERVE − MEMORY_UNPOOLED_BOUND)` at a `--jobs` high enough that
`Parallelism::fit` solves the count against the margin ceiling. On the
`introspect` build, `control-xz24-starve-parse` was OOM-killed in **all five
reps**, and `wide-xz24-starve-parse` survived with a remainder of 392 MiB worst
and **6.6% of the limit left**. The slack one worker's step leaves is not
routinely large; in this arrangement it is the whole problem.

**Why P22 cares.** The sketch says a reading showing the slack is routinely
large "shrinks this phase or ends it". The reading says the opposite, so the
phase is not shrunk by it — and the starving case is now a measured
arrangement rather than an argument, which is what the sketch wanted before
grilling.

**Origin.** 2026-09-16, the statistics-memory wrap; readings in the sitting named by
[`../status/history/2026-09-16.md`](../status/history/2026-09-16.md).
*Contingent on* the `introspect` build's overhead not being what killed the
control leg — an attribution build takes an atomic per allocation, so the kill
is a censored reading, while the 6.6% headroom on the surviving leg is not.

---

## More memory can lose a table's statistics that less memory kept

**Fact.** Each reader an allowance newly seats takes what statistics had, so what is kept does not rise with the
allowance. As built, at 4 stated jobs over a one-table lz4 dump, the table's statistics were kept at 832, 928, 960 and
1,024 MiB and declined at 912, 944 and 980; over a gzip custom archive, kept at 848 and 928, declined at 880, 904, 912
and 944 (`runs/51.8.2-review/held.log`, one rep a cell; the table's hold 6 to 10 MiB, 11 to 14 at their peak). Over lz4
at two and at three workers the run that declined was the faster one. By hand, no figure.

**It is a default run's too**, over a zstd or lz4 dump, or a compressed archive one of whose entries not read yet is
stored in several MiB or states no place ("D2", "D336"): billed first are the readers a ceiling affords, up to one a MiB
stored, those one decode never feeds among them. At 1 GiB on 24 CPUs an lz4 dump and a gzip custom archive leave statistics 7 and 10 MiB and lose their one
table's, where one worker, and `--jobs 4` at the ceiling's speed, keep them
(`runs/cid/51.10.2-ceiling/README.txt`, 7); by allowance and source, in
[2026-12-29](../status/history/2026-12-29.md), "What a ceiling takes from a default parse's statistics".

**Why P22 cares.** Who has first claim on that stretch is this phase's to say: "D85" carves the workers first. The answer
also reopens how far a first pass decodes ahead under a tight allowance ("D295"), refused while it would move where
statistics are lost. Reopened, the form worth building is one parcel ahead until three readers are seated, then the
depth, then more readers; over a gzip dump at 1 GiB it costs a table its statistics. Four ahead was never read, three
being the most tried.

**Origin.** The reviews of how many parcels a pass keeps ahead and of 51.10's split, 2026-12-29. *Contingent on* "D85",
"D344" and "D2".

---

## A run whose first pass has ended reads on in that pass's budget

**Fact.** A run is carved once, by the bill of the first pass it opens with, and what it reads of a zstd or lz4 dump
after that pass has ended it reads in the same budget, by fewer readers than the finished index's bill would seat
(`KD267`). A second carve as the pass ends has its precedent: `pgdt query` carves its replay after its mapping pass,
around what is held ("D85"). Under an ample allowance it would take nothing anything holds. Under a tight one it takes
the workers first, and declines statistics the pass's own carve would have left room for. P51 did not take it: the
tables left as a pass ends lose next to nothing, and blocks read again after one are a run's finishing a map stopped at
another level, or the two rarer cases at the entry's marker.

**Why P22 cares.** Who has first claim on a tight allowance is this phase's to say, and a second carve asks it again in
the middle of a run, with statistics already held.

**Origin.** The review of 51.10.3, 2026-12-30 (`runs/cid/51.10.3-review/README.txt`). *Contingent on* "D85", "D344" and
`KD267`.

---

## A query bills its loaded statistics rather than reserving them

**Fact.** *A remainder that grows with the statistics volume is billed, not
reserved*: `pgdt query`'s mapping pass bills a loaded cache's statistics
against its allowance before resolving its worker count, so it resolves fewer
workers rather than being killed, and its replay is carved around the settled
table's, which it and its plan keep ([`decisions.md`](decisions.md), "D85"). It was taken before the
constant it is priced against, which this phase may replace. Its instrument is
kept: `instrument::statistics::statistics_loaded`, the heap a cache load hands a pass,
the first of those two terms and the one the instrument reads.

**Why P22 cares.** The billing is a fourth consumer resolving against the same
number, which is this phase's subject. Whether a query bills or reserves is
not separable from what the third tunable means.

**Origin.** 2026-09-16, the statistics-memory wrap, which registered the
branch; taken on 2026-09-23. [`roadmap.md`](roadmap.md), "P23 — Statistics
coverage and the resident reserve" holds the same fact and `KD34` the measured
gap.

---

## The carve's cap and margin ceiling are each derived in several places

**Fact.** The carve arithmetic is spread across `parallelism.rs`,
`arrangement.rs` and `memory.rs` in `pgdt-io`, and the cap and the margin
ceiling are each derived in two or three places (`parallelism.rs`, and twice
in `arrangement.rs`). `Parallelism::within_shared` and `fit` have no caller
outside `arrangement.rs`.

**Why P22 cares.** This phase rewrites what that number fans out into. Each
copy of a derivation is a site the change must find, so gathering them is
part of the change.

**Origin.** An architecture review at `ec20c8fd`, 2026-11-20. *Contingent on*
`crates/pgdt-io/src/parallelism.rs` and `arrangement.rs`.
