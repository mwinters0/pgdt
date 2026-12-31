# Threading

**The why behind the threading entries of the decision register's what**: a
living architecture-decision record for where `pgdt`'s work runs — the forces
a threading decision answers, the hardware and kernel mechanism beneath them,
the alternatives weighed, the consequences, and what is still open. **A
decision is cited here, never restated**: its `D<k>` entry in
[`decisions.md`](decisions.md) says what was chosen, what was rejected and
what reopens it. **No number is stated here**: a figure is
[`measurements.md`](measurements.md)'s, an instrument reading a `runs/`
artifact's, both cited.

**Not a register of where a decision is implemented.** The code says that,
in its rustdoc and its `D<k>` citations, and [`concepts.md`](concepts.md)
says which module holds what; a site named here is an example, never a
complete list. A new site implementing a decision already here earns no edit;
a new threading decision, or a changed reason for one, earns a section or a
rewrite of the one it changes, written as what is.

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
  ([`decisions.md`](decisions.md), "D126"; `crates/pgdt-io/src/kept.rs`). An
  idle thread exits only once it has waited out tokio's keep-alive
  (`Builder::thread_keep_alive`); while tasks keep arriving the rotation
  reaches every thread first, so a pool grown at a wider width keeps its
  threads through a step down. Threads are therefore created where a pass
  first dispatches more blocking tasks at once than it has idle threads: at
  its opening and as its width grows.
- **How many at once is the width.** A local plain file recommends a ceiling
  ([`decisions.md`](decisions.md), "D2"), which a mapping pass climbs to from
  one, keeping a wider width only past the probe's margin
  ([`decisions.md`](decisions.md), "D201", "D202"); a query's replay takes one.
  A compressed one still being indexed recommends one too, no wider than its
  length can feed, where its rows are gathered or checked, and a reader is
  seated for each parcel its pass has ready.
  A reader parked above the width holds no read and runs nothing
  ([`decisions.md`](decisions.md), "D162", "D163").
- **Two places keep a thread on purpose**: a local first pass, gzip's, lz4's or zstd's, runs its
  frontier for an async read on one kept `spawn_blocking` so its decode state
  stays on one thread ([`decisions.md`](decisions.md), "D126"), and for a
  synchronous one on the caller's thread ([`decisions.md`](decisions.md),
  "D280"), or decodes ahead of its readers on the kept one where they gather
  or check the rows ([`decisions.md`](decisions.md), "D295"), several of them
  beside its frontier, their leader waiting on no thread for where it
  cuts next ([`decisions.md`](decisions.md), "D345"), a gzip one's
  speculative decodes on the pool beside it
  ([`decisions.md`](decisions.md), "D117"), in the threads its readers scanning at
  each moment leave of the count ([`decisions.md`](decisions.md), "D346"); and a mapping pass's readers read
  and scan each chunk on one kept for the reader's life
  ([`decisions.md`](decisions.md), "D281"): a piece on a worker, a `COPY`
  block's or an `INSERT` run's, and the serial loop, the pieces of a run its
  leader reads alone among its jobs; so does each sub-stream of a query's
  replay, a back-fill's serial re-read of a `COPY` block or an `INSERT`
  run, and the preamble scan: no reader reads a chunk on the runtime but
  from a source declining the synchronous read.

## The life of one chunk

A chunk is a pooled buffer. **Every reader writes and scans it on one
thread it keeps**, but where its source declines the synchronous read. The
shapes that takes:

- **A mapping pass's piece on a worker**, a `COPY` block's or an `INSERT`
  run's: the read, the measure of what its draw will charge and the scan on
  the thread the piece keeps, the scan reading the next chunk where its
  events run out and drawing for it there, one job running on across each
  chunk whose draw waits on nothing; a draw that waits, parks or gives up
  ends the job and is awaited on the runtime thread, what a wait dropped read
  again on the kept thread ([`decisions.md`](decisions.md), "D281"); a run
  piece's cut-line search reads there too, its match on the runtime thread. A source declining the
  synchronous read is read on the runtime thread, and the rest kept.
