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

**M1–M396 are spent**, and nothing at or below `M396` is reused; those the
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
| M393 | 2026-12-14 | `row_density.py select` reads a table's `columns` from its declaration and `density` a block's database off its span, as `pgdt` writes them | | [2026-12-14](history/2026-12-14.md), "M393: `row_density.py` reads what `pgdt` writes" |
| M394 | 2026-12-14 | A changed source's refusal says nothing more was saved, an earlier save of the run standing, and `check.py` says no run of these checks, the tree perhaps having one of another list | | [2026-12-14](history/2026-12-14.md), "M394: two messages say what is so" |
| M395 | 2026-12-14 | A `CREATE DATABASE`'s `ENCODING` is read and judges text on `C`: exact under `UTF8`, `SQL_ASCII` and, but for `jsonb`, `LATIN1`, else a `DatabaseEncoding` divergence of order (D301 amended; `KD238` narrowed to a dump stating none, stance (a); `CACHE_FORMAT_VERSION` bumped) | | [2026-12-14](history/2026-12-14.md), "M395: a database's encoding judges text on `C`" |
| M396 | 2026-12-14 | A collation the dump names outside `pg_catalog` and does not define is an `UndefinedCollation` divergence, announced under `=` too (`KD239` struck; `CACHE_FORMAT_VERSION` bumped) | | [2026-12-14](history/2026-12-14.md), "M396: a collation the dump does not define is warned of under `=`" |
| M397 | 2026-12-16 | A directory's file `NotWhole::Short` refuses is said to be cut short, ending before its rows do or inside the compressed stream holding them, so its message is true of a file whose stream alone is cut | | [2026-12-16](history/2026-12-16.md), "M397: a file cut short is said to be cut either way" |
| M398 | 2026-12-15 | A gzip, lz4 or zstd first pass whose read begun behind its frontier meets the file's end completes its index | | [2026-12-15](history/2026-12-15.md), "M398: a read from behind the frontier completes the index" |
