# Out-of-band work

The ledger of work that belongs to no phase. It sits beside
[`roadmap.md`](../design/roadmap.md)'s phase index rather than inside it because it grows
monotonically between keystones: a register read only as far as somebody's
window reaches is one that reissues a number already spoken for, and the rows
here are a work queue as well as a record. The rule it implements is
[`../process.md`](../process.md), "Out-of-band work".

An item is the kind of change that fits one session and answers to no phase's
intent: a CLI ergonomics change, a defect fix that changes no decision. It gets
a number `M<k>` and **one terse ledger line** — date, what changed, whether it
blocks the open phase, and the history entry that says why — in the table
below the watermark, started again by the first item admitted after a
keystone. Nothing else: no spec (there was no intent doc to write), and no notes doc,
because the history entry *is* the notes. If out-of-band work turns up a fact
an unspecified phase needs, that fact goes in that phase's inbox, as always.

**A number is allocated on admission, not on landing.** An item queued for
later takes its `M<k>` and its row when it is admitted, with the Date column
empty until it lands — or naming the day it was withdrawn, where it never
will — so a queued item can be cited by number, and so this
table stays the authority on which numbers are spent. Row order is allocation
order, which is why a queued row may sit above one that landed before it.

**The admitting session sets the Blocks column, because only it knows.** An
item admitted while a phase is open is either in the way of that phase's
remaining slices or it is not, and the session that just finished grilling the
decision can say which; a session picking the row up weeks later cannot, and
guesses. `Blocks` names the open phase when that phase's remaining slices
should not be landed around it, and is empty otherwise. It is read by the
unattended loop — [`.claude/skills/go/SKILL.md`](../../.claude/skills/go/SKILL.md)
takes a blocking row ahead of the next unticked slice, and with no phase open
takes every row in allocation order — and cleared when the
item lands, at the same time the Date is filled in.

**Admission rule.** An item is out-of-band only if it changes no decision any
spec records **and** fits one session. Anything that changes a decision goes
back through grilling → spec amendment → a numbered slice; that rule is what
keeps this ledger from becoming where design work goes to avoid review. **A
row is a commitment to build**, the unattended loop taking the lowest undated
one: a gap nobody has decided to close is a `KD<k>` **(c) unowned**, and one
that is no gap is rescinded, its number spent.

