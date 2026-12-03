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

**M1–M337 are spent**, and nothing at or below `M337` is reused; those the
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
| M338 | 2026-12-03 | `xz-seek`'s three pure refusals unit-tested in `cli.rs` (`--index` with a range, `--index --seektable none`, `max` as `START`); `grammar.rs`'s module doc names its `max` and `--index` cases as wiring, not a differential | | [2026-12-03](../status/history/2026-12-03.md), "M338: `xz-seek`'s pure refusals unit-tested" |
| M339 | 2026-12-03 | The sweep names its check implementation beside its backends, on stderr before the first fixture and in the report's last line; D271's list says so | | [2026-12-03](../status/history/2026-12-03.md), "M339: the sweep names its check implementation" |
| M340 | 2026-12-03 | `unsafe_free.py` audits the crates under a `[build-dependencies]` header and looks for registry sources under the release image's `CARGO_HOME` before the host's; its docstrings and `StructuralTest`'s say so | | [2026-12-03](../status/history/2026-12-03.md), "M340: `unsafe_free.py` reads build-dependencies and the image's sources" |
| M341 | 2026-12-03 | `measure.py --render` restores the sitting's `memory` and `reps_override` from its `raw.json`, and each figure's container from its runs' `-m`, every renderer naming one printing it; then `_fmt_bytes` prints `MiB` and `KiB` for the mebibytes and kibibytes it computes, every figure it feeds but `per-block-quadratic` re-rendered with `measure.py --render`, the gzseek pair from copies sized by their own `delivered=`; `_fmt_budget`'s docstring drops its defence of `MB` | | [2026-12-03](../status/history/2026-12-03.md), "M341: figures label binary amounts binary" |
| M342 | 2026-12-03 | `xz-seek -M 0` resets the limit to its default and `-M max` lifts it, as `xz.1` says of `--memlimit`; the README, D259 and XZ27 say so | | [2026-12-03](../status/history/2026-12-03.md), "M342: `xz-seek -M` takes `xz`'s special values" |
| M343 | 2026-12-03 | `pgdt-xz-seek`'s `tests/footprint.rs`: `decoder_bytes_is_the_footprint_less_the_chunk` takes `alone()`, and `ALONE`'s doc drops the exception and says the lock serves libtest's threads, nextest isolating each test in a process | | [2026-12-03](../status/history/2026-12-03.md), "M343: the footprint identity test takes the lock" |
| M344 | 2026-12-03 | A sitting's `raw.json` records `count_saves`'s saves and final cache size and `preamble-prepass`'s first `COPY` header offset; `ReplaySession` serves them, and `replay.py`'s docstring leaves only `cargo bench` a step a render cannot replay | | [2026-12-03](../status/history/2026-12-03.md), "Decisions reviewed: `M341` as admitted" |
| M345 | 2026-12-03 | A sitting's `raw.json` records each figure's input profile (`Session.profile`, `rows` and `columns`), `ReplaySession` serving it and refusing a sitting without one; `Stager.profile` drops `bytes` and `row_bytes`; `reserve` drops its own instrument build; a render's stand-in inputs can be sized and not opened and its `Stager` refuses every call, `replay.py`'s docstring naming `cargo bench` its one live step | | [2026-12-03](../status/history/2026-12-03.md), "M345: a sitting records each per-row figure's profile" |
| M346 |  | `unsafe_free.py` keys a crate by name, version and source (`Crate.id`, `parse_tree`), so two packages sharing a name and version from different sources are each read | | [2026-12-03](../status/history/2026-12-03.md), "Repoint findings admitted" |
| M347 |  | `emit.py` restores the CPU governor however a sitting ends, an exception past the per-figure `try` included | | [2026-12-03](../status/history/2026-12-03.md), "Repoint findings admitted" |
| M348 |  | `preflight.memory_preflight` holds each leg's own `RunSpec.memory` to `contained.MAX_FRACTION`, beside the register's and each figure's container | | [2026-12-03](../status/history/2026-12-03.md), "Repoint findings admitted" |
| M349 |  | `measure.py --render` builds and runs no binary: the runners in `allocator.py`, `release_profile.py`, `blocks.py`'s `rss-attribution`, `xz_decode.py` and `micro.py`'s resumable reader read what they print off the sitting or are refused, as `ReplaySession` refuses staging, and `replay.py`'s docstring says so | | [2026-12-03](../status/history/2026-12-03.md), "Repoint findings admitted" |
| M350 |  | `reserve.py`'s mechanism table says, never prints, a delta from or against a leg any rep of which was killed, as the fit excludes such a leg | | [2026-12-03](../status/history/2026-12-03.md), "Repoint findings admitted" |
