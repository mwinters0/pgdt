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

**M1–M380 are spent**, and nothing at or below `M380` is reused; those the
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
| M361 | 2026-12-11 | `contained.py` keeps a top-level link such as `/bin`, `/sbin` or `/lib` unmounted, as it keeps `/usr`: a command naming `/bin/perf` mounts `/bin`'s target, the host's `/usr/bin`, over the image's | | [2026-12-11](history/2026-12-11.md), "M361: a top-level link is never mounted" |
| M364 | 2026-12-11 | A cache checksums its encoded `CacheFile`, checked as a load decodes it, and follows each window with its CRC-32, checked as the section is read; either failing refuses the cache as damaged, an open resuming on a damaged window replacing it under `--overwrite-unusable-cache` (D20, D114 rewritten; `KD229` rewritten; `CACHE_FORMAT_VERSION` bumped) | | [2026-12-11](history/2026-12-11.md), "M364: a cache checks its own bytes" |
| M365 | 2026-12-11 | A give-up re-admitted at once drops its chunk before restoring the line, one pooled read per reader as D5 relies on; `KD231` struck, D5's exception dropped | | [2026-12-11](history/2026-12-11.md), "M365: a give-up drops its chunk" |
| M366 | 2026-12-11 | `pgdt-zstd-seek`'s resume test reads a frame written under `ZSTD_c_targetCBlockSize` (`zstd-safe`'s `TargetCBlockSize`), resumed at a checkpoint after a repeated RLE table, D283's Evidence | | [2026-12-11](history/2026-12-11.md), "M366: libzstd's sub-blocks resume after a repeated RLE table" |
| M367 | 2026-12-11 | `pgdt parse` says when its arrangement runs below one reader's charge, in a query's `AllocationBelowFloor` sentence with the budget's origin beside it, where the mapping path was silent | | [2026-12-11](history/2026-12-11.md), "M367: a parse below one reader says so" |
| M368 | 2026-12-11 | A zstd unit decode refuses a frame declaring a window wider than its index's `largest_window()`, the window it is charged, as a contradiction of the index, where it decoded past its charge | | [2026-12-11](history/2026-12-11.md), "M368: a unit decode held to its index's largest window" |
| M369 | 2026-12-11 | A local seekable zstd file's open refuses every frame-header error a head shows (`Error::Header` beside `Error::Dictionary`), as its pass would, where today all but a dictionary leave a pass; a table set aside is warned of with its checksums not applied (D291 rewritten) | | [2026-12-11](history/2026-12-11.md), "M369: a seekable file's open refuses what its pass would" |
| M381 | 2026-12-11 | The `xz-seek` binary exits 1 on every error `clap` prints and 0 on help and version (XZ21), and refuses a flag the combination leaves doing nothing, a typed flag told from a defaulted one by `value_source` (D259); `KD216`, `KD217` struck | | [2026-12-11](history/2026-12-11.md), "M381: `xz-seek` exits as `xz` does and refuses a flag left unread" |
| M382 | 2026-12-11 | `render_field` fails as `FieldRender` on a ragged nested `List`, a NULL multirange member and a NULL sub-list, where it panics or renders `{}`; `KD181` struck | | [2026-12-11](history/2026-12-11.md), "M382: `render_field` refuses what no array holds" |
| M383 | 2026-12-11 | `MapRun` names the pass an interrupt stopped, and `pgdt parse` stopped as its map reached the file's end says so, not "after checking 0 block(s)"; `KD200` struck | | [2026-12-11](history/2026-12-11.md), "M383: a parse names the pass its interrupt stopped" |
| M384 | 2026-12-11 | A remote probe pins the reads behind leading skippable frames to its own `meta` and keeps it only once they succeed, so a retried probe answers its own validators; `KD228` struck | | [2026-12-11](history/2026-12-11.md), "M384: a retried probe pins to its own validators" |
| M385 | 2026-12-12 | The map builder asks whether a line is a TOC entry's header before trimming it, so an entry with an empty owner clears a pending partition-root marker; `KD190` struck (`CACHE_FORMAT_VERSION` bumped) | | [2026-12-12](history/2026-12-12.md), "M385: an empty owner clears a partition-root marker" |
| M386 | 2026-12-12 | The `xz-seek` binary names the sidecar beside a read error about the file when the seek table came from one; `KD222` struck | | [2026-12-12](history/2026-12-12.md), "M386: a read names the sidecar it trusted" |
| M387 | 2026-12-12 | The walk's size bound and the block decode's loan check are functions every profile's tests call, the release-only test gone; `KD218` struck | | [2026-12-12](history/2026-12-12.md), "M387: every profile tests what a release refuses" |
| M388 | 2026-12-12 | The walk refuses an index whose record count its bytes cannot hold, and reserves its records and blocks exactly; `KD219` rewritten to the records still held beside the table | | [2026-12-12](history/2026-12-12.md), "M388: an index's count is checked before it is reserved" |
| M389 | 2026-12-12 | A window found damaged partway through a read is refused as `Error::CacheWindowDamaged`, naming removing the cache or naming another and never `--overwrite-unusable-cache`, which a re-run's open does not apply (D20 rewritten) | | [2026-12-12](history/2026-12-12.md), "M389: a window damaged mid-run names the ways out that work" |
| M390 | 2026-12-12 | A seekable file's frame heads run `HEADER_MAX` bytes whatever the next entry, `Descriptor::read` refusing a header the pass would before the entry is held to the header's length (D291 rewritten) | | [2026-12-12](history/2026-12-12.md), "M390: a frame header is read whole before its entry is held to it" |
| M391 | 2026-12-12 | `mise run check` answers a tree that has passed from its run and waits for a run of it in progress, where it ran again without `--verify`; `--verify` gone, `--rerun` runs whatever is recorded | | [2026-12-12](history/2026-12-12.md), "M391: no tree is checked twice" |
| M392 | 2026-12-12 | `pgdt info --json` leaves out each block's statistics, each run's checkpoints and the compression index, their keys absent, and `--json --detail`, refused before, is the whole cache file (D67 rewritten) | | [2026-12-12](history/2026-12-12.md), "M392: `info --json` is short without `--detail`" |
