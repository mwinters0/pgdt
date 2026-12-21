# P56 inbox — facts filed for its grilling

Evidence found in earlier phases that P56 (what a run's readers hold, owned by the opened dump) will need.
**This is a queue, not a document**: when P56 is grilled, walk every entry, fold
it into the spec or discard it as stale, and delete this file. See
`docs/process.md`, "Inboxes: facts filed by destination".

Each entry says what the fact is, why *this* phase cares, and where it came
from — go re-check the origin rather than trusting an entry that has aged.

---

## Every source holds its own pool and its own count of readers

**Fact.** `DecodeBudget` apportions the whole stated budget to its own pools
(`source/compressed/parcels.rs`), one a compressed source, local or fetched, beside that source's own standing
decoders (`Standing`, "D322"). A plain file's source, an entry's and a first pass each make a chunk pool and count the
runs reading them (`source/local.rs`, `source/entry.rs`, `first_pass.rs`; `Seats`, `Runs`, "D324"), an entry's pool
set to the whole budget of the runs it hears (`hint_run`). Eight sources answer `hint_run` and
`hint_parked`, three of them, a tar's member, a directory's and its entry's file, only to pass each on to a source
beneath. A query's plan holds one source for each block it
reads, an entry's its own, and registers the one run with each as it reads it
(`crates/pgdt-query/src/stream/replay/partition.rs`, `BlockSources`). A gzip first pass runs ahead the tasks the
allowance affords at a task's charge, less the frontier's one (`first_pass.rs`, `ahead_tasks`).

**Why P56 cares.** It builds the one owner P50's settled line has the opened dump hold, one budget, one chunk pool and
one parcel cache ([`roadmap-P50-indexed-entries.md`](roadmap-P50-indexed-entries.md), "Settled"), a line written
before a decoder stood between parcels and before a run registered: the standing decoders and the count of runs are a
source's too, and N entries opened as N sources make N of each. The aggregate is inferred from the per-source sites,
not observed. What a source recommends and charges a worker is a standing rule's to leave with it
([`roadmap.md`](roadmap.md), "A default runs as fast as the allocation permits").

**Origin.** An architecture review at `ec20c8fd`, 2026-11-20, read against the code again at P50's grilling,
2026-12-16, and at a review of the arc, 2026-12-21. *Contingent on* those files.

---

## lz4's and zstd's first passes are one pass written twice

**Fact.** With each codec's name put aside, `lz4/first_pass/feeding.rs` and `zstd/first_pass/feeding.rs` differ in 4
lines of 183, and the two `first_pass/pass.rs` in 122 of 1,006 by `diff`; gzip's is a third, with its tasks ahead
([`concepts.md`](concepts.md), "The byte sources", "Not in one place"). Each implements `CodecPass`, whose
`refill_from_file` takes a `DumpFile`.

**Why P56 cares.** It makes the two one. P50 then has every entry's first read a first pass and changes what a pass
reads its stored bytes from, and P51 how each is scanned: either lands once where the passes are one.

**Origin.** A review of the arc, 2026-12-21. *Contingent on* those files.
