# Out-of-band work

The ledger of work that belongs to no phase. It sits beside
[`roadmap.md`](roadmap.md)'s phase index rather than inside it because it grows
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

**M1–M330 are spent**, and nothing at or below `M330` is reused; those the
table below carries are outstanding, and the rest are struck. That is a
high-water mark rather than a claim that every one of them landed: some were
absorbed into a neighbour, folded into a phase slice or withdrawn, and their
numbers are spent all the same. What each struck item decided is filed by kind —
[`decisions.md`](decisions.md) for a mechanism, or the code's own comment where
the call is local to one item,
[`measurements.md`](measurements.md) for an apparatus change,
[`postgres-invariants.md`](postgres-invariants.md) and
[`runtime-invariants.md`](runtime-invariants.md) for an external fact,
[`../status/deficiencies.md`](../status/deficiencies.md) for a limit left open,
[`../manual/`](../manual/) for a flag,
[`decisions.md`](decisions.md), [`../process.md`](../process.md) and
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
| M320 | 2026-12-02 | An insufficient-memory refusal reads as one, in human units (KiB/MiB/GiB): a run's term worded apart from a line's, naming its `INSERT` statements and table, every one ending in the least allowance the same carve admits it at, rounded up, naming `--memory` or the container's limit as its source; `--memory` takes suffixes through one parser shared with `SET pgdump.memory` | | [2026-11-26](../status/history/2026-11-26.md), "Decisions reviewed: an `INSERT` dump's insufficient-memory refusal"; [2026-12-02](../status/history/2026-12-02.md), "M320: an insufficient-memory refusal reads as one" |
| M322 | 2026-12-02 | `reserve`'s renderer reads its serial baseline's budget off that run's own report (`resolved`) and refuses the figure unless it is `LIBRARY_DEFAULT_BUDGET`, subtracting the reported budget rather than assuming it; a test holds a baseline reporting another budget to the refusal | | [2026-11-26](../status/history/2026-11-26.md), "Decisions reviewed: `reserve`'s baseline and `statistics-gathering`'s `control` leg"; [2026-12-02](../status/history/2026-12-02.md), "M322: `reserve`'s baseline budget read back" |
| M323 | 2026-12-02 | `statistics-gathering`'s `control` metadata leg is borrowed from `peak-rss`'s `control` `parse-rss` run (`Shared`, its resident set republished), the renderer reading that row's wall and resident set from it; the figure stands in `peak-rss`'s closure, and its register comment and `shapes.STATISTICS_FAMILY`'s say so | | [2026-11-26](../status/history/2026-11-26.md), "Decisions reviewed: `reserve`'s baseline and `statistics-gathering`'s `control` leg"; [2026-12-02](../status/history/2026-12-02.md), "M323: `statistics-gathering`'s `control` metadata leg borrowed" |
| M326 | 2026-12-02 | `measure.py --slot-recipe` writes a sitting's reports and their stderr into a directory of its own under `runs/`, named for the commit it reads, rather than flat into `runs/`; its tests hold every path the printed sequence names to that directory | | [2026-11-28](../status/history/2026-11-28.md), "Decisions reviewed: the plain chunk pool seats its readers"; [2026-12-02](../status/history/2026-12-02.md), "M326: `--slot-recipe`'s sitting directory" |
| M329 | 2026-12-02 | `crates/pgdt-mapping/tests/run_split.rs` shows a split by counting the run windows the interior split dispatched, off `pgdt::probe`'s `debug` events (`shape = "run"`, `pieces` of two or more), the serial map held to none and the split maps to some, in place of backward reads, which `attach_text` and a back-fill make serially too; and `scan/chunked/piece/tests.rs` holds a run piece's entry to D164 under `with_line_bound(64)` and 64-byte reads, a statement's head straddling the bound after a statement that kept its layout refused as the serial read refuses it and drawn for no further than the bound, and a run piece exiting at a cut line inside a head whose quoted name holds a newline, refused one byte under by the piece exiting or the one entering, a failure fixed in the item |  | [2026-11-30](../status/history/2026-11-30.md), "Decisions reviewed: the 2026-11-29 repoint findings"; [2026-12-02](../status/history/2026-12-02.md), "M329: a run's split counted, and its piece's entry held to the bound" |
| M331 | 2026-12-02 | `emitter_register.py` reads a reader's file whole but each `#[cfg(test)]` item, the attribute to its item's end, wherever it sits, in place of cutting at the first; a test holds a keyword past a test-only field to the register; the "after every reader's keyword" comments in `scan.rs` and `scan/run.rs` go | | [2026-12-02](../status/history/2026-12-02.md), "Decisions reviewed: the P8 wrap's repoint findings"; [2026-12-02](../status/history/2026-12-02.md), "M331: a reader's test items dropped wherever they sit" |
| M332 | 2026-12-02 | `pgdt-mapping`'s `interior/tests.rs` reads a scheduled region at eight jobs over a source announcing fewer to its pool, its readers waiting on a slot under `MayWait`, held to the serial scanner's answer; `pool/tests.rs`'s doc cites it | | [2026-12-02](../status/history/2026-12-02.md), "Decisions reviewed: the P8 wrap's repoint findings"; [2026-12-02](../status/history/2026-12-02.md), "M332: a scheduled region's readers wait on a short pool" |
| M333 | 2026-12-02 | `Holder::draw` takes its charge as a `NonZeroU64`, so no line holds an empty entry `draw_statistics` reads as the earliest; its callers pass what `absorbing_charge` and `replay.rs` already filter | | [2026-12-02](../status/history/2026-12-02.md), "Decisions reviewed: the P8 wrap's repoint findings"; [2026-12-02](../status/history/2026-12-02.md), "M333: a ledger charge is never zero" |
| M334 | 2026-12-02 | `pgdt sql`'s `--memory-limit` and `--disk-limit`, `pgdt --chunk-size` and `SET pgdump.chunk_size` take a byte amount through `pgdt_core::parse_bytes`: the copy's `parse_size_string` and `ByteUnit` go, its `extract_memory_pool_size` and `extract_disk_limit` calling ours behind `pgdump:` markers; a chunk size still refuses zero, and `amount.rs`'s doc names every caller | | [2026-12-02](../status/history/2026-12-02.md), "Decisions reviewed: `pgdt sql`'s byte amounts"; [2026-12-02](../status/history/2026-12-02.md), "M334: every byte amount read by one parser" |
| M335 | 2026-12-02 | The hand run on Datanommer at HEAD, under an 8g limit, over the cache the parse in `runs/m335-datanommer-parse-20261202/` leaves: one day's rows read from `datanommer2.public.messages` and from that day's chunk, each timed with its `StatisticsPruned` note, and the parent over a day no chunk holds; the parent's excess held to the pruned descendants' header reads, or its cause named | | [2026-12-02](../status/history/2026-12-02.md), "A parent's query reads every pruned descendant's header"; [2026-12-02](../status/history/2026-12-02.md), "M335: the parent's excess is its pruned descendants' header reads" |
| M336 | 2026-12-02 | A `COPY` block whose statistics, static or dynamic, keep none of its groups is replayed by no segment, as an `INSERT` run keeping none already is: `or_header_run` and the `INSERT`-only skips in `cut_blocks` and `ReplayPlan::segments` go, every doc naming the header's empty run (`prune.rs`, `plan.rs`, `partition.rs`, `summary.rs`) says so, and `TableStream::early_stops`' doc or its entries are made true of a block pruned whole; tests: a table over many descendant blocks read through a source counting its reads, its filter keeping one, held to no byte of the others and to the unpruned read's rows, the same pruned at run time by a dynamic filter, and an order declared across a block pruned whole between two in order; M335's hand run re-taken | | [2026-12-02](../status/history/2026-12-02.md), "A parent's query reads every pruned descendant's header"; [2026-12-02](../status/history/2026-12-02.md), "M336: a block pruned whole is read by no segment" |
| M337 | 2026-12-03 | `pgdt-xz-seek`'s walk a top-level module beside the table, its synchronous driver `walk` public and `SeekTable::from_source` gone; the footprint's four methods `plan.rs`'s functions over `&SeekTable`; `table` flat again | | [2026-12-03](../status/history/2026-12-03.md), "Decisions reviewed: `pgdt-xz-seek`'s module tree"; [2026-12-03](../status/history/2026-12-03.md), "M337: the walk beside the table, the footprint `plan`'s" |
