# Threading

Where `pgdt`'s work runs: which thread reads a chunk, which scans it, what
decides the CPU each one is on, and what that costs on hardware whose
last-level cache is split. **A decision is cited here, never restated**: its
`D<k>` entry in [`decisions.md`](decisions.md) says what was chosen, why, what
was rejected and what reopens it, and this document carries what an entry
cannot fit — the threading model across modules, the mechanism of the
hardware and the kernel beneath it, and the reasoning that ties a threading
entry to them. **No number is stated here**: a figure is
[`measurements.md`](measurements.md)'s, an instrument reading a `runs/`
artifact's, both cited. How our own code does a thing is its rustdoc's; this
names the item.

## Who makes threads, and how many

- **The library spawns no thread of its own.** Its work is `spawn_blocking` on
  whatever tokio runtime polls it, and it imposes no flavour
  ([`decisions.md`](decisions.md), "D12"); concurrency is opt-in, `Serial` the
  default ([`decisions.md`](decisions.md), "D1"). `pgdt`'s `parse`, `info` and
  `query` run a `current_thread` runtime (`crates/pgdt/src/main.rs`,
  `commands`), so their one runtime thread polls every async half and the
  blocking pool carries the rest; `sql` runs DataFusion's CLI under its own
  multi-thread runtime (`crates/datafusion-cli-pgdump/src/lib.rs`).
- **The blocking pool is tokio's.** A `spawn_blocking` with no idle thread
  starts one; otherwise it wakes one idle thread on the pool's condvar, in
  `pgdt`'s build the one idle longest, so tasks rotate over every idle thread
  rather than returning to the one that last ran
  ([`decisions.md`](decisions.md), "D126";
  `crates/pgdt-io/src/source/compressed/deflate/first_pass/kept.rs`). An idle
  thread exits only once it has waited out tokio's keep-alive
  (`Builder::thread_keep_alive`); while tasks keep arriving the rotation
  reaches every thread first, so a pool grown at a wider width keeps its
  threads through a step down. Threads are therefore created where a pass
  first dispatches more blocking tasks at once than it has idle threads: at
  its opening and as its width grows.
- **How many at once is the width.** A local plain file recommends a ceiling
  ([`decisions.md`](decisions.md), "D2"), which a mapping pass climbs to from
  one, keeping a wider width only past the probe's margin
  ([`decisions.md`](decisions.md), "D201", "D202"); a query's replay takes one.
  A reader parked above the width holds no read and runs nothing
  ([`decisions.md`](decisions.md), "D162", "D163").
- **One place keeps a thread on purpose**: a local gzip first pass runs its
  frontier on one kept `spawn_blocking` so its decode state stays on one core
  ([`decisions.md`](decisions.md), "D126"), its speculative decodes on the
  pool beside it ([`decisions.md`](decisions.md), "D117").

## The life of one chunk

A chunk is a pooled buffer of `SCAN_CHUNK_DEFAULT_SIZE_BYTES`
(`crates/pgdt-io/src/source.rs`) unless a caller says otherwise. On every path
below, **the thread that writes it and the thread that scans it are chosen
independently**.

| Path | Writes the chunk | Between | Scans it |
|---|---|---|---|
| Serial loop: `forward.rs`'s loop over `ChunkedScanner::next_chunk_folding` | a blocking thread, `LocalFileSource::read_range`'s `read_exact_at` into a buffer from `source/pool.rs` | the runtime thread: bound check and draw (`read_drawn`) | the runtime thread |
| Mapping pass, a `COPY` piece: `interior.rs`'s `scan_partition` | a blocking thread, as above | the runtime thread: `passes_bound`, `draw_absorbing` | a second `spawn_blocking`, `scan_read` |
| Mapping pass, an `INSERT` run's piece: `interior/run.rs`'s `record_piece` | a blocking thread, as above | the runtime thread: `ChunkedRunPiece::read_chunk` | a second `spawn_blocking`, `record_chunk`; a piece read alone (`read_alone`) scans on the runtime thread |
| A local compressed source: `CompressedFileSource::read_range` | one `spawn_blocking` decoding the read, or copying it out of a retained block another thread may have decoded ([`decisions.md`](decisions.md), "D15") | as its caller's path | as its caller's path |
| Query replay: `pgdt-query`'s `stream/replay.rs` | a blocking thread, as above | the polling thread: `next_chunk_folding`'s draw | whichever thread polls the sub-stream ([`decisions.md`](decisions.md), "D52"): `pgdt query`'s runtime thread, or one of `sql`'s workers, which can change at any `await` |
| A fetched source: `RemoteSource::read_range` | the runtime thread, as the body arrives | — | as its caller's path |

