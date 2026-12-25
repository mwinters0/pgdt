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

**M1–M415 are spent**, and nothing at or below `M415` is reused; those the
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
| M416 | | `ScanBudget`'s doc opens by saying what it is, the comment rule's first use (`../process.md`, "The decision register"), and what it rests on of DataFusion's memory pool, covering no data source and reading no cgroup, is an `RT<n>` that `upgrade-deps` walks | | [2026-12-24](history/2026-12-24.md), "P50 grilled, specified and sliced" |
| M417 | 2026-12-24 | A sitting records its last figure as it finishes, before its teardown, and again after it, so one stopped or failing inside the teardown keeps every figure it finished (`scripts/measurement/emit.py`, `record`); `measurements.md`'s "A sitting keeps each figure as it finishes" loses its caveat | | [2026-12-24](history/2026-12-24.md), "`M417` landed: a sitting's last figure kept before its teardown" |
| M418 | 2026-12-24 | `measure.py --stale` advises what `measurements.md`'s "A stale figure does not oblige a sweep" states: `--figure <id>` for a stale figure in no borrow edge, a sweep only for one in an edge (`scripts/measurement/staleness/stale.py`, `report_retake`) | | [2026-12-24](history/2026-12-24.md), "`M418` landed: `--stale` advises by borrow edge" |
| M419 | | `gzseek-backend`'s setting names the lock file's `zlib-rs`, the engine `libz-rs-sys` pulls in by a requirement short of an exact pin, and the figure declares `Cargo.lock` (`scripts/measurement/figures/register.py`), held by `test_register.SettingFigures` where it can say so | | [2026-12-24](history/2026-12-24.md), "Decisions reviewed: the repoint's findings since `894df7fd`" |
| M420 | 2026-12-24 | `release.py build` naming no `--target` builds x86-64 alone, arm64's fat link being asked for by name, as the release rehearsal does (`test_release.test_the_rehearsal_builds_every_target_by_name`) | | [2026-12-24](history/2026-12-24.md), "`M420` landed: arm64 built only by name" |
| M421 | | arm64's fat link is held by its container again: its peak read on a machine running nothing else, what moved it since 2026-12-12 named, and the release build's limit (`scripts/memory_limits.py`) or the link's own need moved to fit; due before the next release, whose rehearsal builds it | | [2026-12-24](history/2026-12-24.md), "`M420` landed: arm64 built only by name" |
| M422 | 2026-12-24 | A machine short of memory loses a container of ours, never the session: `release.py`'s and `contained.py`'s state an `--oom-score-adj` above a session's own; a build is under its target's limit, and refused before it starts where the host has not that to give, less a margin, saying what is short (D329) | | [2026-12-24](history/2026-12-24.md), "`M422` landed: a container lost before the session" |
| M423 | | An image check in which the kernel killed a process says so in its summary, and which limit was hit, the container's or the host's memory, so far as its `memory.events` bears that out; one leaving no counter says *unknown* (RT9), and nothing is concluded of the tree | | [2026-12-24](history/2026-12-24.md), "The call on checks reviewed: `M423` to `M425` admitted" |
| M424 | 2026-12-24 | The suite's run fits its container with room: `SUITE_MEMORY` is 13 GiB, over what the run was read to hold that the kernel cannot take back (`runs/m424-suite-memory/`) | | [2026-12-24](history/2026-12-24.md), "`M424` landed: the suite's run read and given room" |
| M425 | | Every container the scripts start on this machine is killed before the session (D329), a test refusing one started without the score; and with it, a run the kernel killed for the host's want of memory, `oom` at 0 in its `memory.events`, ends its figure as the apparatus failing, `reserve`'s flagless family included | | [2026-12-24](history/2026-12-24.md), "The call on checks reviewed: `M423` to `M425` admitted" |
| M426 | | The Rust pin moves off 1.98.0, whose compiler can write a null function pointer into a trait object's vtable, to the stable release of the day (`upgrade-deps`); **not before P53's sitting is over**, and due before the next release | | [2026-12-24](history/2026-12-24.md), "P59 sketched, `M426` admitted" |
| M427 | 2026-12-24 | A figure whose legs did not run what their rows name is refused after its first rep as well as after its last: each figure's check of what its runs reported is read once the first rep is in, under every arm, and stops the sweep there, and again over every rep as now; and `measure.py --render` refuses a sitting it has no table to render of, leaving `tables.md` as it was (`scripts/measurement/emit.py`, `render`) | | [2026-12-24](history/2026-12-24.md), "`M427` landed: a figure refused at its first rep" |
| M428 | | A lone reader's batch span is narrowed to what its budget leaves, as several readers' are, so a scan planned with nothing left holds the floor's batch and not the ceiling's (`KD220`); what it takes off a query of many tables, and what the smaller batches cost its speed, are read before it lands | | [2026-12-24](history/2026-12-24.md), "50.1's A/A refused by the figure's check: the call reviewed, `M427` and `M428` admitted" |
| M429 | 2026-12-25 | `peak-rss` and `count-instructions` are built in the release image, not by the host's cargo (`scripts/measurement/builds/image.py`, `_build_static_instrument`) | | [2026-12-25](history/2026-12-25.md), "The second machine's first changes landed: `M429` to `M434`" |
| M430 | 2026-12-25 | `CLAUDE.md` names no branch to commit to; each of the maintainer's machines states its own in `CLAUDE.local.md` | | [2026-12-25](history/2026-12-25.md), "The second machine's first changes landed: `M429` to `M434`" |
| M431 | 2026-12-25 | `.gitignore` names `CLAUDE.local.md`, `mise.local.toml` and `.claude/settings.local.json`, which only a global excludes file had ignored | | [2026-12-25](history/2026-12-25.md), "The second machine's first changes landed: `M429` to `M434`" |
| M432 | 2026-12-25 | The xzseek corpus builder is built and run in the release image (`scripts/generate_xzseek_bench.py`), whose `xz` then writes the corpus | | [2026-12-25](history/2026-12-25.md), "The second machine's first changes landed: `M429` to `M434`" |
| M433 | 2026-12-25 | The containment hook (`scripts/contained.py --hook`) reads the commands of every substitution the shell runs, in double quotes, backquotes and an unquoted heredoc, and of a heredoc a shell reads as its script | | [2026-12-25](history/2026-12-25.md), "The second machine's first changes landed: `M429` to `M434`" |
| M434 | 2026-12-25 | `PGDT_CONTAINER` replaces `PGDT_RELEASE_CONTAINER` and `PGDT_MEASURE_CONTAINER`, and `scripts/container_runtime.py` says what a run on that runtime is given: its user, and on podman its SELinux label; the fixtures use it too | | [2026-12-25](history/2026-12-25.md), "The second machine's first changes landed: `M429` to `M434`" |
| M435 | 2026-12-25 | Every container image a script pulls is named with its registry (`container_runtime.qualified`), a short name being refused by Fedora's podman; `release/`'s two Dockerfiles wait for `M441` | | [2026-12-25](history/2026-12-25.md), "No cargo on the host, and root by named actions: `M435` to `M440`" |
| M436 | 2026-12-25 | The `zlib` and BGZF inputs are written by Debian's zlib 1.3.1, copied out of an image pinned by digest (`generate_gzip_input.load_zlib`), whichever zlib the host's Python links | | [2026-12-25](history/2026-12-25.md), "No cargo on the host, and root by named actions: `M435` to `M440`" |
| M437 | 2026-12-25 | A container runtime that does not answer its probe is said so on stderr, and taken as rootful (`container_runtime.probe`) | | [2026-12-25](history/2026-12-25.md), "No cargo on the host, and root by named actions: `M435` to `M440`" |
| M438 | 2026-12-25 | A run given a cpuset its runtime cannot honour is refused before it starts, naming the fix, which `scripts/machine_setup.py` makes: each system change a machine needs, checked, applied or undone (`CONTRIBUTING.md`, "System changes") | | [2026-12-25](history/2026-12-25.md), "No cargo on the host, and root by named actions: `M435` to `M440`" |
| M439 | 2026-12-25 | A session's cargo builds and tests run in the release image (`release.py run -- cargo …`), and the hook refuses one on the host (`contained.host_cargo`) | | [2026-12-25](history/2026-12-25.md), "No cargo on the host, and root by named actions: `M435` to `M440`" |
| M440 | 2026-12-25 | The measurement harness does its work as root through `scripts/pgdt_elevate.py`'s named actions alone, held to the committed file before a sitting's first reading (`preflight.elevation_preflight`) | | [2026-12-25](history/2026-12-25.md), "No cargo on the host, and root by named actions: `M435` to `M440`" |
| M441 | | `release/`'s two Dockerfiles name their bases in full, `docker.io/library/debian:…`, and the scripts reading them hold them to it; written, `80c71f60` on branch `he-p53-images`, which is deleted once it lands; **not before P53's sitting is over** | | [2026-12-25](history/2026-12-25.md), "No cargo on the host, and root by named actions: `M435` to `M440`" |
| M442 | | **`he` has it.** The statistics account and the live statistics heap agree within the registered tolerance in every leg of `crates/pgdt/tests/statistics_account.rs` again, and a check runs that test (`KD257`) | | [2026-12-25](history/2026-12-25.md), "The statistics account's test fails: `KD257`, `M442`" |
| M443 | 2026-12-25 | A machine's two gitignored files have committed templates, `mise.local.toml.example` and `CLAUDE.local.md.example`, the first held to every variable the scripts read (`test_machine_setup.Templates`) | | [2026-12-25](history/2026-12-25.md), "The rules for more than one machine: `M443` to `M446`" |
| M444 | 2026-12-25 | How several machines work on one tree is written down: who owns `main`, how a branch lands, where ids are allocated and how work is claimed (`CONTRIBUTING.md`, "Working from more than one machine") | | [2026-12-25](history/2026-12-25.md), "The rules for more than one machine: `M443` to `M446`" |
| M445 | 2026-12-25 | Where `/gm` and `/gosolo` keep their transcripts is `PGDT_GRILLING_DIR`, a machine's to set, not a path in the skills | | [2026-12-25](history/2026-12-25.md), "The rules for more than one machine: `M443` to `M446`" |
| M446 | 2026-12-25 | The containment hook reads what `xargs` runs, refusing an `rm` it feeds, and `machine_setup.py` takes its sudoers rule as in place only where sudo runs the helper unasked | | [2026-12-25](history/2026-12-25.md), "The rules for more than one machine: `M443` to `M446`" |
