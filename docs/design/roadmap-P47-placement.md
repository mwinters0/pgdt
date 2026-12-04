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
6. **the gate's baseline**: the gate's figures, in one sitting or several, each
   at a commit moving no declared path past `47.2`'s readings, the one the gate
   is read against.

**Two neighbours ride along**: the buffer's releasing CPU says whether the
pool's reuse crosses domains, and the gate re-reads `chunk-size`, since a chunk
scanned where it was read may favour another size (D10's reopening). Neither is
a slice unless a reading asks for one.

## Where it lives

- **The instrument** is "Self-measurement"'s ([`concepts.md`](concepts.md)):
  its hook a child of `pgdt-core`'s `instrument/`, called where a chunk is read,
  released and scanned — `pgdt-io`'s sources and pool, `pgdt-dump`'s serial
  loop, `pgdt-mapping`'s pieces, `pgdt-query`'s replay — its joiner a script
  under `scripts/measurement/`.
- **The scheduling state's record** is "The apparatus"'s, beside
  `cpufreq_policy` in `measurement/machine_state.py`.
- **The fix** is placed by its grilling, off `47.2`.

## Facts the fix's grilling inherits

From [`threading.md`](threading.md), "The life of one chunk": a piece's draw
sits between its read and its scan, async, and may park the reader or drop the
read to read it again (D157, D163), so a fused task keeps it between them; the
serial loop scans on the runtime thread, a fused one moving both into one
blocking task; under `sql` a replay's parse may change thread at any `await`;
the gzip frontier already keeps its read on one blocking thread (D126), the
precedent. **The gate's baseline is `47.2`'s**, not the figures'
published ones, which predate P48 and two months of the tree. **`pgdt-xz-seek`'s shape is ours**, a crate of this workspace
([`decisions.md`](decisions.md), "D14"): a fix needing a decode on the caller's
thread or into the caller's buffer changes it there, never bridges it in `pgdt-io`.
`pgdt-io` decodes its `BlockTask`s on its own workers ([`decisions.md`](decisions.md),
"D247"), never through `read_range`'s pool, so `KD221` is not on that path.

## The gate

A full `parallel-scan-throughput` sitting, `scan-throughput-*` and
`chunk-size`, and, the replay being in scope (reading 5), **every figure
timing a query's replay under either runtime**: `dynamic-filter-join` and
`dynamic-filter-topk` under `sql`, `projection-widths`, `predicate-terms`,
`statistics-pruning` and `nested-end-to-end` under `pgdt query`. Both commands
replay through one path, so a fix to it reaches both, and the short legs and
the replay's skips are where a per-piece cost or a reworked draw shows. **No
resident figure**: the ledger charges a buffer whichever thread holds it
([`decisions.md`](decisions.md), "D4"), so the fix moves residency without raising it past the charge, and
those figures are re-taken as they go stale. **Every
timed cell within its range in the baseline (`47.2`) or faster**: a leg's wall,
never a cell derived from walls (a Δ, a per-row cost, a speedup), which has no
range of its own and moves only with a wall the gate holds, and the
warm unstated `COPY` cell within its column's serial row's range, which closes
`KD207`. A cell slower stops the fix; it is not a price recorded. **A gate
whose `llc_balancing` state differs from the baseline's is refused.** **Only P47's
own rows move a figure's declared path between the baseline and the gate**;
anything else that does means the baseline is re-taken first, or the gate
prices it under P47's name (`.claude/skills/evidence/SKILL.md`, "7. A
comparison between two builds decays unless something expires it").

## Slices

1. **The placement instrument**: `pgdt::placement` and its joiner, every
   reader, as "What is read first" states it.
2. **The readings**, no code: the six above, read through `47.1`, and what
   they say of the fix's scope.
3. **The gate's sitting**, as "The gate" states it, closing `KD207`. Run last.

Between `47.2` and `47.3` a grilling off the readings writes the fix's rows —
likely the trait's read on the blocking thread with its implementations, then
the readers moved onto it — allocated `47.4` onward and run before `47.3`:
the gate is the one row the fix cannot change, so it is numbered now and
`KD207` names it.
