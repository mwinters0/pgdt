# P47 — A chunk scanned where it was read

**Every reader scans a chunk on the thread that read it.** A profile found a
parallel pass's slow probe windows are the scan's line search reading a chunk
another cache domain's core wrote, not the work the scan does
([`threading.md`](threading.md), "What the placement profile read"), and
every reader hands a chunk from the thread that read it to another to scan
([`threading.md`](threading.md), "The life of one chunk"). This phase reads
that handoff chunk by chunk, then removes it. It owns `KD207`.

**Its first two slices produce evidence and land no fix**; the fix's rows are
written by a grilling off their readings, so the numbers after `47.2` are
allocation order, not schedule ("Slices"). Grilled with the maintainer
([2026-12-01](../status/history/2026-12-01.md), "Decisions reviewed: `8.23`'s
remaining clauses; P47 allocated").

## Scope

**One design across every reader**: a `COPY` piece and an `INSERT` run in a
mapping pass, the serial loop, a compressed source's decode, and a query's
replay, reaching `ByteRangeSource` (D6) where the fix must. Not a patch to the
mapping pass alone: the interface the fix changes is every reader's, and the
probe's slow windows are where the cost shows, not the only place it is paid.


## Placement is structural

**Neither the library nor `pgdt` pins a thread or leans on a scheduler
setting.** The fix places a chunk's scan where its read ran by the shape of the
work, which holds on any machine and costs nothing where there is one L3.
Affinity and kernel knobs appear in instruments and experiments alone. Why:
a library pinning threads in an embedder's runtime breaks D1 and D12; even
the binary would contend with cpusets and containers; users' kernels differ in
version, configuration and tuning ([`threading.md`](threading.md),
"Controlling placement"). Reopens: a gap the structural fix leaves, measured.

## What is read first

**The instrument** (`47.1`): a `debug` event a chunk under `pgdt::placement`,
built with `introspect` alone — its thread, the CPU its read and its scan start
and end on, the CPU that last released its pooled buffer, its offset, and which
reader it is — and the CPU-to-L3 map logged once off sysfs. A script under
`scripts/measurement/`, which `measure.py --placement-recipe` prints, joins the
events to `pgdt::probe`'s windows and says, per window, whether each chunk was
read and scanned in one L3. **An attribution, never a figure** (`roadmap.md`,
"Attribution is introspective; only the gate is blind"). It covers every reader
in one slice, so the replay's reading and the fix's before and after read
through it. **Every sitting records the kernel's cache-aware scheduling state**
too, each `sched/llc_balancing/` knob in `raw.json` beside `cpufreq_policy`,
read where the sitting already elevates, debugfs being root's.

**The readings** (`47.2`), each a `runs/` artifact its notes cite, each
hypothesis's falsifier stated before it is read:

1. the unconfined baseline, per chunk, where the profile read only per window:
   warm `control`, `insert_run` and `control_xz` at `--jobs 1`, `2` and
   unstated, every reader shape the fix may touch, and cold-NVMe `control`
   unstated, the one device whose read does not drown the placement — the crossing is refuted if a slow window's chunks are read and scanned
   in different L3s no more often than a settled window's;
2. an equal-CPU control in two pairs, each read stating no `--jobs` and
   stating `--jobs 2`: two cores without SMT in one L3 against two cores in
   two L3s, the same physical cores and only the domain count differing, at
   the ceiling of two `KD207`'s climb reads; and six CPUs across two L3s
   without SMT against six in one L3 with it, the shape the attribution's
   confinement had — the domain count is refuted as the cause, and the fix's
   premise with it, if the two-core pair's arms read alike;
3. the kernel's cache-aware scheduling off and on (`llc_balancing`), saying
   what gathers threads over a pass, if anything — aggregation is refuted as
   what settles a pass if off and on settle alike;
4. a throwaway fused-read prototype, the mapping pass's pieces over the local
   source alone, the draw kept between read and scan, read unconfined,
   kept as a patch and a reading and never in the tree — one thread reading
   and scanning a chunk is refuted as the direction if the slow windows
   persist, and the grilling off `47.2` reopens it before the trait changes;
5. a query's replay, under `pgdt query`'s `current_thread` runtime and under
   `sql`'s multi-thread one, which says whether the fix reaches each query
   path and whether the provider's figures join the gate;
6. **the gate's figures before the fix**, in one sitting or several, each at a
   commit moving no declared path past `47.2`'s readings: what the fix's
   grilling reads. The gate times its own baseline leg ("The gate").

**Two neighbours ride along**: the buffer's releasing CPU says whether the
pool's reuse crosses domains, and the gate re-reads `chunk-size`, since a chunk
scanned where it was read may favour another size (D10's reopening). Neither is
a slice unless a reading asks for one.

## The fix

Settled off `47.2`'s readings
([2026-12-04](../status/history/2026-12-04.md), "Decisions reviewed: the
grilling off `47.2`").

- **Every reader keeps one blocking thread**: a mapping pass's piece, the
  serial loop, the `INSERT` run pieces its leader reads alone (D199) on the
  serial loop's thread, a replay's sub-stream, a back-fill's re-read of a block
  or a run, and the preamble scan, whose chunks the instrument tags as a reader of
  their own; once none reads otherwise, a `ChunkedScanner` reads only through its
  kept thread, its read on the runtime deleted
  ([`../status/history/2026-12-05.md`](../status/history/2026-12-05.md), "Decisions
  reviewed: the run pieces the leader reads alone", "Decisions reviewed: every
  `ChunkedScanner` loop"). Every synchronous stretch of its work
  is a job on that thread — the read, the draw's bound and charge, the scan
  up to its next await — and every await runs on the runtime between jobs:
  the draw's wait, park or give-up, a block's save, a batch's yield. A chunk
  dropped on a wait is read again by the next read job (D158). It is D126's
  kept thread carried from the gzip frontier to every reader, its panic and
  shutdown handling with it. Why: the one shape that reaches the readers
  whose scan awaits mid-chunk, and it leaves the draw (D157, D158, D163)
  untouched. Rejected: a job per chunk on any blocking thread with a
  synchronous try-admission, which reaches the pieces alone and adds a second
  admission path beside D157's order; the pieces alone, leaving `sql`'s
  replay crossing.
- **`ByteRangeSource` offers an optional synchronous read**, one body with
  its async read: the plain file and the local compressed sources give it,
  decoding on the caller's thread (D14); a fetched source declines, its
  bytes arriving on the runtime, and its reader hands them to the kept
  thread, crossing as before. Rejected: a synchronous read on every source,
  a fetched one blocking its kept thread on the network and its race
  against cancellation for no placement gain.
- **A local gzip first pass gives one too**, its extent open: the read
  carries a synchronous `read_at_most` beside its exact read, and its body
  is the frontier's job, run on the caller's thread until the hand-over and
  the indexed source's after it, so a reader holds one read for its life.
  Its async read is that body on D126's kept thread, which serves async
  callers alone. Why: a cold gzip scan's serial loop is every `.gz` dump's
  first scan, and its scan a large share of a parallel pass's wall
  (`gzip-first-pass`'s floor column); with tasks run ahead the frontier
  copies their plaintext into the read's buffer, so the buffer is written
  where the frontier runs. Rejected: declining, a crossing on the one
  reader of the one open-extent local source; the frontier on whichever
  thread calls, D126 replaced where its reason still holds for an async
  caller ([`../status/history/2026-12-05.md`](../status/history/2026-12-05.md)).

## Where it lives

- **The instrument** is "Self-measurement"'s ([`concepts.md`](concepts.md)):
  its hook a child of `pgdt-core`'s `instrument/`, called where a chunk is read,
  released and scanned — `pgdt-io`'s sources and pool, `pgdt-dump`'s serial
  loop, `pgdt-mapping`'s pieces, `pgdt-query`'s replay — its joiner a script
  under `scripts/measurement/`.
- **The scheduling state's record** is "The apparatus"'s, beside
  `cpufreq_policy` in `measurement/machine_state.py`.
- **Two builds in one sitting** is "The apparatus"'s too, under
  `scripts/measurement/`, and so is **`backfill-reread`**, a figure beside the
  others under `scripts/measurement/figures/`, its cache written by an untimed
  builder ahead of each run as `PROVIDER_BUILDER`'s is.
- **The kept thread** is "Memory and parallelism"'s, in `pgdt-io`, lifted out
  of the gzip frontier's `first_pass/` into a module of its own and used by it:
  the lowest crate every reader shares, so one mechanism and no copy.
- **The synchronous read** is "The byte sources"', in `pgdt-io`'s `source/`
  read contract beside the async one.
- **The readers move where they are**: the pieces in `pgdt-mapping` and
  `pgdt-dump`'s chunked scanner, the serial loop in `pgdt-dump`, the replay
  in `pgdt-query`, a back-fill's re-read in `pgdt-mapping`'s `backfill/`, the
  preamble scan in `pgdt-dump`'s `scan`.

## Facts the fix's grilling inherits

From [`threading.md`](threading.md), "The life of one chunk": a piece's draw
sits between its read and its scan, async, and may park the reader or drop the
read to read it again (D157, D163), so a fused task keeps it between them; the
serial loop scans on the runtime thread, a fused one moving both into one
blocking task; under `sql` a replay's parse may change thread at any `await`;
the gzip frontier already keeps its read on one blocking thread (D126), the
precedent. **Every reader's chunks cross unstated**, and the `COPY` piece and
`sql`'s replay show it in a timed pass, the rest bound by their parse or decode
(`47.2`'s notes), which affirms "Scope": the interface is every reader's.
**The draw is async alone**: the ledger offers no synchronous admission, and one
poll of a draw left pending has already asked later lines to give up and
rebalanced (`pgdt-io`'s `ledger.rs`, `State::poll_draw`). **A piece's scan is
a separable job; the serial loop's and a replay's are not**: theirs are pulled
an event at a time and await mid-chunk, the serial loop to close a block or
scan a region, a replay to yield a batch or draw again
(`pgdt-dump`'s `forward.rs`, `pgdt-query`'s `replay.rs`).
**`pgdt-xz-seek`'s shape is ours**, a crate of this workspace
([`decisions.md`](decisions.md), "D14"): a fix needing a decode on the caller's
thread or into the caller's buffer changes it there, never bridges it in `pgdt-io`.
`pgdt-io` decodes its `BlockTask`s on its own workers ([`decisions.md`](decisions.md),
"D247"), never through `read_range`'s pool, so `KD221` is not on that path.

## The gate

A full `parallel-scan-throughput` sitting, `scan-throughput-*` and
`chunk-size`, **`gzip-first-pass`**, the one figure timing a cold gzip scan,
whose serial loop and frontier the fix moves (D126's reopening), and, the
replay being in scope (reading 5), **every figure
timing a query's replay under either runtime**: `dynamic-filter-join` and
`dynamic-filter-topk` under `sql`, `projection-widths`, `predicate-terms`,
`statistics-pruning` and `nested-end-to-end` under `pgdt query`. Both commands
replay through one path, so a fix to it reaches both, and the short legs and
the replay's skips are where a per-piece cost or a reworked draw shows. **A
figure timing a back-fill's re-read**, `backfill-reread`, joins it, the back-fill being in scope and
no figure timing one: a strict parse over a cache a default parse built, warm
`control` and `insert_run` at `--jobs 1` and unstated, the widths at which its
`COPY` path declines the split and its `INSERT` path reads every run
([`../status/history/2026-12-05.md`](../status/history/2026-12-05.md), "Decisions
reviewed: every `ChunkedScanner` loop"). **A figure timing a held unit's
join** joins it too: a warm parse over `insert_held`, where a unit past its
chunk is joined a line at a time (D173), each line a round through the
reader's draw — a cost in the kernel's wakes, which a count cannot see
([`../status/history/2026-12-06.md`](../status/history/2026-12-06.md),
"Decisions reviewed: `47.17`'s two calls"). **No
resident figure**: the ledger charges a buffer whichever thread holds it
([`decisions.md`](decisions.md), "D4"), so the fix moves residency without raising it past the charge, and
those figures are re-taken as they go stale.

**The gate's sitting times two builds, interleaved rep by rep** (`47.4`): a
baseline leg built from the commit before P47's first fix row, and the fix's
leg from the gate's tree, each built in the image and asked what it is before
it is timed. Neither `47.2`'s sittings nor the published figures are the
baseline: reps are not exchangeable across sittings, nor within one an hour
apart, and held to another sitting's range an unchanged build fails about ten
cells (`47.2`'s notes). **A cell is a `pgdt` leg's wall**, never a cell derived
from walls (a Δ, a per-row cost, a speedup), which has no range of its own and
moves only with a wall the gate holds, and never a `dd` floor, which no build
moves. **A probed cell's settled width is part of its leg**, so no width
excuses a cell: one drawn by chance is what the null rate below and the re-take
price, one moved by layout alone is re-drawn by the aligned sitting, and one the
fix's build moves is the fix's ([`../status/history/2026-12-07.md`](../status/history/2026-12-07.md),
"Decisions reviewed: `47.21`'s call"). **A cell stops the fix when every fix rep is slower than every baseline
rep**; its figure is re-taken once, interleaved again, and the fix stops only
if the cell separates again. With reps exchangeable inside an interleave, an
unchanged build separates a cell one time in 20 at three reps, 252 at five and
924 at six, about one cell in the gate, which the re-take squares. A cell
slower stops the fix; it is not a price recorded. **A cell separating on layout alone does not
stop it**: two builds of one source can differ by layout
([`measurements.md`](measurements.md), "Two builds of one source can differ by
layout"), the floor of every comparison between two builds, which an A/A, one
build in both legs, never samples. So a cell separating again is counted, its
command's `instructions:u` on both legs, a probed cell's two counts alike only
at equal settled widths and otherwise attributed as a stopped cell is, and sat once more with both legs built
under `-C llvm-args=-align-all-functions=6`; counted alike and not separating
aligned, it is a layout move, recorded in the gate's notes, and the fix goes on.
The aligned legs attribute and are never a figure
([`../status/history/2026-12-06.md`](../status/history/2026-12-06.md),
"Decisions reviewed: `47.19`'s call"). **A stopped fix stays in the
tree**: each cell is attributed and remedied by rows of its own, and the gate
is then sat whole again on the remedied tree, never the stopped cells alone
([`../status/history/2026-12-06.md`](../status/history/2026-12-06.md)). **The fix's warm unstated
`COPY` cell within its column's serial row's range**, read as `held_to` reads
it, closes `KD207`; read slower, it is re-taken once alike, the gate holding
both clauses to one standard. **A gate
whose `llc_balancing` state differs from `47.2`'s sittings' is refused.**
**Only P47's own rows move a figure's declared path between the baseline leg's
commit and the gate's tree**; anything else would be priced under P47's name,
so the gate refuses it (`.claude/skills/evidence/SKILL.md`, "7. A comparison
between two builds decays unless something expires it").

## Slices

1. **The placement instrument**: `pgdt::placement` and its joiner, every
   reader, as "What is read first" states it.
2. **The readings**, no code: the six above, read through `47.1`, and what
   they say of the fix's scope.
3. **The gate's sitting**, as "The gate" states it, closing `KD207`. Run last.
   Its notes also read the fix's build through `47.1`'s instrument, as `47.2`
   read the tree: per reader and width, the crossing left, the widths the
   climb kept rep by rep and the slow windows, an attribution changing
   nothing the gate holds. They say whether D201 and D202's reopening fires
   ([`threading.md`](threading.md), "Open questions"), filing it as a `KD` or
   an inbox entry if it does: the probe's redesign is not P47's.
4. **Two builds in one sitting**: the harness times a gate figure as a
   baseline commit's build and the tree's, interleaved, and says which cells
   separate, landed as a standing rule of "The apparatus"
   ([`measurements.md`](measurements.md)): a comparison gating a change
   between two builds is two legs in one sitting, each built from source and
   asked what it is. **Its proof is an A/A sitting**, every gate figure with
   one build in both legs, ticked when no cell separates the same way in both
   sittings, slower or faster: the gate's rule assumes reps exchangeable
   inside an interleave, which reading 3's two arms put in doubt, and this is
   the reading that can say no. Its two labels are arbitrary, so either
   direction doubts that alike, and a faster one would, in the gate, favour
   the fix's leg; the gate itself stops on slower alone. The reader knows an
   A/A by its two builds being one file's bytes, re-takes every figure holding
   a cell it counts, and the interleave puts neither arm first more often over
   a sitting, an odd rep count included
   ([`../status/history/2026-12-05.md`](../status/history/2026-12-05.md)). A cell
   separating twice returns the gate's rule to a grilling. Run before the
   fix's rows.
5. **The kept thread lifted** into `pgdt-io`, the gzip frontier on it, its
   behaviour unchanged.
6. **The optional synchronous read** on `ByteRangeSource`, one body with the
   async read in the plain and local compressed sources, a fetched one
   declining.
7. **The `COPY` piece on its kept thread**, the shape `47.2`'s prototype read,
   landing the `D<k>` "one thread reads and scans a chunk" that
   [`threading.md`](threading.md)'s (a) then cites.
8. **The `INSERT` run piece on its kept thread**.
9. **The serial loop on its kept thread**, its scan cut into jobs at each
   await, the `INSERT` run pieces the leader reads alone jobs on that thread
   too, its `--placement-recipe` run reading a plain file and a cold gzip.
10. **A replay's sub-stream on its kept thread**, under either runtime.
11. **The local gzip first pass's synchronous read**, its open-end read
    beside the exact one, the frontier's job on the caller's thread,
    admitted after spec time ("The fix"). A source row, proved by a test
    alone: the frontier's job runs on the calling thread, and the read
    delegates to the indexed source's after the hand-over; `9`'s run is
    where a cold gzip shows one thread.
12. **`gzip-first-pass`'s A/A**, the figure alone under `--baseline HEAD`,
    read by slice 4's criterion: it joined the gate after `4`'s A/A, and
    has never been timed as two builds. Admitted after spec time.
13. **A back-fill's re-read on its kept thread**: `record_rows`, the serial
    read a `COPY` block's back-fill takes where the split declines, and
    `reread_run`, every `INSERT` run's, each a `ReadsChunks` loop cut into
    jobs at each await as the serial loop is. Its placement run is a strict
    parse over a cache a default parse built, warm `control` and `insert_run`
    at `--jobs 1` and unstated, each path showing at one. Admitted after spec
    time.
14. **The preamble scan on its kept thread, and the read on the runtime
    deleted**: `scan` on `read_on`, its chunks tagged a reader of their own,
    the eager fixture pass and the in-memory tests moved, and
    `next_chunk_folding`, `read_drawn` and `draw_absorbing` gone, which
    compiles only once no reader is left on them. Its placement run is any
    parse's preamble. Admitted after spec time.
15. **The `backfill-reread` figure**, as "The gate" states it: its shape and
    untimed builder in the harness, taken and published like any figure.
    Admitted after spec time.
16. **`backfill-reread`'s A/A**, the figure alone under `--baseline HEAD`,
    read by slice 4's criterion, as `12` is. Admitted after spec time.
17. **The `INSERT` back-fill cell attributed**: what the tree's strict re-read
    of `insert_run` does that the baseline's does not, `backfill-reread`'s
    `insert_run` at `--jobs 1` having stopped the fix, before its remedy is
    grilled. `--count-pair` first gains that leg's command as a row, and
    `--count-span` from the baseline's commit counts it; counts alike, both
    builds' re-read is profiled. An attribution, never a figure. Admitted
    after the gate stopped.
18. **One job a chunk**: a chunk's scan to its end and the next chunk's read
    and measure are one synchronous stretch (D281), so one job, in every
    reader, the draw still awaited between a read and its scan; each reader's
    test pins that a chunk whose events run out costs one job. The remedy of
    `chunk-size`'s 64 KiB warm cell, which stopped the fix by one cross-thread
    round trip a chunk past the baseline's. Admitted after the gate stopped.
19. **The back-fill cell's misses named**: what makes the tree's strict re-read
    of `insert_run` miss L1 data several times as often as the baseline's on the
    same instructions (`47.17`'s notes). First an L1-miss recording of the
    non-strict serial `insert_run` scan on both legs, a kept thread that is not
    slower, then builds moving one candidate each, those the notes name and any
    that control turns up. An attribution, never a figure. It ends in a named
    cause with a remedy row admitted after it, or in a "Decisions worth another
    look" entry handing the maintainer what no remedy inside the kept-thread
    design removes; never a further attribution row. Admitted after `47.17`
    ([`../status/history/2026-12-06.md`](../status/history/2026-12-06.md),
    "Decisions reviewed: `47.17`'s two calls").
20. **The held-unit figure**, as "The gate" states it: a warm parse over
    `insert_held`, its shapes settled by the row, taken and published like
    any figure; `insert_held` stops being a count's input alone. Admitted
    after `47.17`.
21. **The held-unit figure's A/A**, the figure alone under `--baseline HEAD`,
    read by slice 4's criterion, as `12` and `16` are. Admitted after `47.17`.
22. **A held unit's lines joined without a round each**: a unit past its chunk
    term costs no cross-thread trip a line. A draw that waits on nothing runs in
    its reader's job, the same draw polled where its read was measured, D173's
    line at a time and D157's order unchanged, so every drawing reader's job
    runs on across each chunk boundary where nothing waits; one that would
    wait, park or give up ends the job, a pending draw reaching the runtime
    still registered, its `Holder` carried by `24` ([`../status/history/2026-12-07.md`](../status/history/2026-12-07.md),
    "Grilling `47.22`: a held unit's lines joined without a round each"). A
    run-on starts from a scan job, each loop handing the in-job draw a
    `Drawing` it builds as it builds `draw_on`'s; a chunk `read_on` reads in a
    job of its own — a reader's first, one after a stop, each of a fetched
    source's — stays a read job then a scan job (D280's "Reopens"; same entry,
    "Decisions reviewed: `47.24`'s call"). Each
    reader's test pins that a stretch of chunks whose draws wait on nothing is
    one job, and that a draw that waits ends it with its line still waiting
    under its key. Its own pair on `--count-pair`'s `insert_held` row counts
    it, and its notes read `20`'s figure under `--baseline` its parent by
    slice 4's criterion, both cells expected faster, an attribution and never
    the gate; that judges the span's `insert_held` rise, no callgrind placement
    of it owed (D155). Admitted after `47.17`; runs after `24`.
23. **The gate's layout test**, as "The gate" states it: `--baseline`'s two
    legs built aligned on request, each in a target dir of its own, and a
    separated cell's command counted on both legs, in the harness and its
    tests; every run's record keeping its probe windows and settled widths
    under either arm, as its RSS and count already are, so a count and a
    stopped probed cell say each leg's widths. An instrument, never a figure.
    Admitted after `47.19`; widened after `47.21`.
24. **Each drawing reader's `Holder` travelling with its jobs**, as a replay
    sub-stream's already does, its behaviour unchanged and its tests unchanged:
    the restructure `22` needs to hand a pending draw to the runtime still
    registered, apart from the behaviour `22` changes. Admitted after `47.21`.

**Each reader row proves "one thread" twice**: a test pinning that its jobs run
on its kept thread, and its notes citing a `--placement-recipe` run of its
reader on the row's `introspect` build, every chunk it reads off a local
source written and scanned by one thread, windowed or not — the test so no later
change undoes it, the run because a real pass is where the scheduler, parks
and re-reads act. An attribution, never a figure.

The rows run `47.4`, `47.5`, `47.6`, `47.11`, then `47.7` to `47.10`,
`47.13` and `47.14` in order, `47.14`'s deletion waiting on every other
reader's row, `47.12` at any point before `47.3`, `47.15` at any point and
`47.16` after it, both before `47.3`, then `47.3`; once it stopped the fix,
`47.17` and `47.18` in either order, `47.19` after `47.17` and in either order with
`47.18`, `47.20` at any point and `47.21` after it, `47.22` after `47.18`, `47.20` and `47.24`,
`47.23` and `47.24` at any point, then `47.3` again; `47.3` is the one row the fix
cannot change, numbered first so `KD207` names it. `47.11` runs ahead of
`47.7`, so the `D<k>` that row lands covers every local source from the
start. The rows are
sized by their review: lifting a tested core path and adding a trait method
are two confidences, as are two pieces in two crates.
