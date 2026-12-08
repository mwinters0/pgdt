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

**M1–M345 are spent**, and nothing at or below `M345` is reused; those the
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
| M346 | 2026-12-03 | `unsafe_free.py` keys a crate by name, version and source (`Crate.id`, `parse_tree`), so two packages sharing a name and version from different sources are each read | | [2026-12-03](history/2026-12-03.md), "M346: `unsafe_free.py` keys a crate by its source too" |
| M347 | 2026-12-04 | A sitting restores the CPU governor when stopped by SIGTERM or SIGHUP: `emit` holds `ExitOnSignals`, raising `SystemExit` for the sitting, so `pkill -g` unwinds through `GovernorPin`'s `atexit` hook, and `emit.py`'s comment and `GovernorPin`'s docstring say which exits each path covers | | [2026-12-04](history/2026-12-04.md), "M347: a stop by SIGTERM or SIGHUP restores the governor" |
| M348 | 2026-12-04 | `preflight.memory_preflight` holds each leg's own container to `contained.MAX_FRACTION`, beside the register's and each figure's, off `Figure.leg_memory`, which `Session.time_run` refuses a leg's `RunSpec.memory` outside of | | [2026-12-04](history/2026-12-04.md), "M348: a leg's own container is held before the first reading" |
| M349 | 2026-12-04 | `measure.py --render` builds and asks no leg binary: the runners in `allocator.py`, `release_profile.py`, `blocks.py`'s `rss-attribution`, `xz_decode.py` and `micro.py`'s resumable reader build through `build_before_sweep` and read what they print off the sitting (`Session.recorded`) or are refused, as `ReplaySession` refuses staging, and `replay.py`'s docstring says so | | [2026-12-04](history/2026-12-04.md), "M349: a render builds and asks no leg binary" |
| M350 | 2026-12-04 | `reserve.py`'s mechanism table says, never prints, a delta from or against a leg any rep of which was killed, as the fit excludes such a leg | | [2026-12-04](history/2026-12-04.md), "M350: a partly killed mechanism leg's delta is said, not printed" |
| M351 | 2026-12-04 | `release.py build` checks what Cargo says it built (`Build.executables`), not a path named after the package (`Build.binary`, now the host's lookup alone), so `--package pgdt-xz-seek-cli` checks `xz-seek`, a package with several binaries and no `--bin` checks each, and one that built none is refused | | [2026-12-04](history/2026-12-04.md), "M351: a build checks what Cargo built" |
| M352 | 2026-12-04 | Every sitting records each CPU's `scaling_governor` and, where present, `energy_performance_preference` in `raw.json`'s `cpufreq_policy`, pinned or not, read once after any pin (`machine_state.cpufreq_policy`) | | [2026-12-04](history/2026-12-04.md), "M352: every sitting records the cpufreq state it ran in" |
| M353 | 2026-12-03 | The routine pins move to 14.25, 15.20, 16.16, 17.12 and 18.7 (13 is EOL at 13.23), the fixtures, oracles and emitter register regenerated; `refused.rs` lists `shuffle`'s refused rows at every major, the cache digest is re-pinned alone, and the fixture-backed "Verified against" lines name the new pins | | [2026-12-03](history/2026-12-03.md), "M353: the routine pins move to the 2026-11 minors" |
| M354 | 2026-12-07 | `climb.rs` records each window's `bytes` and `nanos`, printed by every failure, and its `Delayed` source gives the local file's blocking read with the delay taken in it on the reader's kept thread, and answers its async read with that read on a blocking thread; no retry and no wider stated gain | | [2026-12-07](history/2026-12-07.md), "M354: the climb test takes its delays on the reader's thread" |
| M355 | 2026-12-05 | `ledger.rs`'s `a_parse_parking_its_readers_maps_what_one_reader_does` holds no one case to a reader parking, which is the scheduler's: it asserts a park somewhere in the sweep, and each case's map and that none is left parked | | [2026-12-05](history/2026-12-05.md), "M355: parking is asserted over the sweep" |
| M356 | 2026-12-07 | `backfill-reread`'s builder runs with its status output at `WARN` (`shapes.BACKFILL_BUILDER_ENV`), so a leg records the timed strict parse's own arrangement, which prints no `scan started`, and none rather than the builder's | | [2026-12-07](history/2026-12-07.md), "M356: a back-fill leg records its timed run's arrangement alone" |
| M357 | 2026-12-07 | The tree's width-4 dip over `insert_held` attributed: a whole parse stating `--jobs 4` and `--jobs 8` on both builds against `--jobs 2`, a steady width-4 reading against the widening's, then a profile naming the wait — D157's room or D173's serial join | | [2026-12-07](history/2026-12-07.md), "M357: the tree's held-unit join contends for the ledger's lock at width" |
| M358 | 2026-12-08 | `Climb::window` sets aside the first window read at each width, a step's as a block's opening one, so a step is judged on the steady windows after it, what `PROBE_MARGIN` was read off (D202); `threading.md`'s placement profile says the fix's build shortens the slow stretch to that window; `tests/climb.rs`'s blocks hold the window each step adds | | [2026-12-08](history/2026-12-08.md), "M358: the climb sets each step's first window aside" |
| M359 | 2026-12-08 | The placement apparatus's three repairs: `GovernorPin` reads every `scaling_governor` back after its write, a pin any CPU does not take or a write failing restoring every CPU from `previous`, and `restore` reads itself back alike, loud where a CPU did not take it (`machine_state.py`; a `;`-joined `sh -c` reports only its last write); `control_arms` returns `ControlArms`, a pair whose arms are one set dropped and its sentence printed in reading 2's step (`recipes/placement.py`); the joiner skips tracing's span context before the message (`placement.py`, `SPAN_CONTEXT`), a test pinning a span-prefixed event | | [2026-12-08](history/2026-12-08.md), "M359: the placement apparatus's three repairs" |
| M360 | 2026-12-08 | Every untimed builder ahead of a timed run is written by `shapes.builder`, ending in a marker on stderr (`BUILDER_END`), and `timing.py` takes every reading but the OOM oracle's off the stderr after the last marker (`parsing.timed_stderr`), nothing where a builder never finished, on the success and OOM-kill paths, so no leg records its builder's `scan started` or any other line as its own; `BACKFILL_BUILDER_ENV` retired with its tests and the recipes' tests' prefix skip, `long_line_leg_problems`' docstring rewritten | | [2026-12-08](history/2026-12-08.md), "M360: a leg's readings start after its builder's marker" |
