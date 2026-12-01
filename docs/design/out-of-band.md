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

**M1–M312 are spent**, and nothing at or below `M312` is reused; those the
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
| M313 | 2026-11-22 | A resume token's fingerprint (`stream/resume.rs`, `query_fingerprint`) hashes the table's database beside `schema.table`, so a token one database's table produced is refused as another table's on a same-named table of another database (`Error::ResumeQueryMismatch`), a test resuming across two databases of one `pg_dumpall` file; strikes `KD183` | | [2026-11-22](../status/history/2026-11-22.md), "M313, M314: a resume token's database, and rustdoc's warnings" |
| M314 | 2026-11-22 | `cargo doc --workspace --no-deps` builds without a warning: each doc link rustdoc cannot resolve, a link into a higher crate most of them, and each from a public item's doc to a private item, becomes a code span; `scripts/check.py` gains a `rustdoc` target, `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` in the release image, run by a changed `.rs` file of a member's own sources, and `module_graph.py`'s docstring states the rule it checks | | [2026-11-22](../status/history/2026-11-22.md), "M313, M314: a resume token's database, and rustdoc's warnings" |
| M315 | 2026-11-22 | `crates/pgdt-query/tests/line_bound.rs`'s `a_resumed_pass_holds_a_line_to_the_bound` asserts, before its second pass, that the interrupted cache was scanned through `first_end`, so its `BOUND + 1` refusal is shown to come from a resumed pass | | [2026-11-22](../status/history/2026-11-22.md), "Repoint findings for the maintainer" |
| M316 | 2026-11-22 | Each release also publishes `ghcr.io/<owner>/<repo>`, amd64 and arm64, assembled from the draft's two archives on a digest-pinned `debian:trixie-slim` (`release/container/Dockerfile`, `scripts/release_container.py`): `release-publish.yml` pushes it untagged, holds each platform's `pgdt` to its archive and runs it on its architecture, attests the amd64 manifest, and tags `<version>`, `<major>.<minor>` and `latest` before the publication; D171, RL4 | | [2026-11-22](../status/history/2026-11-22.md), "M316: the container image" |
| M317 | 2026-11-23 | `CopyBlock` → `Block`, `DataBlock::Copy` → `DataBlock::Rows`, `CopyScanner`/`CopyScannerExt` → `Scanner`/`ScannerExt`, `CopyHeader` → `BlockHeader` in a `pgdt-core` module of its own (`header.rs`, claimed by "The file map"), `parse_copy_header` staying in `copy.rs`; every site, doc and `D<k>` citing them, no cache-format bump | | [2026-11-23](../status/history/2026-11-23.md), "Decisions reviewed: a `Copy` prefix names bytes the dump wrote as `COPY`; `M317` admitted" |
| M318 | 2026-11-25 | `long-line-resident` gains an `INSERT` kind: a run whose tuple holds a long multi-line literal, each cluster at the figure's lengths and the bound, its unit held whole past its chunk (D173) and charged as a line (D164), read by each leg a run reaches; its take files `KD196` | | [2026-11-25](../status/history/2026-11-25.md), "Decisions reviewed: `insert_held` reads no figure; `M318` admitted" and "M318: `long-line-resident`'s `insert` kind, and a held unit's charge short" |
| M319 | 2026-11-26 | The harness reads `INSERT` inputs at `STATISTICS_MEMORY`: the count pair's three `INSERT` rows each, and every `scan-throughput-*` figure whole, so its `COPY` and `INSERT` rows share one allowance; each refuses at the 512m default since `8.13.3`; the `allocator` table's `parse` row its own reading, no longer `scan-throughput-warm`'s | | [2026-11-26](../status/history/2026-11-26.md), "Decisions reviewed: an `INSERT` dump's insufficient-memory refusal" and "M319: the `INSERT` rows' container" |
| M320 |  | An insufficient-memory refusal reads as one, in human units (KiB/MiB/GiB): a run's term worded apart from a line's, naming its `INSERT` statements and table, every one ending in the least allowance the same carve admits it at, rounded up, naming `--memory` or the container's limit as its source; `--memory` takes suffixes through one parser shared with `SET pgdump.memory` | | [2026-11-26](../status/history/2026-11-26.md), "Decisions reviewed: an `INSERT` dump's insufficient-memory refusal" |
| M321 | 2026-11-26 | The register's container is re-chosen from the shipped build's carve: 2g, one allowance with `STATISTICS_MEMORY`, a flagless shipped run there resolving its default budget and statistics where 512 MB resolves neither since D165; every `Shared` edge held to one container by a test over all of them, `reserve`'s `peak-rss` baseline included; the `allocator` table's `parse` row borrowed from `scan-throughput-warm` again, `M319`'s `None` source in `register._ALLOCATOR_SHAPES` deleted | | [2026-11-26](../status/history/2026-11-26.md), "Decisions reviewed: the register's container under D165's bill" and "M321: the register's container" |
| M322 |  | `reserve`'s renderer reads its serial baseline's budget off that run's own report (`resolved`) and refuses the figure unless it is `LIBRARY_DEFAULT_BUDGET`, subtracting the reported budget rather than assuming it; a test holds a baseline reporting another budget to the refusal | | [2026-11-26](../status/history/2026-11-26.md), "Decisions reviewed: `reserve`'s baseline and `statistics-gathering`'s `control` leg" |
| M323 |  | `statistics-gathering`'s `control` metadata leg is borrowed from `peak-rss`'s `control` `parse-rss` run (`Shared`, its resident set republished), the renderer reading that row's wall and resident set from it; the figure stands in `peak-rss`'s closure, and its register comment and `shapes.STATISTICS_FAMILY`'s say so | | [2026-11-26](../status/history/2026-11-26.md), "Decisions reviewed: `reserve`'s baseline and `statistics-gathering`'s `control` leg" |
| M324 | 2026-11-27 | `ChunkEvents::run_row` answers a run's checked tuple (D193) with `None` where its check refused nothing and `Some(Err(Unwritten))` where it refused, a `RunRow` again only a written row: the forward pass, the one reader saying `write_run_rows(false)`, hands the recorder no empty row, and `RunRow`'s, `run_row`'s and `write_run_rows`'s docs and D193 say so; priced by `--count-pair` against its parent (D108) | | [2026-11-27](../status/history/2026-11-27.md), "Decisions reviewed: a checked tuple's row" and "M324: a checked tuple's row" |
| M325 | 2026-11-27 | A run's serial read pays for a piece only where it reads one: a piece's state one `Option` on `Run`, its per-line work (`piece_done`, `finishing`, `reach`, `after_line`) behind one test of it in `Scanner::next_event`, and `past` a kind of the reader's stop rather than a flag beside `stopped`; priced by `--count-pair` against its parent (D108), its `COPY` rows read for what the smaller `next_event` wins back | | [2026-11-27](../status/history/2026-11-27.md), "Decisions reviewed: `8.7.1`'s rises on the serial pass" and "M325: a piece's work off a run's serial read" |
| M326 |  | `measure.py --slot-recipe` writes a sitting's reports and their stderr into a directory of its own under `runs/`, named for the commit it reads, rather than flat into `runs/`; its tests hold every path the printed sequence names to that directory | | [2026-11-28](../status/history/2026-11-28.md), "Decisions reviewed: the plain chunk pool seats its readers" |
| M327 |  | `parallel-scan-throughput` reads the plain typed provider scan cold on the HDD (`cold-hdd-parallel`) at `PARALLEL_COLD_JOBS` partitions and at `target_partitions`, beside the column's `dd` floor, `KD112`'s promoting reading; the instrument lands first, the reading waiting for the maintainer's quiet machine | P8 | [2026-11-29](../status/history/2026-11-29.md), "Decisions reviewed: `8.19`'s split and the plain provider's count"; [2026-12-01](../status/history/2026-12-01.md), "`M327`: the HDD provider column, its readings outstanding" |
| M328 | 2026-12-01 | `ChunkedScanner::read_drawn` lets the read before go before it reads and draws, `ChunkedRunPiece::read_chunk`'s own release folded into it, so a reader waiting or parked holds none of its last read; `parks_keeping_its_batch` held to no read, and a scanner test holding a waiting and a parked reader to none; strikes `KD172` |  | [2026-11-29](../status/history/2026-11-29.md), "Decisions reviewed: `KD172`, the read a park holds"; [2026-12-01](../status/history/2026-12-01.md), "`M328`: a parked reader lets its last read go" |
| M329 |  | `crates/pgdt-mapping/tests/run_split.rs` shows a split by counting the run windows the interior split dispatched, off `pgdt::probe`'s `debug` events (`shape = "run"`, `pieces` of two or more), the serial map held to none and the split maps to some, in place of backward reads, which `attach_text` and a back-fill make serially too; and `scan/chunked/piece/tests.rs` holds a run piece's entry to D164 under `with_line_bound(64)` and 64-byte reads, a statement's head straddling the bound after a statement that kept its layout refused as the serial read refuses it and drawn for no further than the bound, a failure fixed in the item | | [2026-11-30](../status/history/2026-11-30.md), "Decisions reviewed: the 2026-11-29 repoint findings" |
| M330 | 2026-12-01 | `parallel-scan-throughput` states each probed column's widest later-over-earlier p90 at spans of `PROBE_SPAN` against `PROBE_MARGIN`, mirrored and held to the constant, and says where one reads over it, the margin then owed its re-read (D202) |  | [2026-12-01](../status/history/2026-12-01.md), "Decisions reviewed: the default's shortfall and the probe's margin" and "`M330`: the margin judged by every sitting" |