- **The serial loop** takes the same shape, its scan cut into jobs where it
  awaits: a block's or a run's offer to the interior split, a block's close
  and its save, each on the runtime thread between them, the events left of
  the chunk taken up again in the next job, and the job they run out in
  reading the next chunk and running on as a piece's does, where the file's
  end is known. The pieces of a run its leader
  reads alone, until a tuple has opened its recorder
  ([`decisions.md`](decisions.md), "D199"), are jobs on its thread.
- **A back-fill's serial re-read**, a `COPY` block's where the interior
  split declines and every `INSERT` run's, takes the piece's shape on the
  thread it keeps. Its scan awaits nowhere mid-chunk.
- **The preamble scan**, which draws nothing, reads each chunk in the job
  the last ran out in and scans it in a job of its own, its caller's state
  and what it hands each event to going to the thread with the scan. Its
  comment recount and `attach_text` read no scanner chunk and stay on the
  runtime thread.
- **A local compressed source** decodes on the thread its read runs on, or
  hands out a slice of a retained parcel another thread decoded, copying only
  a read straddling two; a fetched one decodes on a blocking thread of its
  own ([`decisions.md`](decisions.md), "D15"). A local first pass's
  frontier runs on the read's thread, and with a gzip one's tasks run ahead
  copies their plaintext into the read's buffer, so the buffer is written
  where it is scanned and the crossing moves into that sequential copy.
  Where the frontier runs ahead of its readers instead, they are handed the
  parcels it filed, and the crossing is their line search's
  ([`decisions.md`](decisions.md), "D295"). The chunk then
  goes where its caller's path sends it.
- **A query's replay** takes the serial loop's shape under either runtime,
  `pgdt query`'s or `sql`'s ([`decisions.md`](decisions.md), "D52"): its scan
  cut into jobs at each batch it yields, the batch flushed on its thread and
  emitted from the runtime thread polling the sub-stream, which draws again
  there what the batch's rows still hold. A segment's first-row search and an
  `INSERT` run's checkpoint head, each once a segment and neither a chunk the
  scanner reads, stay on the runtime thread, as do a segment's entry and the
  batch's publishing.
- **A fetched source**'s body arrives on the runtime thread. Its first pass's
  decode ahead of its readers is a task there, each step of it on a blocking
  thread and each fetch between two on none ([`decisions.md`](decisions.md), "D295").

**Within a piece the read and the scan are strictly sequential.** A piece
reads a chunk, draws for it and scans it, and reads the next only once the
last one's events have run out, one read alive at a time
([`decisions.md`](decisions.md), "D5"); there is no readahead to overlap
([`decisions.md`](decisions.md), "D10"). A read run on the scanning thread
therefore changes no I/O order and no concurrency: the pieces in flight are
still the width. **What it keeps is the draw between them**: it is async,
and may park the reader, dropping the chunk and reading it again once
admitted, or have it give up a line, read again from the source ([`decisions.md`](decisions.md), "D157",
"D158", "D163"), so a draw that would wait ends the job and is awaited on
the runtime.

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

## What the placement profile read

`pgdt parse` over the warm `control` input as `parallel-scan-throughput`'s
plain `parse` leg runs it, at `--jobs 1`, `2`, `4` and stating none, each in
`perf record -k mono --sample-cpu` of user cycles at `ac82d522`, and the same
runs inside `taskset` on the CPUs sharing one L3: `runs/p8.23-placement/`,
`summary.txt` its numbers and `placement.py` joining each sample to its probe
window. A profile is read for proportions; none of it is a figure.

- **A slow probe window is the line search's first pass over its chunks**,
  paying several times its settled cycles a byte while every other frame
  stays put, in windows whose user samples span several L3 domains: at a
  pass's opening at every width, and after a width change. The stretch runs
  to dozens of windows here, past a span, and a stated `--jobs 2`, which
  never changes width, opens slow too. One thread reading and scanning a
  chunk shortens it to a climbing step's first window, which the climb sets
  aside ([`decisions.md`](decisions.md), "D281", "D202").
