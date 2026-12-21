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

**M1–M399 are spent**, and nothing at or below `M399` is reused; those the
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
| M399 | 2026-12-16 | A remote origin is recorded and compared as its URL without query, fragment or userinfo, and every message, log line and transport error shows it so, `?…` marking a query left out; requests keep the whole URL (D87 amended; `KD245` struck; `CACHE_FORMAT_VERSION` stands) | | [2026-12-16](history/2026-12-16.md), "`KD245` grilled: an origin without its query" |
| M400 | 2026-12-16 | `zstd-resident`'s resumed pass resumes at checkpoint 2 or later, its untimed builder stopped twice, and one resumed earlier is refused, so its scan again crosses a unit end behind the frontier and its count floor of one stands | | [2026-12-16](history/2026-12-16.md), "54.4's readings reviewed: the price accepted, `zstd-resident`'s leg repaired" |
| M401 | 2026-12-16 | `measure.py --separation` prints each cell's median paired change and how many of its pairs are slower, and marks one slower past small; what separates, and the exit, stand | | [2026-12-16](history/2026-12-16.md), "54.4's readings reviewed: the price accepted, `zstd-resident`'s leg repaired" |
| M402 | 2026-12-17 | A cache's two files that do not match are refused naming which is missing or another's and only the file to remove, a finished cache beside another's `.head` losing that alone; a `.head` pgdt did not write is refused as no pgdt file and never replaced, `--overwrite-unusable-cache` given or not | | [2026-12-17](history/2026-12-17.md), "54.6's unmatched pair reviewed" |
| M403 | 2026-12-18 | The read vocabulary, renamed alone: a block as P55 and 55.1 meant it becomes a parcel (the block cache, its charge and path, `info`'s line and `--json` field, the manual, P55's spec and the live record), each leaf crate's `Stop` a `ParcelStart`, a codec's own block named by its format where several codecs' meet, and unit, parcel, checkpoint and parcel start defined in `concepts.md`'s "The byte sources" | | [2026-12-18](history/2026-12-18.md), "55.1's stop reviewed: every parcel its own start, the vocabulary named" |
| M404 | 2026-12-18 | The harness says "parcel" for the parcel path and the parcel cache's pool, and "pallet" for a pallet: at once wherever no stored sitting looks the name up (its comments and identifiers, `measurements.md`'s hand prose), and at a figure's next sitting wherever one does — its reading keys, commands, an instrument's shapes and printed keys, rendered labels and id (`reserve`, `parallel-peak-rss`, `parallel-scan-throughput`, `gzip-resident`, `zstd-resident`, `gzseek-backend`, `gzseek-spacing`, `cache-written`), a marker at each such site until then | | [2026-12-18](history/2026-12-18.md), "`M403`'s stopping point reviewed", "`M404`'s list reviewed", "`M404` landed: the harness's parcel and pallet" |
| M405 | 2026-12-18 | The read vocabulary's "unit" becomes "pallet", alone, everywhere it means one (the code, `info`'s line and `--json`, diagnostics and plan notes, the manual, `concepts.md`'s "The byte sources", P55's spec and the live record), `compression.max_block_uncompressed` and the diagnostic's and plan note's `block_count` and `max_block_uncompressed` taking the pallet's names; the `.xz` seek table's blocks and the other senses of "unit" stay | | [2026-12-18](history/2026-12-18.md), "`M405` landed: the pallet" |
| M406 | | A figure's rendered labels and prose say "parcel" and "pallet" at once, their `M404:` markers gone, folded into `measurements.md` by `--render` of `parallel-scan-throughput`'s stored sitting; the id, commands, shapes and printed or recorded keys still wait for a sitting | | [2026-12-18](history/2026-12-18.md), "`M404`'s rendered words reviewed", "55.6's instrument landed"; [2026-12-20](history/2026-12-20.md), "55.9's instrument landed" |
| M407 | 2026-12-18 | The local piecewise arm leaves a pallet at the parcel it is in, completing it only from its last, one `LivePallet::leave` both arms call; D323 rewritten to both arms | | [2026-12-18](history/2026-12-18.md), "55.5.1's pallet leaving reviewed", "`M407` landed: one way to leave a pallet" |
| M408 | 2026-12-20 | Every sitting, a published figure's and a two-build one's alike, makes a fresh tmpfs copy of each timed binary before each timed run, outside the timer, and removes it after, in place of one copy a sitting (`Session.stage_binary`), and refuses a binary rewritten under it; figures already taken stand until their next sitting | | [2026-12-20](history/2026-12-20.md), "A copy of a binary for every timed run, admitted as `M408`" |
| M409 | | A plain file holding a `pg_dump` invocation without `\connect` beside another, found by I9's header pair, is refused by the mapping pass, naming `--create` and `pg_dumpall`; a fixture test of each shape; a `D<k>`; `KD253` rewritten to reading such a file, **(c) unowned**, promoted by a user with one; `KD6` widened to a cold query answering before the second invocation | | [2026-12-21](history/2026-12-21.md), "A file of invocations without `\connect`, admitted as `M409`" |
