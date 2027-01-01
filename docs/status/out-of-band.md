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

**M1–M481 are spent**, and nothing at or below `M481` is reused; those the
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
| M404 | 2026-12-18 | The harness says "parcel" for the parcel path and the parcel cache's pool, and "pallet" for a pallet, but where a stored sitting looks the name up: `gzseek-backend`'s and `gzseek-spacing`'s `units` shape, stage and printed key, each at a `M404:` marker and renamed for that figure's next sitting | | [2026-12-18](history/2026-12-18.md), "`M403`'s stopping point reviewed", "`M404`'s list reviewed", "`M404` landed: the harness's parcel and pallet" |
| M426 | | The Rust pin moves off 1.98.0, whose compiler can write a null function pointer into a trait object's vtable, to the stable release of the day (`upgrade-deps`); **not before P53's sitting is over**, and due before the next release | | [2026-12-24](history/2026-12-24.md), "P59 sketched, `M426` admitted"; what 1.100.1 changes, [2026-12-27](history/2026-12-27.md), "`M463` landed: a user's own RPM of a release" |
| M441 | | `release/`'s two Dockerfiles name their bases in full, `docker.io/library/debian:…`, and the scripts reading them hold them to it; written, `80c71f60` on branch `he-p53-images`, which is deleted once it lands; **not before P53's sitting is over** | | [2026-12-25](history/2026-12-25.md), "No cargo on the host, and root by named actions: `M435` to `M440`" |
| M453 | | `pgdt query` writes its rows a batch at a time, each line on stderr and each error after the rows before it (`KD256`); **not before P53's sitting is over** | | [2026-12-26](history/2026-12-26.md), "The hygiene pass before P51: `M447` to `M454` admitted" |
| M454 | | A float halfway between its two shortest spellings is rendered as the server rounds it, to even, and one whose shortest spelling is halfway between two floats as the server spells it, in the codec and in `generate_perf_data.float_text` together (`KD255`, `KD277`); **not before P53's sitting is over** | | [2026-12-26](history/2026-12-26.md), "The hygiene pass before P51: `M447` to `M454` admitted" |
| M475 | 2027-01-01 | `every_fixture_s_blocks_read_from_a_listing_are_the_pass_s`, which ended every whole suite, is ranked by a `priority` in `.config/nextest.toml` into the threads the leading pools leave ("D293") | | [2026-12-30](history/2026-12-30.md), "Decisions reviewed: the repoint's findings"; what it saves, [2027-01-01](history/2027-01-01.md), "`M475` landed: the suite's last test starts early" |
| M476 | | `release/Dockerfile`'s three comments and `mise.toml`'s say what is: a figure's legs run in the image's base, the layer named last is second to last, `trixie` itself states no `Valid-Until`, and a check's records are under `runs/<machine>/check/`; with the next change that moves the image, an edit to either moving its key | | [2026-12-30](history/2026-12-30.md), "Decisions reviewed: the repoint's findings" |
| M477 | 2027-01-01 | `long-line-resident` and `purge-delay-resident` declare `pgdt-core`'s `instrument/factor.rs`, whose planned factor sizes their legs, the paths the two share in one tuple (`scripts/measurement/figures/register.py`), and `declaration.UNTIMED` gives it up, its other instruments' reason saying no figure reads their report | | [2026-12-30](history/2026-12-30.md), "The instrument's files and tests reviewed: `M477` and `M478` admitted"; [2027-01-01](history/2027-01-01.md), "`M477` landed: two figures declare the factor's instrument" |
| M478 | 2027-01-01 | `mise run check`'s `tested` check runs every unit test only the `introspect` build compiles, found by listing that build and the default one ("D349"), and three the suite runs too for their half under it, its memory limit at 9g off a cold build | | [2026-12-30](history/2026-12-30.md), "The instrument's files and tests reviewed: `M477` and `M478` admitted"; [2027-01-01](history/2027-01-01.md), "`M478` landed: the instrument's own unit tests are run" |
| M479 | 2027-01-01 | The `.xz` warning (`DiagnosticKind::NonSeekableCompressedSource`) names its one block's size, `largest_pallet`, as each other container's names its largest pallet's, with the test of its text and the manual's copy of it | | [2026-12-31](history/2026-12-31.md), "What `scan arrangement` says for a whole run, reviewed: 51.10.6 and `M479` admitted"; [2027-01-01](history/2027-01-01.md), "`M479` landed: the `.xz` warning names its block's size" |
| M480 | 2027-01-01 | The census hands the gatherer each field's tier with the field's last bytes (`RowObserver::fold`), the gatherer's own test and `LONG_CONTAINER` gone and a long container read as a long text's runs are ("D142", "D169") | | [2027-01-01](history/2027-01-01.md), "Decisions reviewed: a container's tier is tested once", "`M480` landed: a container's tier is tested once" |
| M481 | 2027-01-01 | The walk of an escaped field (`FieldText`) copies a token's stretches of plain bytes as they stand and unescapes only at each backslash, a gain by the reading taken ("D153") | | [2027-01-01](history/2027-01-01.md), "Decisions reviewed: a container's tier is tested once", "`M481` landed: an escaped token's stretches are copied whole" |