- **Confined to one L3 domain's CPUs, none of it appears**, and `--jobs 1`
  reads alike confined or not.
- **A window's fold is not the cost of a pass at one**: confined, windows at
  one, fold and all, read at the serial rate. The plain warm column's stop
  by two was this placement
  ([`measurements.md`](measurements.md), "What a second scan worker buys, and
  where the plain path stops"); one thread reading and scanning a chunk
  removed it ([`decisions.md`](decisions.md), "D281").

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
  exceeds what the domain is judged to hold. The kernel the placement profile
  ran on has it built and enabled. *Unverified*: whether `pgdt` passes its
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

- **(a) One thread reads and scans a chunk** ([`decisions.md`](decisions.md),
  "D281"): a reader keeps one blocking thread for its life on a runtime, every synchronous
  stretch of its reading and scanning a job on it, a draw that waits on nothing among them,
  and every await on the runtime between jobs. It is the shape the gzip
  frontier already takes ([`decisions.md`](decisions.md), "D126") and D52's fused worker carried
  down to the thread. It is topology-agnostic, removing the crossing on any
  machine and costing nothing where there is one L3. The kept thread reads
  through the trait's optional synchronous read, the body the local sources'
  async reads run on a blocking thread, a gzip first pass's included, which a
  fetched source declines, keeping the async path
  ([`decisions.md`](decisions.md), "D280"). The draw stays between the read
  and the scan (above). **Every `ChunkedScanner` reader takes it**, the
  preamble scan's and a back-fill's among them, so the scanner has one read
  path: a reader left on the runtime keeps a second for the next reader to
  pick the wrong one of. Rejected beside it: spinning the kept thread before
  it parks, a timing knob as (b) is. A reader new to it proves one thread
  twice, by a test pinning its jobs to its kept thread and by a
  `--placement-recipe` run reading every chunk it takes off a local source
  written and scanned by one thread, the run being where parks, re-reads and
  the scheduler act. Beside the scan's own figures, `backfill-reread` times a
  back-fill's re-read and `held-unit-join` a held unit's join, a draw a line,
  the two readers no scan figure reaches.
- **(b) Affinity from topology discovery.** `sched_setaffinity` over the CPUs
  `/sys/devices/system/cpu/cpu*/cache/index3/shared_cpu_list` groups, or
  `hwlocality`'s view of them. An experiment's arm only: placement is
  structural, nothing shipped pinning a thread or leaning on a scheduler
  setting ([`decisions.md`](decisions.md), "D281"). The threads are the embedder's runtime's: a pinned pool thread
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
  It removes the buffer's own crossing, not the chunk's, and (a) gives it for
  nothing where one thread reuses its buffer; under (a) it is the larger share
  of what still crosses.

## Open questions

The placement readings before and after (a) answered most of this
(`measure.py --placement-recipe`'s runs): a slow window's chunks cross domains far more
often than a settled one's; the domain count is a cause, on equal cores; one
thread reading and scanning removes the slow windows warm; the serial loop's
reader and runtime thread share a domain for nearly every chunk; `sql`'s
replay crosses and `pgdt query`'s barely does. Under (a) a reader's chunks
cross only where its thread moves between read and scan, never at a hand-off,
`sql`'s replay among DataFusion's workers moving most, cache-aware scheduling
off and on climb alike, and the climb's laps cross next to nothing through eight
workers, so the probe reads width, not placement
([`decisions.md`](decisions.md), "D201", "D202"). What stays open:

- **Why does a climbing step's first lap read slow?** On a `COPY` block
  it still does, its chunks hardly crossing, where a step back down does
  not. Unattributed: the new readers' first reads and their buffers' first
  touch are candidates. The climb sets it aside, as it does a block's
  opening lap, whatever its cause ([`decisions.md`](decisions.md),
  "D202").
- **What does the domain count cost besides the chunk?** Two cores across two
  domains still read slower than two in one at a stated two, their chunks
  hardly crossing; the pool's reuse, neighbour (g), is a candidate.
