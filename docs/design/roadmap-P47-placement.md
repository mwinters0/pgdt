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
through it.

**The readings** (`47.2`), each a `runs/` artifact its notes cite:

1. the unconfined baseline, per chunk, where the profile read only per window;
2. an equal-CPU control: six CPUs across two L3s without SMT against six in
   one L3 with it, separating the domain count from the CPU count;
3. the kernel's cache-aware scheduling off and on (`llc_balancing`), saying
   what gathers threads over a pass, if anything;
4. a throwaway fused-read prototype over the local source, read unconfined,
   kept as a patch and a reading and never in the tree;
5. a query's replay, which says whether the fix reaches the query path.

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
- **The fix** is placed by its grilling, off `47.2`.

## Facts the fix's grilling inherits

From [`threading.md`](threading.md), "The life of one chunk": a piece's draw
sits between its read and its scan, async, and may park the reader or drop the
read to read it again (D157, D163), so a fused task keeps it between them; the
serial loop scans on the runtime thread, a fused one moving both into one
blocking task; under `sql` a replay's parse may change thread at any `await`;
the gzip frontier already keeps its read on one blocking thread (D126), the
precedent. **The gate's current sittings** are `runs/measure-20261201T062831/`,
the unstated row's, and `runs/measure-20261201T202707/`, `cold-hdd-parallel`'s
and the first stating the margin's judgement. **`pgdt-xz-seek`'s shape is ours**, a crate of this workspace
([`decisions.md`](decisions.md), "D14"): a fix needing a decode on the caller's
thread or into the caller's buffer changes it there, never bridges it in `pgdt-io`.
`pgdt-io` decodes its `BlockTask`s on its own workers ([`decisions.md`](decisions.md),
"D247"), never through `read_range`'s pool, so `KD221` is not on that path.

## The gate

A full `parallel-scan-throughput` sitting, `scan-throughput-*` and
`chunk-size`, the provider's figures too where the replay is in scope. **Every
cell within its current range or faster**, and the warm unstated `COPY` cell
within its column's serial row's range, which closes `KD207`. A cell slower
stops the fix; it is not a price recorded.

## Slices

1. **The placement instrument**: `pgdt::placement` and its joiner, every
   reader, as "What is read first" states it.
2. **The readings**, no code: the five above, read through `47.1`, and what
   they say of the fix's scope.

Then a grilling off `47.2` writes the fix's rows — likely the trait's read on
the blocking thread with its implementations, then the readers moved onto it —
and the gate's sitting last.
