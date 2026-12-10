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

**M1–M367 are spent**, and nothing at or below `M367` is reused; those the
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
| M361 | | `contained.py` keeps a top-level link such as `/bin`, `/sbin` or `/lib` unmounted, as it keeps `/usr`: a command naming `/bin/perf` mounts `/bin`'s target, the host's `/usr/bin`, over the image's | | [2026-12-08](history/2026-12-08.md), "Keystone: P47 struck" |
| M362 | 2026-12-08 | `climb.rs`'s `a_dump_mixing_the_shapes_enters_each_block_at_its_own_shapes_width` reads the climb off injected time, not the wall clock, so it passes under the whole suite's load | | [2026-12-08](history/2026-12-08.md), "M362: the climb's tests read stated time" |
| M363 | 2026-12-08 | A complete lz4 index states the file's largest frame descriptor, recorded by the first pass at every header and persisted; a unit decode is charged that descriptor's `decoder_bytes`, the first pass keeping the bound (D285 rewritten) | | [2026-12-08](history/2026-12-08.md), "M363: an lz4 unit decode charged its file's largest frame" |
| M364 | | A cache checksums its encoded `CacheFile`, checked as a load decodes it, and records each window's CRC-32 beside its length, checked as the section is read; either failing refuses the cache as damaged (D20, D114 rewritten; `CACHE_FORMAT_VERSION` bumped) | | [2026-12-08](history/2026-12-08.md), "Decisions reviewed: the repoint at `42f3cf71`'s findings" |
| M365 | | A give-up re-admitted at once drops its chunk before restoring the line, one pooled read per reader as D5 relies on; `KD231` struck, D5's exception dropped | | [2026-12-08](history/2026-12-08.md), "Decisions reviewed: the repoint at `42f3cf71`'s findings" |
| M366 | | `pgdt-zstd-seek`'s resume test reads a frame written under `ZSTD_c_targetCBlockSize` (`zstd-safe`'s `TargetCBlockSize`), resumed at a checkpoint after a repeated RLE table, D283's Evidence | | [2026-12-08](history/2026-12-08.md), "Repoint at `42f3cf71`" |
| M367 | | `pgdt parse` says when its arrangement runs below one reader's charge, as a query's `AllocationBelowFloor` note does, where today the mapping path is silent | | [2026-12-09](history/2026-12-09.md), "Decisions reviewed: 18.5.3, a decoder's charge below the floor" |
| M368 | | A zstd unit decode refuses a frame declaring a window wider than its index's `largest_window()`, the window it is charged, as a contradiction of the index, where today it decodes past its charge | | [2026-12-09](history/2026-12-09.md), "Decisions reviewed: 18.6, a seekable file's heads read at open" |
| M369 | | A local seekable zstd file's open refuses every frame-header error a head shows (`Error::Header` beside `Error::Dictionary`), as its pass would, where today all but a dictionary leave a pass; a table set aside is warned of with its checksums not applied (D291 rewritten) | | [2026-12-09](history/2026-12-09.md), "Decisions reviewed: 18.6.1, a seek table that does not hold" |
| M370 | 2026-12-09 | `check.py --affected` reads a changed `Cargo.lock` by what it resolves: it runs the members whose dependency closure holds a package whose lock entry differs from `HEAD`'s, and rustdoc, where any lockfile change ran every check | | [2026-12-09](history/2026-12-09.md), "M370: the lockfile read by what it resolves" |
| M371 | 2026-12-09 | A change under `scripts/` selects only the `pgdt` test binaries that run a script, where `scripts_dir()` in `tests/common/mod.rs`, which every binary includes, selected all of them | | [2026-12-09](history/2026-12-09.md), "M371: a script's change runs the tests running a script" |
| M372 | 2026-12-09 | A `priority` ranking of the suite's longest tests in `.config/nextest.toml`, landed and struck at review: starting `pruning`'s test first left the suite as long | | [2026-12-09](history/2026-12-09.md), "M372: a priority ranking, landed and struck" |
| M373 | 2026-12-09 | An every-fixture test runs its fixtures on a pool of threads, a `pgdt-fixtures` helper, and keeps its corpus-wide tallies: `pgdt-query`'s `pruning` and `datafusion-pgdump`'s `pushdown` and `statistics` (whose `per_major` it replaces), a fixture seeding its own draws where a major's carried them; each declares its pool's width as nextest's `threads-required`, and the next whole check reads `pruning`'s length against its fixtures' serial sum, attributing it where the pool does not shorten it in proportion | | [2026-12-09](history/2026-12-09.md), "M373: the every-fixture tests on a pool" |
| M374 | 2026-12-09 | The same helper runs `pgdt`'s `determinism` tests and `pgdt-mapping`'s and `pgdt-dump`'s every-fixture tests over their fixtures, each declaring its pool's width as `threads-required` | | [2026-12-09](history/2026-12-09.md), "M374: the crates' every-fixture tests on the pool" |
| M375 | 2026-12-09 | `check.py` runs `tested`, `graph` and `unittest` beside the suite once its build is done, each image check under its own memory limit, the limits together within the host's | | [2026-12-09](history/2026-12-09.md), "M375: three checks beside the suite" |
| M376 | 2026-12-09 | Each pooled test runs at its own width, the `threads-required` `.config/nextest.toml` declares for it, which `per_fixture` reads from that file; `POOL_WIDTH` and the check that a declaration matches it go, D293 rewritten | | [2026-12-09](history/2026-12-09.md), "M376: a pooled test's width read from the config" |
| M377 | 2026-12-10 | The check's suite writes nextest's JUnit report into its run (`check` profile); the pooled tests that can end the suite ranked by `priority`, largest sum first, `pruning` at 12; one whole check read with each test's start, and the eight pooled tests the suite outlasts run on one thread | | [2026-12-10](history/2026-12-10.md), "M377: the pooled tests ranked, the suite's schedule read" |
| M378 | 2026-12-09 | One leaf script below `release.py`, `check.py` and `contained.py` holds `MEMORY`, a limit read as bytes and the host's memory, `check.py`'s copies gone; the check's suite builds under `MEMORY` and runs in a second container under a limit from its run's `memory.peak`, the side checks starting at the build's exit, and the fit sums their limits against `MemAvailable` at the start less a small constant | | [2026-12-09](history/2026-12-09.md), "M378: the memory facts in one leaf, the suite in two containers" |
| M379 | 2026-12-10 | D293's ranking covers any test whose late start ends the suite: the longest one-thread tests (the `pgdt-xz-seek` sweep, `provider`'s every-fixture test, the dynamic-filter test, `membership`) ranked by `priority` between the estimates test and `statistics_never_change_an_answer`, their sum within the two threads the leading pools leave; one whole check read with the idle thread-seconds of each of the three spans | | [2026-12-10](history/2026-12-10.md), "M379: the one-thread tests that ended the suite ranked" |
| M380 | 2026-12-10 | `first-pass-thread` leaves the register as an `outside-register` record of its two-build sitting, D295's evidence, its edge the zstd and lz4 first passes and `pgdt-zstd-seek`; `frame-first-pass` registered beside it, the shipped zstd and lz4 first pass at one worker at four devices against the plain floor, and taken; the frame determinism tests assert their pass serial at `--jobs 8` | | [2026-12-10](history/2026-12-10.md), "M380: `first-pass-thread` a record, `frame-first-pass` taken" |
