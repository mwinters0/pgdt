# P18.7 — the thread ahead, built as the first-pass figure's leg: notes

What `18.7.1` inherits from building a serial pass's frontier decoding ahead of
its reader ([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md),
"Which thread a serial pass decodes on"). Nothing is decided: the figure ships
one of the two decodes and removes the other, and writes the `D<k>`.

## What landed

- **`Lead`**, `pgdt-io`'s `source/compressed/first_pass/lead.rs`: one
  `spawn_blocking` thread stepping the frontier under the pass's lock a chunk
  at a time — the hinted read size, at most a third of the lead — into a queue it
  fills to one unit (the pass's spacing) and then waits on. A read the queue
  covers is answered from it, a slice where one chunk holds it, a copy across
  two; every other read is the shell's as before. The thread holds the pass by
  a `Weak` between chunks, so the last holder's drop stops it, as do the
  frontier meeting the end (handing over as a read would), failing, the run's
  cancellation, and its runtime shutting down (a parked task's guard, `Kept`'s
  pattern, RT28).
- **Where it runs**: a local file's pass whose `Sizing::leads` is set, from the
  first read whose announced parallelism affords a second worker at the
  lead's charge — `task_bytes`, one unit — as a gzip task is afforded (D124).
  `default_workers` recommends two cores and `default_worker_memory` charges
  each worker the larger of the pass and the lead. A fetched pass never leads.
  The started line says "decoding ahead of its scan on one thread".
- **`first-pass-lead`**, a feature of `pgdt-io` and `pgdt`, sets
  `LEADS` for the zstd and lz4 passes; `pgdt --version` prints
  ` (first pass: lead)` on it, and `check.py` lints it. The mechanism is
  compiled into every build and its tests (`first_pass/lead/tests.rs`) turn it
  on with `FirstPass::leading`, so the shipped suite runs them.
- **`Shared::decode_into`**, the decode loop `pull` ran inline, drawn out for
  the lead's steps; introspect's `heard_filled` takes no `Served`.

## What `18.7.1` inherits

- **The leg is built and named**:
  `release.py build --features first-pass-lead`, its own target dir under
  `PGDT_MEASURE_ALLOC_BUILD_ROOT/image/first-pass-lead`, as `gzip-1mib-chunks`'
  leg is; `ensure_lead_binary` builds it for `first-pass-thread`
  ([`roadmap-P18.7.1-first-pass-figure-notes.md`](roadmap-P18.7.1-first-pass-figure-notes.md)).
- **The comparison holds at two or more workers only**: at one the lead never
  starts, so a `--jobs 1` row reads the same decode on both builds.
- **A `long` frame's lead is its unit, about 1.5 GiB**, so under an allowance
  that cannot afford it the pass reads serially on either build.
- **A lead's decodes are unpooled and unheard by `introspect`'s placement**:
  its chunks are `Vec`s the lead's charge bills, not the pass's pool's.
- **The leg's scan is the serial one's**: parsed from a `zstd -3` and an
  `lz4` copy of `control` at four jobs and at one, the leg wrote byte-identical
  caches (`runs/p18.7-lead-probe/result.txt`), a hand check and no figure.
- **Between the pass's completion and the scan's end a zstd parse lingers**
  several times longer than an lz4 one, on both counts
  (`runs/p18.7-lead-probe/parse-*.log`'s timestamps): unattributed, and in
  whatever a figure timing the whole `parse` reads, on both legs alike.
- **Removing the loser**: the lead is `lead.rs`, `Sizing::leads`, the
  shell's `leads`, `lead_from`, `lead_step` and `cancelled` and its `leads`
  arms (`read_pulled`, `read_up_to`, `ahead_tasks`, `announce`,
  `default_workers`, `default_worker_memory`, `Drop`), the feature
  and its marker; shipping it makes `leads` the zstd and lz4 passes' constant.

## Negative results

- **A read longer than the lead less two chunks never reads the queue**: no
  queue of one unit can cover it, so it falls to the shell's read, behind a
  frontier the thread has moved on: a decode from its unit's checkpoint where
  the shipped pass decodes it at the frontier. A scan's reads are its chunk,
  1 MiB by default.
- **The queue outlives the hand-over**: an async read skips its delegation to
  the indexed source while a lead exists, or a scan's last reads would decode
  their units a second time once the thread, ahead of them, had met the end.