So the serial loop involves two threads, and a piece three: the reader, the
runtime thread, which reads the chunk's head while its carry holds a line
(`ChunkCarry::passes_bound`, `holding`), and the scanner.

**Within a piece the read and the scan are already strictly sequential.**
`scan_partition` and `record_piece` each await the read, then the draw, then
the scan's join, before the next read is issued, one read alive at a time
([`decisions.md`](decisions.md), "D5"); there is no readahead to overlap
([`decisions.md`](decisions.md), "D10"). A read run on the scanning thread
would therefore change no I/O order and no concurrency: the pieces in flight
are still the width. **What it must keep is the draw between them**: it is
async, and may park the reader or have it give up a line, dropping the chunk
and reading it again once admitted ([`decisions.md`](decisions.md), "D157",
"D158", "D163"), so a read and its scan fused into one task keep the draw's
place between them.

## Why placement costs on split-L3 hardware

Some CPUs split their last-level cache into several domains, each shared by a
subset of cores: AMD's chiplet parts (one L3 per core complex), multi-socket
machines, and parts whose cores sit in clusters with a cache of their own. The
reference machine is one: [`measurements.md`](measurements.md), "The
apparatus" names its L3 groups and rejects pinning a leg to one as apparatus.

- **A copy leaves its destination in the copier's caches.** `pread` copies
  from the page cache in the kernel, on the calling thread's CPU; a decoder
  writes its plaintext on its own. Either way the chunk's lines end the read
  modified in that core's L2 and its domain's L3.
- **A scan in the same domain finds them within the domain; a scan in
  another domain does not.** Each line then crosses the interconnect from the
  writer's domain, or comes from memory once written back. The line search
  (`memchr`) is the scan's streaming pass over every byte, and the frame the
  reading finds paying.
- **The chunk is sized where this bites.** It is of the order of one core's
  L2 and a small fraction of one domain's L3, so a chunk written in one domain
  is largely still in that domain's caches when it is scanned, and a scan
  beside its read finds it there. A chunk far larger than a domain's L3
  would have left the cache before its scan on either placement.
- **On a part with one shared L3** — most monolithic client CPUs — none of
  this applies, which is why a remedy has to cost nothing there.
- **The pool's buffers carry their own placement**: a buffer's previous lines
  sit in the caches of whichever thread last scanned it, and the next read's
  writes take them back. Secondary beside the chunk itself.

## What 8.23 read

The reading and its classifier are `runs/p8.23-placement/` (`summary.txt` its
numbers, `placement.py` the join); the account is
[`roadmap-P8.23-placement-notes.md`](roadmap-P8.23-placement-notes.md), "What
it found".

- **A slow probe window is the line search's first pass over its chunks**,
  paying several times its settled cycles a byte while every other frame
  stays put, in windows whose user samples span several L3 domains: at a
  pass's opening at every width, and after a width change.
- **Confined to one L3 domain's CPUs, none of it appears**, and `--jobs 1`
  reads alike confined or not.