**Ledger lines stay one line each.** The file is read as an index, never as an
account — the detail lives in the dated history entry it points at. It grows
until a keystone, which strikes it along with the phase docs and leaves a
watermark saying which numbers are spent (`../process.md`, "The out-of-band
ledger is struck too").

**M1–M414 are spent**, and nothing at or below `M414` is reused; those the
table below carries are outstanding, and the rest are struck. That is a
high-water mark rather than a claim that every one of them landed: some were
absorbed into a neighbour, folded into a phase slice or withdrawn, and their
numbers are spent all the same. What each struck item decided is filed by kind —
[`decisions.md`](../design/decisions.md) for a mechanism, or the code's own comment where
the call is local to one item,
[`measurements.md`](../design/measurements.md) for an apparatus change,
[`postgres-invariants.md`](../design/postgres-invariants.md) and
[`runtime-invariants.md`](../design/runtime-invariants.md) for an external fact,
[`../status/deficiencies.md`](deficiencies.md) for a limit left open,
[`../manual/`](../manual/) for a flag,
[`decisions.md`](../design/decisions.md), [`../process.md`](../process.md) and
[`.claude/skills/`](../../.claude/skills/) for a rule — and why it was done is
in the dated history entry it was filed under.

## The ledger

**The table below carries what is still outstanding**, and is written on by
the next item admitted. A landed row is provenance and went with the rest of
the centering; a row whose Date is still empty is a live obligation and stays,
since a number is allocated on admission and the unattended loop reads this
table as a work queue.

| Item | Date | What changed | Blocks | Why |
|---|---|---|---|---|
| M404 | 2026-12-18 | The harness says "parcel" for the parcel path and the parcel cache's pool, and "pallet" for a pallet: at once wherever no stored sitting looks the name up (its comments and identifiers, `measurements.md`'s hand prose), and at a figure's next sitting wherever one does — its reading keys, commands, an instrument's shapes and printed keys, rendered labels and id (`reserve`, `parallel-peak-rss`, `parallel-scan-throughput`, `gzip-resident`, `zstd-resident`, `gzseek-backend`, `gzseek-spacing`, `cache-written`), a marker at each such site until then | | [2026-12-18](history/2026-12-18.md), "`M403`'s stopping point reviewed", "`M404`'s list reviewed", "`M404` landed: the harness's parcel and pallet" |
| M406 | 2026-12-24 | A figure's rendered labels and prose say "parcel" and "pallet" at once, their `M404:` markers gone, folded into `measurements.md` by `--render` of `parallel-scan-throughput`'s stored sitting; the id, commands, shapes and printed or recorded keys still wait for a sitting | | [2026-12-18](history/2026-12-18.md), "`M404`'s rendered words reviewed", "55.6's instrument landed"; [2026-12-20](history/2026-12-20.md), "55.9's instrument landed"; [2026-12-24](history/2026-12-24.md), "`M406` landed: a figure's rendered words" |
| M409 | 2026-12-24 | A plain file holding a `pg_dump` invocation without `\connect` beside another, found by I9's header pair, is refused by the mapping pass, naming `--create` and `pg_dumpall`; a fixture test of each shape; a `D<k>`; `KD253` rewritten to reading such a file, **(c) unowned**, promoted by a user with one; `KD6` widened to a cold query answering before the second invocation | | [2026-12-21](history/2026-12-21.md), "A file of invocations without `\connect`, admitted as `M409`"; [2026-12-24](history/2026-12-24.md), "`M409` landed: a file of dumps without `\connect` refused" |
| M410 | 2026-12-21 | Outside `pool.rs` a `BufferPool` is made only by `BufferPool::chunks` and `BufferPool::parcels`, which the census counts: `Default` replaced by a private constructor, which `pool.rs`'s own tests call | | [2026-12-21](history/2026-12-21.md), "56.1's census reviewed: `M410` admitted", "`M410` landed" |
| M411 | 2026-12-23 | `measure.py` records each figure as it finishes, so a sitting stopped past a figure renders what it finished under a lead naming how many of how many, for `--render` and `--separation`; the rest is a sitting of its own, no resume | | [2026-12-23](history/2026-12-23.md), "A sitting keeps nothing until it ends: `M411` admitted", "`M411` landed: a sitting keeps each figure as it finishes" |
| M412 | 2026-12-23 | A figure choosing a setting (`allocator`, `release-profile`, `purge-delay`, `purge-delay-resident`, `chunk-size`, `gzseek-backend`, `gzseek-spacing`, `xzseek-backend`) declares the setting's paths, its apparatus and the workload figures timing its shipped leg (`declaration.Setting`), which declare every other path it does; `--stale` prints what a gate takes, such a figure only where its setting moves; the apparatus's "A gate holds every cell to the change" rewritten to it | | [2026-12-23](history/2026-12-23.md), "A gate's figures: `M412` admitted", "`M412` landed: a gate takes a setting where it moves" |
| M413 | 2026-12-24 | A setting names the parts of a file holding it — a constant in a `.rs`, a table in a manifest, a package in `Cargo.lock` — each moved where its value at the range's base differs from the tree's rather than wherever its file changed (`stale.gated`, `setting_parts.moved`); `chunk-size`'s the default, `POOL_MAX_BYTES` and `PLAIN_PARTITION_CHUNKS`, each other setting narrowed to its parts, `test_register.SettingFigures` holding each part to its file; the apparatus's "A gate holds every cell to the change" rewritten to it | | [2026-12-23](history/2026-12-23.md), "`M412`'s settings reviewed: `M413` admitted"; [2026-12-24](history/2026-12-24.md), "`M413` landed: a setting names its parts" |
| M414 | 2026-12-24 | A two-build sitting publishes its tree's arm for a figure standing in no borrow edge: a baseline alone no longer marks a run unpublishable, `--aligned` and `--alone` still do, and a figure sharing a reading is still refused short of a sweep (`Config.unpublishable_reason`, `borrowing.publication_refusals`); a table's apparatus line reads the tree's runs alone, and it and the marker name the baseline (`machine_state.beside_build`); the apparatus's "A comparison gating a change between two builds" rewritten to it | | [2026-12-23](history/2026-12-23.md), "The archive arc's sittings: P57 after P53, a wrap sitting part of the gate"; [2026-12-24](history/2026-12-24.md), "`M414` landed: a two-build sitting publishes its tree's arm" |
| M415 | 2026-12-24 | A named dependency's resolution lies in its setting: `allocator` names the root manifest's `workspace.dependencies.mimalloc` and the lock's `mimalloc`, `libmimalloc-sys`, `tikv-jemallocator` and `tikv-jemalloc-sys`, declaring both files, both `purge-delay` figures the root key, declaring the root manifest; `gzseek-backend`'s `dependencies.libc` dropped from its setting; `test_register.SettingFigures` holds an inherited `dependencies.<n>` part to the root's `workspace.dependencies.<n>` in the same setting and an inexact one to the lock's `<n>`, and a named `const`'s initializer to literals and operators with no non-doc attribute; `setting_parts.value` ends a `const` at its first `;` at bracket depth zero; `Setting`'s doc states the rule | | [2026-12-24](history/2026-12-24.md), "`M413`'s calls reviewed: `M415` admitted", "`M415` landed: a setting names its dependencies' resolution" |