- **A window's fold is not the cost of a pass at one**: confined, windows at
  one, fold and all, read at the serial rate
  ([`roadmap-P8.23-placement-notes.md`](roadmap-P8.23-placement-notes.md),
  "What it refutes"). `KD207` states the placement
  ([`../status/deficiencies.md`](../status/deficiencies.md), `KD207`), and
  the plain warm column's stop by two is attributed to it
  ([`measurements.md`](measurements.md), "What a second scan worker buys, and
  where the plain path stops").

**What it does not show.**

- **The reading thread is unobserved.** The copy is kernel time, which a
  profile at `perf_event_paranoid` 2 does not sample
  ([`measurements.md`](measurements.md), "What an instrument can see, and what
  only a sitting can"). A window is classed by where its *user* samples fell
  — the runtime thread's and the scanners' — so "several domains" says those
  threads spanned them, not that one chunk's reader and scanner did.
- **The confinement is not a clean control.** It changed the CPU count with
  the domain count, so a stated-none parse climbs to a different ceiling
  ([`runtime-invariants.md`](runtime-invariants.md), "RT7"), and it put SMT
  siblings to work together where unconfined threads had idle cores to
  spread over.
- **It is a profile, not a figure**: proportions, no reps, no quiet-machine
  witness.

## How the kernel places threads

**What follows is read from mainline Linux's `kernel/sched/fair.c`, not at the
reference kernel's version, and none of it is yet observed on `pgdt`'s
threads.** It is the hypothesis the open checks below test.

- **A new thread is placed by fork-time balancing**:
  `select_task_rq_fair` takes the widest domain carrying `SD_BALANCE_FORK`
  and `sched_balance_find_dst_cpu` descends to its idlest group. On an idle
  machine with several L3 domains that tends to be a domain other than the
  spawner's. *Unverified*: which domains carry the flag on the reference
  kernel, readable under debugfs's `sched/domains` once `sched/verbose` is
  set.
- **A woken thread tends to stay where it last ran.** A futex wake, which is
  how the pool's condvar wakes a thread, is not `WF_SYNC`; with the waker's
  CPU busy and the wakee's last CPU idle, `wake_affine_idle` answers the
  wakee's last CPU, and `select_idle_sibling` searches that CPU's L3 domain.
  So on an idle machine the wake path holds a thread in its domain rather
  than pulling it toward its waker.
- **What moves a thread between domains is load balancing**: the periodic
  balancer spreading runnable threads toward idle groups, and **cache-aware
  scheduling** (`CONFIG_SCHED_CACHE`, mainline, tuned under debugfs's
  `sched/llc_balancing/`: `enabled`, `aggr_tolerance`, `epoch_period`,
  `epoch_affinity_timeout`, `imb_pct`, `overaggr_pct`). The latter gives a
  process a preferred L3 domain from its threads' decayed occupancy, epoch
  by epoch and with hysteresis, and migrates its threads toward it in load
  balancing, standing aside where the process's footprint or thread count
  exceeds what the domain is judged to hold. The kernel the 8.23 reading ran
  on has it built and enabled. *Unverified*: whether `pgdt` passes its
  footprint and thread-count checks, and whether it acted during the
  reading.
- **Put together, the hypothesis**: the pool's rotation hands one chunk's read
  and scan to different threads by construction; threads created at a pass's
  opening or a width's growth land spread over domains; waking keeps them
  there; and a slow stretch that settles after dozens of windows is load
  balancing or cache-aware aggregation gathering them over epochs.
  Consistent with the reading; not shown by it.
- **No scheduler knob is relied on**, for correctness or for the shipped
  default: users' kernels differ in version, configuration and tuning, and an
  embedder's process is theirs to tune, not ours.

## Controlling placement

- **(a) One thread reads and scans a chunk.** P47's direction, settled in
  its grilling and not yet a `D<k>`; how each reader and the trait take it is
  open ([`roadmap.md`](roadmap.md), "P47 — A chunk scanned where it was
  read"). It is the shape the gzip frontier already takes
  ([`decisions.md`](decisions.md), "D126") and D52's fused worker carried
  down to the thread: a piece's blocking task runs the positioned read itself
  and scans what it read, and the serial loop's read and scan share one
  blocking task likewise, its runtime thread left to poll. It is
  topology-agnostic, removing the crossing on any machine and costing
  nothing where there is one L3. It needs a synchronous read on
  the blocking thread, which `ByteRangeSource`'s boxed async read does not
  offer ([`decisions.md`](decisions.md), "D6"), so it reaches the trait: the
  local and compressed sources already read synchronously inside their own
  `spawn_blocking`, and a fetched source keeps the async path; a decode on
  the caller's thread may reach `xz-seek`, changed in its own repository and
  never under `vendor/`. The draw stays between the read and the scan
  (above).
- **(b) Affinity from topology discovery.** `sched_setaffinity` over the CPUs
  `/sys/devices/system/cpu/cpu*/cache/index3/shared_cpu_list` groups, or
  `hwlocality`'s view of them. An experiment's arm only: placement is
  structural, nothing shipped pinning a thread or leaning on a scheduler
  setting ([`roadmap.md`](roadmap.md), "P47 — A chunk scanned where it was
  read"). The threads are the embedder's runtime's: a pinned pool thread
  outlives our task and
  binds whatever blocking work runs on it next, which no flavour-neutral
  library may impose ([`decisions.md`](decisions.md), "D1", "D12"), and
  pinning is the operator's ([`decisions.md`](decisions.md), "D126"). Reading
  topology is not pinning; the core count already reads sysfs
  ([`runtime-invariants.md`](runtime-invariants.md), "RT27"), and a decision
  reading cache domains would earn an invariant of its own.
- **(c) A pool of our own per cache domain.** Rejected
  ([`decisions.md`](decisions.md), "D12").
- **(d) The kernel's cache-aware scheduling.** An experiment's arm, not a
  remedy: present or absent, enabled or not, per kernel.
- **(e) Scheduling policy and utilisation clamps** (`SCHED_BATCH`,
  `sched_setattr`'s `uclamp`). Neither chooses a cache domain: one changes
  wakeup preemption, the other frequency and capacity selection. Not useful
  here.
- **(f) mmap.** Refused ([`decisions.md`](decisions.md), "D10"), for reasons
  placement does not touch.
- **(g) A pool returning a buffer to the thread that last used it.**
  Secondary: it removes the buffer's own crossing, not the chunk's, and (a)
  gives it for nothing where one thread reuses its buffer.

## Open questions

P47's evidence slices are cut to answer these
([`roadmap.md`](roadmap.md), "P47 — A chunk scanned where it was read");
STATUS holds when.

- **Do a slow window's chunks cross domains, chunk by chunk?** A per-chunk
  record, under the `introspect` feature, of the CPU each chunk's read ran on
  and the CPU its scan ran on, joined to the probe's windows: the reading
  thread made observable rather than inferred
  ([`roadmap.md`](roadmap.md), "Attribution is introspective; only the gate is
  blind").
- **Is it the domain count, or the CPU count and SMT?** A control holding the
  CPUs equal across one domain and two: the same count once inside one domain
  with SMT siblings, once spread over two without, and where the part allows,
  the same physical cores without SMT in both arms.
- **What does cache-aware scheduling do to it?** The same runs with
  `sched/llc_balancing/enabled` off and on.
- **Does one thread reading and scanning remove it unconfined?** A throwaway
  prototype of (a), read unconfined against the confined runs, before the
  trait is changed for it.
- **Does the probe measure placement rather than width?** The climb reads one
  and two inside the slow stretch at a pass's opening, and the margin was read
  off windows carrying the same placement
  ([`decisions.md`](decisions.md), "D201", "D202"), so a rung kept or refused
  may be a scheduler transient's.
- **Do the serial loop's reader and runtime thread share a domain, and
  why**, `--jobs 1` reading alike confined or not where a piece's reader and
  scanner do not? The per-chunk record reads the serial loop too.
- **Does a replay pay it?** Under `sql` a sub-stream's parse runs on a
  multi-thread runtime's workers, whose placement nothing here has read.
