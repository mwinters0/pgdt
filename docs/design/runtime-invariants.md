# Runtime-environment invariants we rely on

Every entry is a property of the environment the process is *given* — the
kernel's cgroup interface, and the standard library's reading of it — that some
design decision treats as guaranteed. Each records what the invariant is, the
source that proves it, the versions it was verified against, and how to
re-verify it.

**This is [`postgres-invariants.md`](postgres-invariants.md)'s sibling, and it
exists for the same reason**: a kernel release, a container runtime, or a
toolchain bump can quietly invalidate one of these, and the resulting bug
surfaces as a process that sized itself wrongly rather than as an error — an OOM
kill under an orchestrator, or a scan that took a fifth of the machine it was
given. The trigger to walk this file is therefore an upgrade of any of these, each
with its own entries: a **kernel major**, a **container-runtime upgrade**, a **Rust
toolchain bump** (`RT7`, `RT11`, `RT12`, `RT24`'s `temp_dir` and `RT37`'s `try_lock`, whose behaviour is `std`'s), a **glibc
release** — the host's or the figures' image's (`RT10` only) — a **bash
release** (`RT20`), an **arrow or DataFusion upgrade** (`RT21`, `RT22`, `RT25`, `RT39`), a
**zlib-rs upgrade** (`RT23`, `RT26`), a **`libz-sys` upgrade** (`RT26`), a **`zstd-sys` upgrade** (`RT31`, `RT33`, `RT34`, `RT36`), a **`zeekstd` upgrade** or a new seekable-format version (`RT35`), an **`lz4_flex` upgrade** (`RT32`), a **tempfile upgrade** (`RT24`), a **tokio upgrade** (`RT28`), and an
**`object_store` upgrade** (`RT13`–`RT18`, whose behaviour is that crate's and
whose re-verification is a test run against the oracle rather than a container;
`crates/pgdt/tests/http_conformance.rs` reads the same claims against a real origin
wherever one is offered — [`../../CONTRIBUTING.md`](../../CONTRIBUTING.md),
"Building and testing").

**It is named for the runtime environment rather than for Linux or for
cgroups.** The mechanism these entries serve — a process discovering its own
allocation — has an answer on a machine with no container runtime and on an
operating system with no cgroups, and that answer belongs in the same file as
this one. Naming the file after the evidence it happens to hold today would send
the next such entry somewhere else.

**Identifiers are `RT<n>`**, allocated on discovery and never reused, for the
reason every register here numbers its entries: an entry gets cited, and a
citation that renumbers is a citation that lies. Two letters rather than one is
`docs/process.md`'s advice under "Known deficiencies", and here it is not
merely advice — `R<n>` is already spoken for in this tree by `pgdt-xz-seek`'s
requirements ([`historical/xz-seek-initial.md`](historical/xz-seek-initial.md)).

**`RT1`–`RT39` are allocated**, and nothing at or below `RT39` is reused.

**The `Re-verify` field is a container invocation, not a citation.** Reading the
kernel source proves what the kernel *does*; what a decision here rests on is
that the value a deployment asks for is the value this process reads back, and
only a run establishes that. That is the same ritual `postgres-invariants.md`
runs across six server images, and an entry without one is an entry nobody
checks. Where a claim cannot be produced on this machine — `RT4`, which needs a
host booted onto the v1 hierarchy — the entry says so in `Verified against`
rather than quietly resting on source alone.

Kernel line numbers and quotations below are from **v7.1** and are a starting
point, not an anchor — grep for the quoted code instead.

**A citation here is a repo-relative path against a stated version, and that is
the whole of it.** `mm/memcontrol-v1.c` at v7.1 names one file unambiguously
wherever that tree happens to live, so how you obtain it is not part of the
citation and no entry below names a location. Today the convenient way is
`https://raw.githubusercontent.com/torvalds/linux/v7.1/<path>`; a local checkout
serves identically.

**`RT7` is the exception worth naming, because its source is not Linux and
ships with the thing it is an invariant about.** `library/std/…` resolves under
rustup's `rust-src` component, at
`$(rustc --print sysroot)/lib/rustlib/src/rust/` — which means it is version-locked
to the toolchain whose behaviour `RT7` claims, and a toolchain bump moves the
file and the claim together. The component is **optional**: a walk that finds
the path missing should `rustup component add rust-src` rather than conclude the
file moved.

*Rejected: a local Linux checkout per kernel major, named by a variable
as `postgres-invariants.md`'s checkouts are.* The sibling
needs its tree because its walk **is** the grep — 47 entries whose `Re-verify`
greps `src/bin/pg_dump/`, none of which can run without it. This register's walk
is seven *runs*, and its source proves the mechanism rather than checking the
claim, so a tree would be opened only when a run came back unexpected: a
diagnostic moment, with a known file to fetch and no hurry. Against that, a
worktree-per-tag convention costs a full clone of Linux on every kernel major,
which is the register's own walk trigger. The citations above are unaffected
either way — they name a path and a tag, not a location — so this judgement is
reversible at the cost of the one paragraph you are reading.

Container invocations are written with `docker`, which is this project's
convention for the container runtime; see `CLAUDE.local.md` for what it is on
this machine.

---

## RT1 — `/proc/self/cgroup` locates the process's own cgroup, and `/sys/fs/cgroup` is where it is mounted

**Claim.** A process can find the cgroup directory that governs it by reading
`/proc/self/cgroup` and joining the path it reports onto the cgroup filesystem's
mount point. The file holds one line per hierarchy, each
`<hierarchy-id>:<controllers>:<path>`; the cgroup v2 entry is **always**
`0::<path>`, with an empty controller field. The v2 mount point is
`/sys/fs/cgroup` by convention (`file-hierarchy(7)`), and `/proc/self/mountinfo`
is the authority where it is not.

**Proof.** `proc_cgroup_show()` in `kernel/cgroup/cgroup.c` prints
`root->hierarchy_id`, then a `:`, then the controller names — skipped entirely
for the default hierarchy (`if (root != &cgrp_dfl_root)`) — then a `:`, then the
path. `cgroup_setup_root(&cgrp_dfl_root, 0)` allocates the default root's id
from `cgroup_hierarchy_idr` starting at 0, which is why the v2 line reads `0::`.
`Documentation/admin-guide/cgroup-v2.rst` states it flatly: *"The entry for
cgroup v2 is always in the format `0::$PATH`."*

**Scope limit.** Three parse hazards:

- **The path is namespace-relative.** `proc_cgroup_show()` renders it through
  `cgroup_path_ns_locked(…, current->nsproxy->cgroup_ns)`, so a process inside
  a cgroup namespace sees its cgroupns root as `/`. The runtime mounts that
  same cgroup at `/sys/fs/cgroup`, so the join is correct, but the string is not
  a host path and must never be reported as one. Observed:
  `docker run --memory 512m` gives `0::/`, while the same container with
  `--cgroupns=host` gives
  `0::/system.slice/nerdctl-<id>.scope`.
- **A dead cgroup's path carries a ` (deleted)` suffix**, for a zombie on the
  default hierarchy (`if (cgroup_on_dfl(cgrp) && cgroup_is_dead(cgrp))
  seq_puts(m, " (deleted)\n")`). A reader that joins the raw path onto the mount
  point opens a path that does not exist.
- **Line order is not specified.** Where both hierarchies exist the v2 line may
  come last; observed here as `<n>:name=pgdtprobe:/` above
  `0::/user.slice/…`. Select the line by its shape, never by its position — and
  not by the hierarchy id either, which `idr_alloc_cyclic` hands out cyclically
  and which came back as `1` on one run of the check below and `2` on the next.

**Verified against:** kernel v7.1 (source); Linux 7.1.4-arch1-1, nerdctl 2.3.5 /
containerd v2.3.3, cgroup driver systemd, cgroup version 2 (observed).

**Relied on by:**
[`decisions.md`](decisions.md), "I/O, memory and parallelism" — `discover_memory_limit`
begins here.

**Re-verify.**

```sh
docker run --rm --memory 512m docker.io/library/alpine:3 sh -c \
  'cat /proc/self/cgroup; grep -E " cgroup2? " /proc/self/mountinfo'
docker run --rm --memory 512m --cgroupns=host docker.io/library/alpine:3 cat /proc/self/cgroup
```

The first prints `0::/` and one `cgroup2` mount at `/sys/fs/cgroup`; the second
prints the container's full host path under the same `0::` shape.

---

## RT2 — cgroup v2 `memory.max` is a byte count or the literal string `max`

**Claim.** `<cgroup>/memory.max` on a v2 hierarchy holds either a decimal byte
count or the four bytes `max`, and nothing else. `max` means *no hard limit set
at this level*. A byte count read back is the requested value floored to a whole
page, so it is never larger than what was asked for and is equal whenever the
request was page-aligned. The file exists on a **non-root** cgroup whose parent
has the memory controller enabled in its `cgroup.subtree_control`, and never on
the root.

**Proof.** `seq_puts_memcg_tunable()` in `mm/memcontrol.c` is the whole of the
read side:

```c
if (value == PAGE_COUNTER_MAX)
        seq_puts(m, "max\n");
else
        seq_printf(m, "%llu\n", (u64)value * PAGE_SIZE);
```

The write side is `page_counter_memparse(buf, "max", …)` in `mm/page_counter.c`,
which maps the literal string to `PAGE_COUNTER_MAX` and otherwise stores
`min(bytes / PAGE_SIZE, PAGE_COUNTER_MAX)` — an integer division, which is the
page floor. `Documentation/admin-guide/cgroup-v2.rst`: *"A read-write single
value file which exists on non-root cgroups. The default is `max`. … Memory
usage hard limit."*

**Scope limit.** `max` is a *sentinel for this level*, not a statement that the
process is unlimited — an ancestor may still bind (`RT5`). The floor is
observable: `--memory 100000001b` reads back `99999744`, which is
`floor(100000001 / 4096) × 4096`.

**Verified against:** kernel v7.1 (source); Linux 7.1.4-arch1-1, nerdctl 2.3.5 /
containerd v2.3.3 (observed: `--memory 512m` → `536870912`, exactly 512 MiB;
`--memory 100000001b` → `99999744`; the root cgroup has no `memory.max` file at
all).

**Relied on by:**
[`decisions.md`](decisions.md), "I/O, memory and parallelism".

**Re-verify.**

```sh
docker run --rm --memory 512m       docker.io/library/alpine:3 cat /sys/fs/cgroup/memory.max
docker run --rm --memory 100000001b docker.io/library/alpine:3 cat /sys/fs/cgroup/memory.max
docker run --rm                     docker.io/library/alpine:3 cat /sys/fs/cgroup/memory.max
```

`536870912`, then `99999744`, then `max`.

---

## RT3 — cgroup v2 `memory.high` binds throughput where `memory.max` binds survival

**Claim.** `<cgroup>/memory.high` has exactly `RT2`'s shape — a byte count or
the literal `max`, page-floored, present on non-root cgroups only — and it may
be set **below** `memory.max`. Exceeding it never invokes the OOM killer;
instead the cgroup's processes are throttled and put under heavy reclaim. It is
therefore a limit that binds a scan even though it cannot end one.

**Proof.** `memory_high_show()` in `mm/memcontrol.c` reads through the same
`seq_puts_memcg_tunable()` as `memory.max`, and `memory_high_write()` through
the same `page_counter_memparse(buf, "max", …)`.
`Documentation/admin-guide/cgroup-v2.rst`: *"Memory usage throttle limit. If a
cgroup's usage goes over the high boundary, the processes of the cgroup are
throttled and put under heavy reclaim pressure. Going over the high limit never
invokes the OOM killer."*

**Scope limit.** `memory.high` throttles rather than kills, so a process that
ignores it finishes, slowly: sustained reclaim ends a scan's throughput as
surely as an OOM ends the run (D11). Nothing orders the two files; take the
minimum (`RT5`).

**Verified against:** kernel v7.1 (source); Linux 7.1.4-arch1-1, nerdctl 2.3.5 /
containerd v2.3.3 (observed: `--memory 512m --cgroup-conf
memory.high=268435456` → `memory.max` `536870912`, `memory.high` `268435456`).

**Relied on by:**
[`decisions.md`](decisions.md), "I/O, memory and parallelism" — the discovered limit
being the minimum over every limit that binds.

**Re-verify.**

```sh
docker run --rm --memory 512m --cgroup-conf memory.high=268435456 docker.io/library/alpine:3 \
  sh -c 'echo max=$(cat /sys/fs/cgroup/memory.max) high=$(cat /sys/fs/cgroup/memory.high)'
```

`max=536870912 high=268435456`.

---

## RT4 — cgroup v1 `memory.limit_in_bytes` is always a number, and "unlimited" is a page-size-dependent value near `LONG_MAX`

**Claim.** On a v1 memory hierarchy, `<cgroup>/memory.limit_in_bytes` holds a
decimal byte count and **never** a sentinel string. An unset limit reads as
`PAGE_COUNTER_MAX × PAGE_SIZE`, which on 64-bit with 4 KiB pages is
**9223372036854771712**. The value is page-floored on write exactly as `RT2`'s
is.

**Proof.** The file's `read_u64` is `mem_cgroup_read_u64()` in
`mm/memcontrol-v1.c`, whose `RES_LIMIT` arm is `return (u64)counter->max *
PAGE_SIZE;` — no sentinel branch anywhere on the path. `counter->max` is
initialised to `PAGE_COUNTER_MAX` by `page_counter_init()`, and
`include/linux/page_counter.h` defines that as `LONG_MAX / PAGE_SIZE` on 64-bit
(and `LONG_MAX` on 32-bit). Writes go through the same
`page_counter_memparse()` as `RT2`.

**Scope limit.** **Do not test for equality with a constant.** The unset value
is a function of `PAGE_SIZE` and of `BITS_PER_LONG`: 9223372036854771712 at 4
KiB pages, 9223372036854759424 at 16 KiB, 9223372036854710272 at 64 KiB
(arm64's `CONFIG_ARM64_64K_PAGES`), and 8796093018112 on a 32-bit kernel. Read
it as a **threshold** — a value at or above what the machine could possibly have
is "no limit" — which is correct at every page size and on both word widths.

**Verified against:** kernel v7.1 (source) only. **Not observed here**: this
machine runs a pure v2 unified hierarchy, and the memory controller lives in
exactly one hierarchy at a time (`RT6`), so it cannot be mounted v1 alongside;
observing this entry needs a host booted with
`systemd.unified_cgroup_hierarchy=0`, which is what the `Re-verify` below runs.
`crates/pgdt-io/src/memory/tests.rs` covers our reader instead: a fixture tree shaped as this
entry claims, driven through `discover_memory_limit`'s filesystem-root seam
(D11). That observes no kernel and does not upgrade `Verified against`.

**Relied on by:**
[`decisions.md`](decisions.md), "I/O, memory and parallelism" — the v1 arm of
`discover_memory_limit`.

**Re-verify.** On a host booted with `systemd.unified_cgroup_hierarchy=0`:

```sh
docker run --rm --memory 512m docker.io/library/alpine:3 sh -c \
  'cat /proc/self/cgroup;
   cat /sys/fs/cgroup/memory/memory.limit_in_bytes'
docker run --rm docker.io/library/alpine:3 cat /sys/fs/cgroup/memory/memory.limit_in_bytes
```

`/proc/self/cgroup` carries a line whose controller list contains `memory`; the
limited container reads `536870912`, the unlimited one a value at or above
`9223372036854710272`. On a v2 host the second path does not exist, and that
absence is itself the check that `RT6`'s "exactly one hierarchy" still holds.

---

## RT5 — an ancestor's limit binds, and is invisible in the leaf's own file

**Claim.** A memory limit set on any ancestor cgroup constrains a process in a
descendant, and the descendant's own `memory.max` says nothing about it. The
**effective** limit is therefore the minimum over the process's own cgroup and
every ancestor up to the hierarchy root, and a reader that consults only the
leaf will believe an unlimited process is unlimited when it is not.

**Proof.** `Documentation/admin-guide/cgroup-v2.rst`: *"The limits and other
settings of all resource controllers are hierarchical and regardless of what
happens in the delegated sub-hierarchy, nothing can escape the resource
restrictions imposed by the parent."* The v1 documentation states the accounting
side of the same thing: *"all memory usage of e, is accounted to its ancestors
up until the root (i.e, c and root). If one of the ancestors goes over its
limit, the reclaim algorithm reclaims from the tasks in the ancestor…"*
Structurally it is `struct page_counter`'s `parent` pointer: a charge walks it
to the root.

Observed directly. With `/pgdt-probe` limited to 256 MiB and an unlimited child
under it, a process in the child reports:

```
0::/pgdt-probe/child
max                      # its own memory.max
268435456                # /pgdt-probe/memory.max — the limit that actually binds
```

**Scope limit.** Three:

- **The root cgroup has no `memory.max` or `memory.high` file at all**, so the
  walk must treat "file absent" as "no limit here" and not as an error.
  Observed: `/sys/fs/cgroup/memory.max` does not exist on this host.
- **A cgroup namespace truncates the walk**, and correctly so: inside one, the
  namespace root is what is mounted at `/sys/fs/cgroup`, so walking up from the
  `0::` path never leaves it. Limits set on cgroups *outside* the namespace
  still bind and are simply not readable, so the walk is bounded by the mount
  point rather than by counting `/`s.
- **`memory.high` and `memory.max` are minimised together**, across levels and
  across the two files: nothing orders them, and a `memory.high` two levels up
  may be the smallest number in the walk.

**Verified against:** kernel v7.1 (source); Linux 7.1.4-arch1-1 (observed, via
the scratch hierarchy in the `Re-verify` below).

**Relied on by:**
[`decisions.md`](decisions.md), "I/O, memory and parallelism" — every ancestor cgroup
read rather than the nearest.

**Re-verify.** The container form shows the walk; the scratch-hierarchy form
shows that an ancestor's limit is invisible at the leaf.

```sh
docker run --rm --cgroupns=host --memory 512m docker.io/library/alpine:3 sh -c \
  'p=$(sed -n "s/^0:://p" /proc/self/cgroup)
   while [ -n "$p" ]; do echo "$p: $(cat /sys/fs/cgroup$p/memory.max 2>/dev/null)"; p=${p%/*}; done
   cat /sys/fs/cgroup/memory.max 2>&1'
```

The leaf reads `536870912`, its parent `max`, and the root reports no such file.

```sh
sudo sh -c '
  mkdir -p /sys/fs/cgroup/pgdt-probe
  echo "+memory" > /sys/fs/cgroup/pgdt-probe/cgroup.subtree_control
  echo 268435456 > /sys/fs/cgroup/pgdt-probe/memory.max
  mkdir -p /sys/fs/cgroup/pgdt-probe/child
  sh -c "echo \$\$ > /sys/fs/cgroup/pgdt-probe/child/cgroup.procs
         cat /proc/self/cgroup
         cat /sys/fs/cgroup/pgdt-probe/child/memory.max"'
sudo rmdir /sys/fs/cgroup/pgdt-probe/child /sys/fs/cgroup/pgdt-probe
```

The process reports `0::/pgdt-probe/child` and its own limit as `max`, while
256 MiB binds one level up. **Remove the scratch cgroups**; the `rmdir` is part
of the check, not cleanup after it. The `+memory` line is load-bearing: without
the controller enabled in the parent's `cgroup.subtree_control` the child has no
`memory.max` file at all — the first scope limit's "file absent, limit still
binding" case rather than an error.

---

## RT6 — a controller lives in exactly one hierarchy, so `/proc/self/cgroup` says which files to read

**Claim.** The `memory` controller is bound to the v2 hierarchy **or** to a v1
hierarchy, never to both at once. So `/proc/self/cgroup` decides, unambiguously,
which of `RT2`/`RT3` and `RT4` applies: if any line's controller field contains
`memory`, the limit is v1 and lives under that hierarchy's mount point;
otherwise the `0::` line's path under the v2 mount is where it is. A machine may
carry both hierarchies at once, so finding a `0::` line is not by itself
evidence that the memory limit is a v2 one.

**Proof.** `Documentation/admin-guide/cgroup-v2.rst`: *"All controllers which
support v2 and are not bound to a v1 hierarchy are automatically bound to the v2
hierarchy and show up at the root. Controllers which are not in active use in
the v2 hierarchy can be bound to other hierarchies. This allows mixing v2
hierarchy with the legacy v1 multiple hierarchies in a fully backward compatible
way."* And: *"A controller can be moved across hierarchies only after the
controller is no longer referenced in its current hierarchy."*

**Scope limit.** **The controller field is a comma-separated list and must be
matched by membership, never by substring.** A v1 hierarchy may carry *no*
controllers and only a name, in which case the field reads `name=<x>` — so a
hierarchy named `memory` would satisfy a substring test and hold no memory
controller at all. Observed here, alongside the live v2 line:

```
2:name=pgdtprobe:/
0::/user.slice/user-1000.slice/user@1000.service/…
```

This is also the rule `std` follows for the CPU quota (`RT7`), splitting on `,`
and comparing each element.

A second limit, from the same paragraph: moving a controller between hierarchies
is possible at runtime and *"strongly discouraged for production use"*, so a
process may outlive the arrangement it read. Discovery happens once at startup
and this is not defended against.

**Verified against:** kernel v7.1 (source); Linux 7.1.4-arch1-1 (observed: a
named v1 hierarchy mounted in a private mount namespace produces the two-line
file above, with the v2 line **second**).

**Relied on by:**
[`decisions.md`](decisions.md), "I/O, memory and parallelism" — which of the two file shapes
`discover_memory_limit` reads.

**Re-verify.** The hybrid shape, produced without touching the host:

```sh
sudo unshare -m sh -c '
  mkdir -p /tmp/cg1probe
  mount -t cgroup -o none,name=pgdtprobe cgroup /tmp/cg1probe
  cat /proc/self/cgroup
  umount /tmp/cg1probe'
```

Two lines: `<n>:name=pgdtprobe:/` — the id is whatever `idr_alloc_cyclic` next
hands out — and the machine's `0::` line. The mount lives in
a private mount namespace and leaves nothing behind. On this machine the v2
hierarchy owns `memory`, which the presence of `/sys/fs/cgroup/memory.max` on a
non-root cgroup and the *absence* of `/sys/fs/cgroup/memory/` together confirm.

---

## RT7 — `std::thread::available_parallelism` already reads the cgroup CPU quota

**Claim.** On Linux, `available_parallelism()` returns
`min(CPU_COUNT(sched_getaffinity), cgroup CPU quota)`, where the quota is
`cpu.max`'s `limit / period` on v2 or `cpu.cfs_quota_us / cpu.cfs_period_us` on
v1, minimised over every ancestor, rounded **down**, and floored at 1. An
unset quota (`max` in v2, an unparseable or absent value in v1) leaves the
affinity count alone. So the CPU half of "discover the allocation we were
given" needs no code here but the physical-core count a gzip first pass caps
at (`RT27`).

**Proof.** `library/std/src/sys/thread/unix.rs`. The entry point takes
`quota = cgroups::quota().max(1)` and then `CPU_COUNT(&set).min(quota)`, with
the `sysconf(_SC_NPROCESSORS_ONLN)` fallback also `.min(quota)`. `cgroups::quota()`
reads `/proc/self/cgroup`, distinguishes the hierarchies exactly as `RT6`
describes — `Some(b"") => Cgroup::V2`, otherwise a `,`-split membership test for
`"cpu"` — and dispatches to `quota_v2` or `quota_v1`. `quota_v2` walks upward
(`while path.starts_with(cgroup_mount)`) taking `quota.min(limit / period)` at
each level; `quota_v1` does the same over `cpu.cfs_quota_us` /
`cpu.cfs_period_us`. `limit / period` is integer division, which is the
round-down.

Observed, on a 24-CPU host where `nproc` (which reads only the affinity mask)
answers 24 throughout:

| run | `cpu.max` | `available_parallelism` |
|---|---|---|
| `--cpus=2` | `200000 100000` | `Ok(2)` |
| `--cpus=3.5` | `350000 100000` | `Ok(3)` |
| no flag | `max 100000` | `Ok(24)` |

**Scope limit.** `std`'s own module comment names two: *"cgroup v2 in
non-standard mountpoints"* (it hardcodes `/sys/fs/cgroup` for v2, falling back
to a `/proc/self/mountinfo` scan for v1 only) and *"paths containing control
characters or spaces, since those would be escaped in procfs output and we don't
unescape"*. Two more follow from the code: a v2 `cpu.max` of `max 100000` leaves
the quota unbounded because `"max".parse::<usize>()` simply fails, and the
result is a **quota**, not a share — `cpu.weight` and `cpuset.cpus.partition`
are not read, though `cpuset.cpus` is, through the affinity mask. And the
walk starts at the path `/proc/self/cgroup` names, so inside a private cgroup
namespace — a v2 container's default — a quota set above the namespace's
root, a systemd slice's `CPUQuota=` or a pod's limit, is not seen.

**Verified against:** Rust 1.98.0 (source and observed); Linux 7.1.4-arch1-1,
nerdctl 2.3.5 / containerd v2.3.3.

**Relied on by:**
[`decisions.md`](decisions.md), "I/O, memory and parallelism" — the source's own worker default, `.xz` taking
`available_parallelism()` clamped by the budget.

**Re-verify.** Build the one-line probe and run it under a quota:

```sh
cat > /tmp/ap.rs <<'EOF'
fn main() { println!("{:?}", std::thread::available_parallelism()); }
EOF
rustc -O /tmp/ap.rs -o /tmp/ap
for c in --cpus=2 --cpus=3.5; do
  docker run --rm $c -v /tmp/ap:/ap:ro docker.io/library/debian:stable-slim \
    sh -c 'cat /sys/fs/cgroup/cpu.max; nproc; /ap'
done
```

`Ok(2)` then `Ok(3)`, with `nproc` answering the host's CPU count in both. Read
the implementation alongside it:

```sh
sed -n '/^mod cgroups/,/^}/p' \
  "$(rustc --print sysroot)/lib/rustlib/src/rust/library/std/src/sys/thread/unix.rs"
```

(`rustup component add rust-src` if that path is absent.)

## RT8 — `/proc/meminfo` is the host's, not the cgroup's, and `MemAvailable` is the only usable line

**Claim.** `/proc/meminfo` reports the **host's** memory to a containerised
process: `MemTotal`, `MemFree` and `MemAvailable` are unchanged by a cgroup
memory limit, and no line in that file reflects one. So a memory limit and free
memory are read from two different places that never agree, and free memory may
only be consulted once `RT1`–`RT6` have established that *no* limit binds.

Of the three lines, only `MemAvailable` is usable. `MemFree` excludes
reclaimable page cache, so on any machine that has read a large file it
under-reports drastically. `MemAvailable` is the kernel's own estimate of what
is obtainable without swapping.

**Proof.** Observed on this host, a 32 GiB machine, comparing the host with a
container given a 512 MiB limit:

| | `MemTotal` | `MemFree` | `MemAvailable` | `memory.max` |
|---|---|---|---|---|
| host | 32774304 kB | 2724748 kB | 20143720 kB | — |
| `nerdctl run -m 512m` | 32774304 kB | 2619956 kB | 20043708 kB | `536870912` |

The container's own limit is reported correctly by `/sys/fs/cgroup/memory.max`
and is invisible in `/proc/meminfo`; the two `MemFree` readings differ only by
ordinary drift between the two samples. The 7.4× gap between `MemFree` and
`MemAvailable` on an otherwise idle host is what rules `MemFree` out.

`lxcfs` and similar FUSE shims *can* overlay a cgroup-aware `/proc/meminfo`,
which is why the claim is about what the kernel provides rather than about what
is always mounted there — a shim makes the reading *more* conservative, never
less, so it does not break the use below.

**Scope limit.** This says nothing about how much memory pgdt may actually
obtain: `MemAvailable` is an estimate, it moves second to second, and two
processes reading it at once each see the whole of it. It is therefore usable
as a **ceiling** on what to plan for and never as a reservation or a target to
fill.

**Verified against:** Linux 7.1.4-arch1-1; nerdctl 2.3.5 / containerd v2.3.3;
`postgres:16`.

**Relied on by:** [`decisions.md`](decisions.md), "I/O, memory and parallelism" — the no-limit branch of
the budget default, where half of `MemAvailable` caps a source's charge, or, carved, is the allowance,
and the CLI's statistics allowance (D85), which takes the same half where no limit is found; and D294 and
D329, which hold the round's checks and a release build to it (`scripts/memory_limits.py`, `host_room`).

**Re-verify:**

```sh
grep -E '^Mem(Total|Free|Available)' /proc/meminfo
sudo nerdctl run --rm -m 512m docker.io/library/postgres:16 sh -c \
  'grep -E "^Mem(Total|Free|Available)" /proc/meminfo; cat /sys/fs/cgroup/memory.max'
```

---

## RT9 — cgroup v2 `memory.events` is the only thing that says a process was OOM-killed

**Claim.** `<cgroup>/memory.events` exists on every non-root v2 cgroup — a
container's own, whether or not it was given a limit — and carries a line
`oom_kill <n>`, a monotonic count of the processes the kernel's OOM killer
reaped in that cgroup. It is readable **from inside** the container by the
container's own processes, so it can be read after a command and before the
container is torn down.

**A second line, `oom <n>`, says whose memory ran out**: it is raised where the
cgroup, or one beneath it, is out of memory at its own `memory.max`, before
anything is killed, and by nothing else; a kill for want of the host's memory
raises `oom_kill` alone. So a kill beside `oom 0` was never the container's own
limit's.

A process reaped by the OOM killer dies by
`SIGKILL` and is indistinguishable, from its own exit status, from any other
signal death; where the harness runs the command under a wrapper that reports
its child's peak resident set, the wrapper exits with a *collapsed* status and
the distinction is gone entirely.

**Proof.** `Documentation/admin-guide/cgroup-v2.rst`, `memory.events`:
*"oom_kill — The number of processes belonging to this cgroup killed by any kind
of OOM killer."* Observed on this host, under `-m 64m --memory-swap 64m`: a
container whose command allocates past the limit reads `oom 1` / `oom_kill 1`,
one whose command merely exits non-zero reads `oom 0` / `oom_kill 0`, and both
containers exit **1** through the resident-set wrapper. An unlimited container
has the file and reads all zeros. For `oom`, Linux v7.3's source, no kill by the
host having been observed: `mm/memcontrol.c` raises `MEMCG_OOM` in
`mem_cgroup_oom` and `memory_max_write` alone, each for the cgroup at its limit
and ahead of `mem_cgroup_out_of_memory`; `mm/oom_kill.c`, `__oom_kill_process`,
raises `MEMCG_OOM_KILL` for the victim's cgroup whichever kill chose it.

**Scope limit.** Five:

- **A missing file is not "nothing was killed".** On a v1 hierarchy, or where
  `/sys/fs/cgroup` is not the container's own, there is no counter and the
  answer is *unknown* — which has to stay distinguishable from zero, or an
  unreadable oracle silently becomes a clean bill of health.
- **`oom_kill` counts processes, `oom` counts events.** A cgroup that went OOM
  without reaping anything increments the second and not the first; what a
  caller asking "did my command die to the kernel" wants is the first. So an
  `oom` above zero beside a kill does not prove that kill the limit's: the host
  may have run out as well.
- **It is hierarchical**, so a cgroup with descendants counts their kills too.
  Nothing here has descendants — a container's command tree is one cgroup — but
  a caller that acquired them would need `memory.events.local`.
- **It says the arrangement did not fit; it does not say `peak > limit` for any
  one process.** Clean page cache is *reclaimed* rather than killed for: a file
  many times its size read through a 64 MiB cgroup hits the ceiling **thousands
  of times** (`memory.events`, `max`) and is never reaped, so a cgroup that
  does get a kill had a charge reclaim could not free. But the charge is the
  **cgroup's**, and the cgroup holds the wrapper, the shell and their slab
  alongside the one process a `ru_maxrss` fit measures — sub-MiB against the
  limits used here, and still not the same quantity. `memory.peak` is no
  escape: it reads exactly the limit in both cases, killed and survived,
  because any cgroup that touches its ceiling once reads `peak == limit` from
  then on.
- **`oom 0` beside a kill is a limit above the container's**: the host's memory,
  or the `memory.max` of a cgroup enclosing it, which raises `oom` on itself and
  not below. The two read alike from inside.

**Verified against:** Linux 7.3.10-arch1-1; nerdctl 2.4.4 / containerd v2.4.3;
`alpine:3` and `postgres:16`. `oom`'s source at v7.3.

**Relied on by:** [`measurements.md`](measurements.md), "The apparatus" — the
harness's kill oracle, which decides whether a killed leg is a censored reading
or an apparatus failure, `oom 0` beside a kill being the second in every
family, and bars a figure from publication either way; and
`scripts/measurement/figures/reserve.py`, `_censored_constraint`, which states a killed leg as the
constraint it proves and takes its wording from the fourth scope limit above;
and `scripts/memory_limits.py`, `kills`, which says in a check's summary what the
kernel killed in its container and which limit ran out.

**Re-verify:**

```sh
docker run --rm -m 64m --memory-swap 64m docker.io/library/alpine:3 sh -c \
  'tail /dev/zero >/dev/null 2>&1; cat /sys/fs/cgroup/memory.events'
docker run --rm -m 64m --memory-swap 64m docker.io/library/alpine:3 sh -c \
  'false; cat /sys/fs/cgroup/memory.events'
docker run --rm docker.io/library/alpine:3 cat /sys/fs/cgroup/memory.events
```

`oom_kill 1`, then `oom_kill 0`, then `oom_kill 0`.

For `oom`:

```sh
for f in memcontrol oom_kill; do
  curl -s https://raw.githubusercontent.com/torvalds/linux/master/mm/$f.c \
    | grep -E -A6 'memcg_memory_event(_mm)?\(\w+, MEMCG_OOM(_KILL)?\)'
done
```

Two raises of `MEMCG_OOM`, a `mem_cgroup_out_of_memory` after each, and one of
`MEMCG_OOM_KILL`.

For the fourth scope limit — clean page cache is reclaimed rather than killed
for, and `memory.peak` saturates either way:

```sh
docker run --rm -m 64m --memory-swap 64m docker.io/library/alpine:3 sh -c \
  'dd if=/dev/zero of=/big bs=1M count=1024 2>/dev/null; sync; cat /big >/dev/null
   grep -E "^(max|oom|oom_kill) " /sys/fs/cgroup/memory.events
   cat /sys/fs/cgroup/memory.peak'
```

Exits **0** with `oom 0` / `oom_kill 0` and a `max` count in the thousands —
one per time reclaim was driven — and `memory.peak` equal to the limit,
67108864. The count is not a fixed number: two runs here read 9,249 and 7,953.

---

## RT10 — glibc gives an allocating thread an arena up to a limit, and `M_ARENA_MAX` binds only before that limit latches

**Claim.** Under glibc's `malloc`, an allocation finding no free arena creates
one while the process's arena count is below a limit, and past it reuses an
existing one. The limit is `M_ARENA_MAX` if set; otherwise it is computed once,
the first time an arena is wanted with at least `arena_test` (8 on 64-bit)
already in existence — `8 × ncores` before glibc 2.44, `max(8, ncores)` from
2.44 on. **Once computed it is latched for the life of the process**, so a
`mallopt(M_ARENA_MAX, …)` after that changes nothing; one made before it bounds
every arena created afterwards and removes none that exist. There is no getter.

**Proof.** `malloc/arena.c`, `arena_get2`, at `glibc-2.44`:
`static size_t narenas_limit;` then `if (narenas_limit == 0)` →
`if (mp_.arena_max != 0) narenas_limit = mp_.arena_max;` `else if (narenas >=
mp_.arena_test)` → `narenas_limit = __get_nprocs ();` raised to `arena_test`.
Before `glibc-2.44` the same branch reads `NARENAS_FROM_NCORES (n)`; the change
is commit `93e6135`, "malloc: Reduce maximum arenas". `malloc/malloc.c`,
`do_set_arena_max`, writes `mp_.arena_max` and nothing else, which is also what
`MALLOC_ARENA_MAX` sets at startup. Observed, not proved: the `reserve` figure's
instrument legs, under `archlinux:base`'s glibc with only C allocating through
it, read the readers plus one or two arenas from 1 to 17 readers and exactly 24
at 24 readers — this host's ceiling of `max(8, ncores)`; under the register
image's base, `debian:trixie`'s glibc 2.41, the same legs read the readers plus
one to three at every count and 27 at 24 readers, past that ceiling and inside
`8 × ncores`.

**Scope limit.** glibc only: `jemalloc` and `mimalloc` (D13) have no such
arenas. `ncores` is a CPU count, which a CFS quota such as `--cpus` does not
lower. Because `mallopt` and `MALLOC_ARENA_MAX` write the same field, a binary
that calls it overrides the operator's setting unless it reads the variable
first. How much a retained arena holds is not part of the claim.

**Verified against:** glibc 2.44+r24 (Arch, the host; source read); glibc 2.44
(`archlinux:base`; observed through the instrument); glibc 2.41
(`debian:trixie`, the register's image; observed through the instrument at
`3a34f062`).

**Relied on by:** [`decisions.md`](decisions.md), "D13" — the in-binary cap's
refusal, which is not mechanical because under D12's `current_thread` runtime
fewer than `arena_test` arenas exist before the arrangement resolves;
`crates/pgdt-io/src/memory.rs`, `MEMORY_RESERVE`'s rejected sizing from the arena count; and
[`measurements.md`](measurements.md), "The apparatus" — the ceiling standing
behind every figure.

**Re-verify:**

```sh
getconf GNU_LIBC_VERSION                                   # the host's
docker run --rm "$(cd scripts && uv run python -c 'from measurement import config; print(config.Config().image)')" \
  getconf GNU_LIBC_VERSION                                 # the figures', as pinned
curl -sfL 'https://sourceware.org/git/?p=glibc.git;a=blob_plain;f=malloc/arena.c;hb=glibc-2.44' \
  | grep -n -A16 'static size_t narenas_limit'
```

Substitute the version either command reports for `glibc-2.44`: a branch reading
`__get_nprocs ()` is `max(8, ncores)`, one reading `NARENAS_FROM_NCORES` is
`8 × ncores`. No built instrument reads the arena count a `system` build's
scan reaches: the `introspect` build's `malloc_heaps` counts the arenas C's
allocations open, its Rust heap being mimalloc's (`crates/pgdt/src/introspect.rs`).

## RT11 — `std`'s `HashMap` allocates one table sized by its capacity, and a full map grows into a table twice the buckets

**Claim.** A `std::collections::HashMap<K, V>` of nonzero `capacity()` holds one
allocation of `buckets × size_of::<(K, V)>()`, rounded up to
`max(align_of::<(K, V)>(), W)`, plus `buckets + W` control bytes, where `W` is
16 on x86-64 and 8 on arm64, a release's targets (D104), and `buckets` is
`capacity + 1` below a capacity of 8 and `capacity × 8 / 7` from there. An insert into a map whose
length equals its capacity allocates the table sized for one more entry before
it frees the old one, so the two are live together for the rehash. A map made
`with_capacity(k)`, `k` nonzero, allocates that same table — the one a full map
of `k − 1` grows into. An empty map allocates nothing.

**Proof.** `std` re-exports the `hashbrown` crate, whose version is in
`library/Cargo.lock` under the toolchain's `rust-src`. `hashbrown` 0.17.1,
`src/raw.rs`: `bucket_mask_to_capacity`, `capacity_to_buckets` (the small-table
arm through `min_cap`) and `TableLayout::calculate_layout_for`, whose
`ctrl_offset` is the rounded slot bytes and whose `len` adds `buckets +
Group::WIDTH`; `reserve_rehash_inner` resizes to
`max(new_items, full_capacity + 1)` and frees the old allocation after moving
the entries; `with_capacity` sizes its table by the same `capacity_to_buckets`.

**Scope limit.** Nothing is claimed of a map that has had entries removed,
whose capacity no longer names its buckets — which is why a dictionary's
interning map is rebuilt rather than pruned — nor of any allocator's own
rounding: the sizes are what `GlobalAlloc` is asked for.

**Verified against:** Rust 1.98.0, `hashbrown` 0.17.1 (source read; observed
through the instrument build, `crates/pgdt/tests/statistics_account.rs`).

**Relied on by:** [`decisions.md`](decisions.md), "D81" — the interned term of
the statistics account, `gather::charge::map_heap` and `grown_map_heap`.

**Re-verify:**

```sh
grep -A2 'name = "hashbrown"' "$(rustc --print sysroot)/lib/rustlib/src/rust/library/Cargo.lock"
python3 scripts/release.py run -- cargo test -p pgdt-mapping --lib a_full_map_grows_into_the_table_it_is_charged
python3 scripts/release.py run -- cargo test -p pgdt-mapping --lib a_map_made_to_hold_its_entries_allocates_the_table_it_is_charged
python3 scripts/release.py run -- cargo test -p pgdt --features introspect --test statistics_account --target-dir <own>
```

The first names the version whose `src/raw.rs` the proof reads; the second and
third hold the capacities to the growth rule and to `with_capacity`; the last
holds the bytes to what the allocator was asked for.

## RT12 — `Vec::reserve_exact` leaves the capacity it was asked for, grown by one `realloc`

**Claim.** On a `Vec<T>` of nonzero-sized `T` whose capacity is below
`len + additional`, `reserve_exact(additional)` leaves `capacity()` exactly
`len + additional`, reached by one `realloc` of the old allocation to the new
size — one allocation of it where the vector held none. It never rounds the
capacity up to what the allocator returned.

**Proof.** `library/alloc/src/raw_vec/mod.rs`: `grow_exact` computes
`cap = len + additional`, `finish_grow` asks the allocator to `grow` the current
memory to `layout_array(cap)` (or to `allocate` it when there is none), and
`set_ptr_and_cap` stores `cap` itself, not the returned slice's length.
`library/alloc/src/alloc.rs`: `Global::grow` reaches `realloc` for a nonzero old
size.

**Scope limit.** Nothing is claimed of `reserve`, `push` or `extend` growing a
vector by themselves, whose amortized capacities are the toolchain's choice, nor
of any allocator's own rounding: the sizes are what `GlobalAlloc` is asked for.

**Verified against:** Rust 1.98.0 (source read; observed through the instrument
build, `crates/pgdt/tests/statistics_account.rs`).

**Relied on by:** [`decisions.md`](decisions.md), "D81" — a vector charged
ahead of its growth, `gather::charge::reserve_charged` and `push_charged`.

**Re-verify:**

```sh
grep -n -A20 'fn grow_exact' "$(rustc --print sysroot)/lib/rustlib/src/rust/library/alloc/src/raw_vec/mod.rs"
python3 scripts/release.py run -- cargo test -p pgdt-mapping --lib a_vector_grows_into_the_capacity_it_is_charged
python3 scripts/release.py run -- cargo test -p pgdt --features introspect --test statistics_account --target-dir <own>
```

The first shows the capacity stored; the second holds the capacities to the
charge; the third holds the bytes to what the allocator was asked for.

## RT13 — a ranged GET's 206 carries the object's whole size, and `object_store` reports that rather than the slice's

**Claim.** `object_store` 0.14.2's HTTP backend, given `GetOptions::range`,
issues a `Range` request and requires a `206`; from that response's
`Content-Range` it takes the total after the `/` and **overwrites**
`ObjectMeta::size` with it, so the metadata returned beside a few bytes
describes the whole object. `ETag` and `Last-Modified` come back on the same
response. One ranged GET therefore answers stored size, weak identity and
leading bytes together.

**Proof.** `object_store` 0.14.2, `src/client/get.rs`: `get_range_meta` parses
`CONTENT_RANGE` into `ContentRange { range, size }` and assigns
`meta.size = value.size` under the comment "Update size to reflect the full
size of the object (#5272)"; `header_meta` reads the validators from the same
`response.headers`.

**Scope limit.** Nothing is claimed for an unranged GET, for a server that
answers `200` to a `Range` (which is `RT14`), or for any backend but this one.

**Verified against:** `object_store` 0.14.2 (source read; observed against the
oracle, `crates/pgdt/tests/remote.rs`).

**Relied on by:** `source::remote::RemoteObject::probe` ([`decisions.md`](decisions.md),
"D14") — the origin probe costs one round trip rather than a `HEAD` and a
`GET`, and one more for each skippable frame the object opens with, up to four.

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo test -p pgdt --test remote the_origin_probe_costs_one_round_trip
```

The assertion is on the request log, so a crate that started asking twice fails
here rather than merely getting slower.

## RT14 — a server that ignores `Range` is refused on the status line, before its body is read

**Claim.** Where a range was asked for and the response succeeds but is not `206`,
`object_store` 0.14.2's HTTP backend raises `Error::NotSupported` carrying
`RangeNotSupported` **from the response's status line**, with the body left
undrained. There is no fallback to fetching the whole object and slicing it.

**Proof.** `object_store` 0.14.2, `src/http/client.rs`, `GetClient::get_request`
for the HTTP store: `if has_range && res.status() != StatusCode::PARTIAL_CONTENT`
returns `crate::Error::NotSupported` before `res` is consumed.

**Scope limit.** It is the status check that is claimed, not what any
particular server does. A server answering `206` with the wrong span is a
different case, and is `RT15`.

**Verified against:** `object_store` 0.14.2 (source read; observed against the
oracle's `ignoring_range` knob, `crates/pgdt/tests/remote.rs`).

**Relied on by:** `pgdt_io::RemoteSource` ([`decisions.md`](decisions.md), "D6") —
positioned reads are simply unavailable against such a server, and asking for
one does not download the object to find that out.

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo test -p pgdt --test remote a_range_ignoring_server_is_refused_rather_than_read_whole
```

## RT15 — a ranged GET delivers exactly the span asked for, or fails

**Claim.** `object_store` 0.14.2's HTTP backend compares the `Content-Range`
it received against the range it asked for — clamped to the object's size, so
a request running past the end yields the remainder rather than an error — and
raises `UnexpectedRange` on any other difference, or `InvalidRangeRequest`
where the object ends at or before the first byte asked for. `Content-Length` is
required unconditionally, and a body that ends before that length is asked for
again from where it stopped, where the response stated an entity tag, and else
raises a transport error rather than returning short. The answer to that second
request may be wider than it asked: what lies ahead of its place is skipped, and
what lies past its end is delivered. **`Content-Length` is compared with
nothing**, so a server stating one shorter than its
`Content-Range` is heard as a short body, and the caller compares the length it
got against the length it asked for.

**Proof.** `object_store` 0.14.2, `src/client/get.rs`: `get_range_meta` calls
`GetRange::as_range(meta.size)` — `src/util.rs`, whose `Bounded` arm returns
`r.start..len` where `r.end > len` — and returns
`GetResultError::UnexpectedRange` where the actual range differs, and
`retry_stream`, asking again, only where it does not hold the one asked for;
`src/client/mod.rs` disables response compression and the crate's own
`HeaderConfig` leaves `Content-Length` required, so a short body surfaces as an
error from the body stream.

**Scope limit.** Nothing is claimed about *which* servers do this; both
conditions are produced deliberately by the oracle
(`crates/pgdt/tests/common/oracle.rs`), whose `short_range_after` and
`truncating_body_after` are the two halves.

**Verified against:** `object_store` 0.14.2 (source read; observed against both
oracle knobs, `crates/pgdt/tests/remote.rs`).

**Relied on by:** `pgdt_io::RemoteSource::read_range` ([`decisions.md`](decisions.md),
"D6") — it answers exactly its `len` or errors, as `ByteRangeSource` requires
of every source.

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo test -p pgdt --test remote a_short_206_is_a_fault_rather_than_a_short_read
python3 scripts/release.py run -- cargo test -p pgdt --test remote a_body_that_stops_short_of_its_declared_length_is_a_failure
```

## RT16 — an absent `Last-Modified` is reported as the Unix epoch, not as absence

**Claim.** `ObjectMeta::last_modified` is a `DateTime<Utc>` rather than an
`Option`, and `object_store` 0.14.2 substitutes the Unix epoch where a response
carries no `Last-Modified` header. `ETag` is honestly `Option<String>`. So the
weak identity is asymmetric: one half can say "the server sent none" and the
other cannot.

**Proof.** `object_store` 0.14.2, `src/client/header.rs`: `header_meta` takes
`last_modified` from the header where `HeaderConfig::last_modified_required` is
false and falls back to `Utc.timestamp_nanos(0)`, the epoch; the HTTP
store sets that flag false in `src/http/client.rs`'s `HEADER_CONFIG`.

**Scope limit.** The substitution is claimed, not that no real server sends a
1970 date. A dump stamped at the epoch is indistinguishable from one with no
stamp at all, which is why the reading below is a deliberate choice rather than
a decoding.

**Verified against:** `object_store` 0.14.2 (source read; observed against the
oracle's `without_last_modified` knob).

**Relied on by:** `source::remote::weak_identity` ([`decisions.md`](decisions.md), "D21") —
it reads the epoch as absence, so a server that says nothing is treated as
silent rather than as claiming a date; `RemoteObject::precondition` pins no read
by it, and a run over a server stating no strong tag either is refused unless
`none` (`RemoteObject::unpinned`).

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo test -p pgdt --test remote a_server_sending_no_modification_time_reads_as_silence
```

## RT17 — the HTTP backend runs on a `current_thread` runtime

**Claim.** Nothing in `object_store` 0.14.2's HTTP path, or in the `reqwest`
and `hyper` tree beneath it, enables `tokio/rt-multi-thread` or needs it: a
ranged GET completes on a `current_thread` runtime, where `hyper-util` spawns a
task for each connection it opens. It does need tokio's IO and time drivers, which a
binary using it declares for itself.

**Proof.** `object_store` 0.14.2's `Cargo.toml` names `tokio` with no
`rt-multi-thread`, and its `tokio` feature adds only `dep:tokio` and
`dep:tracing`; `src/client/retry.rs` and `src/client/get.rs` await
`tokio::time::sleep` and the response body directly, the spawns being
`hyper-util`'s, a connection's among them (`reqwest`'s `TokioExecutor`), and a
host name's lookup, a `spawn_blocking` (`src/client/dns.rs`). Observed:
every async assertion in `crates/pgdt/tests/remote.rs` runs under `#[tokio::test]`, whose
flavour is `current_thread`.

**Scope limit.** Multipart upload and the `list` path are not claimed; this
project calls neither.

**Verified against:** `object_store` 0.14.2, `reqwest` 0.13.5, `hyper` 1.11.1
(source and lockfile read; observed through the test suite).

**Relied on by:** [`decisions.md`](decisions.md), "D12" — `pgdt`'s own
commands run one `current_thread` runtime and would seed allocator state for a
thread per visible CPU if a dependency forced the multi-threaded flavour on
them.

**Re-verify:**

```sh
cargo tree -p pgdt-query --features pgdt-io/http -e normal,features -i tokio | grep -c rt-multi-thread
python3 scripts/release.py run -- cargo test -p pgdt --test remote
```

The first must print `0`: the library's HTTP path, without `pgdt`, whose build
carries the feature for `sql`'s runtime alone (`datafusion-cli-pgdump`); the
second exercises the path on a `current_thread` runtime.

## RT18 — a `GetOptions` precondition is sent, and a 412 comes back as a terminal `Precondition`

**Claim.** `object_store` 0.14.2's HTTP backend sends `GetOptions::if_match` as
`If-Match` and `GetOptions::if_unmodified_since` as `If-Unmodified-Since` on
the ranged GET it makes, and a `412 Precondition Failed` arrives as
`Error::Precondition` — **not retried**, so it costs one round trip rather than
the retry schedule. Where both are set both are sent, and `if_match`'s
precedence is the server's to apply.

**Proof.** `object_store` 0.14.2, `src/client/mod.rs`'s `with_get_options`
writes both headers from the options; `src/client/retry.rs` maps
`StatusCode::PRECONDITION_FAILED` to `crate::Error::Precondition` in the
terminal-error conversion rather than in the retry arm. `check_preconditions`
in `src/lib.rs` documents that precedence for the stores that evaluate it
client-side.

**Scope limit.** The *sending* is claimed, and the mapping of the status the
server returns. Whether a given server honours a conditional header is the
server's business — a store that ignores `If-Match` answers 206 as ever
and this project cannot tell.

**Verified against:** `object_store` 0.14.2 (source read; observed against the
oracle's `etag_changing_after` and `without_etag` knobs).

**Relied on by:**
[`decisions.md`](decisions.md), "D21" —
the in-flight identity check on a remote source *is* this precondition, so a
header that was not sent would leave a remote run with no such check at all,
silently.

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo test -p pgdt --test remote every_ranged_get_after_the_probe_pins_the_object
python3 scripts/release.py run -- cargo test -p pgdt --test remote an_object_rewritten_under_a_read_is_refused_by_the_server
```

## RT19 — a PID namespace's init is not killed by `SIGINT` or `SIGTERM` under the default action, whoever sends it

**Claim.** A process that is its PID namespace's init — PID 1 in a container,
as `exec` in the container's command makes `pgdt` — discards any signal but
`SIGKILL` and `SIGSTOP` whose disposition is `SIG_DFL`, **whoever sends it**:
`raise` from itself, a process in its namespace, and the host (`docker stop`,
a terminal's Ctrl-C) alike. `SIGINT` and `SIGTERM` do not end it; a handler it
installs still runs. It is init exactly when `getpid()` returns 1.

**Proof.** Linux v7.1, `kernel/fork.c`, `copy_process`: `is_child_reaper(pid)`
— number 1 at the new task's own namespace level, the number `getpid()`
returns — sets `p->signal->flags |= SIGNAL_UNKILLABLE`; `kernel/signal.c`,
`sig_task_ignored`, returns true for `SIGNAL_UNKILLABLE && handler == SIG_DFL
&& !(force && sig_kernel_only(sig))`, `force` being set only for a sender in
an ancestor namespace and `sig_kernel_only` true only of `SIGKILL`/`SIGSTOP`.
Observed: `pgdt parse` as PID 1, whose re-raise was discarded and whose
`signal-hook` fallback then `abort`ed, exited 139; a host-sent `SIGTERM` or
`SIGINT` to a default-action init left it to exit 7.

**Scope limit.** `SIGKILL` and `SIGSTOP` from an ancestor namespace do end it
— `docker stop`'s timeout is one. A fault's signal (`SIGILL`, `SIGTRAP`,
`SIGBUS`, `SIGFPE`, `SIGSEGV`, `SIGSYS`) is forced, and under `SIG_DFL` does end
init: `force_sig_info_to_task` clears `SIGNAL_UNKILLABLE` whenever the
disposition it delivers under is the default. That is how the observed 139
came about. The same signal *sent* to init is discarded like any other.

**Verified against:** Linux 7.1.4 (source read; observed under nerdctl with
`debian:stable-slim`, and under `unshare -Urpf` signalled from the host).

**Relied on by:** [`decisions.md`](decisions.md), "D26" — as its
namespace's init, `pgdt` handles every signal that ends it elsewhere by
exiting `128 + n` but a fault's, which it leaves to the forced default
(`crates/namespace-init/src/lib.rs`), and `SIGINT` in `sql`'s REPL, which upstream's
`ctrl_c` answers, and an interrupted `parse` exits `128 + n`
rather than re-raising. `crates/pgdt/tests/namespace_init.rs` pins the `128 + n`
exits under `unshare`, `sql` among the commands.

**Re-verify:**

```sh
docker run --rm docker.io/library/debian:stable-slim sh -c 'exec perl -e "kill INT => \$\$; sleep 1; exit 7"'; echo $?
docker run --rm docker.io/library/debian:stable-slim sh -c 'perl -e "kill INT => \$\$; sleep 1; exit 7"; echo $?'
unshare -Urpf perl -e 'sleep 2; exit 7' & u=$!; sleep 0.5; kill -TERM $(cat /proc/$u/task/*/children); wait $u; echo $?
```

The first must print `7` (PID 1 survives its own `SIGINT`), the second `130`,
the third `7` (PID 1 survives the host's `SIGTERM`; run it from a script, an
interactive shell's job control aside).

## RT20 — bash runs a script on past a child that caught `SIGINT`, and stops past one `SIGINT` killed

**Claim.** When bash receives `SIGINT` while waiting on a foreground child —
Ctrl-C at a terminal, delivered to the whole process group — it acts on the
signal only if the child **died of** `SIGINT`; a child that exits, even with
`130`, is taken to have handled it, and the script continues with its next
command.

**Proof.** bash 5.3, `jobs.c`, `waitchld`: `child_caught_sigint` is set when
`wait_sigint_received && (WIFSIGNALED (status) == 0 || WTERMSIG (status) !=
SIGINT)` and cleared only for a child with `WTERMSIG (status) == SIGINT`;
`wait_sigint_cleanup` then kills the shell with `SIGINT` only where it is
clear. Observed, below.

**Scope limit.** Other shells are not claimed; this is bash's documented
"wait and cooperative exit". A script that traps `SIGINT` itself is not
claimed either.

**Verified against:** bash 5.3.15 (source read), 5.3.20 (observed on this
machine).

**Relied on by:** [`decisions.md`](decisions.md), "D26" — `parse` re-raises
rather than exiting `128 + n`, so `pgdt parse …; pgdt query …` stops at the
Ctrl-C instead of querying a partial cache.

**Re-verify:**

```sh
python3 - <<'PY'
import os, signal, subprocess, time
for child in ['trap "exit 130" INT; sleep 5', 'sleep 5']:
    p = subprocess.Popen(['bash', '-c', f"sh -c '{child}'; echo continued"],
                         process_group=0, stdout=subprocess.PIPE, text=True)
    time.sleep(1); os.killpg(p.pid, signal.SIGINT)
    print(repr(child), '->', p.communicate()[0].strip() or 'stopped')
PY
```

The trapping child must print `continued`, the killed one `stopped`.

## RT21 — `arrow-cast` formats a `date` or timestamp only to `262142-12-31`

**Claim.** `arrow-cast`'s display, and its cast to `Utf8`, of a `Date32` or
`Timestamp` value after `262142-12-31 23:59:59.999999` fails, though the
value is a valid `i32` or `i64`; every value up to it formats.

**Proof.** `chrono` 0.4.45, `src/naive/date/mod.rs`: `MAX_YEAR = (i32::MAX >>
13) - 1`, the year packed into `NaiveDate`'s high 19 bits, and `NaiveDate::MAX`
its last day; `arrow-cast` converts through `chrono` to format. Observed by
`every_extreme_is_held_by_arrow_or_recorded`
(`crates/datafusion-pgdump/tests/unrepresentable.rs`), `t_extremes` ids 14 and 15.

**Scope limit.** The upper end only: `chrono`'s lower end lies far below
PostgreSQL's 4713 BC. Other Arrow consumers are not claimed.

**Verified against:** `chrono` 0.4.45, `arrow-cast` 59.2.0.

**Relied on by:** [`decisions.md`](decisions.md), "D98" — the provider's
tier of unrepresentable values; and [`decisions.md`](decisions.md), "D96" — the count's engine tier, read off
`chrono::NaiveDate::MAX` by `pgdt_model::calendar_end`, which a cache
records and a build whose calendar ends elsewhere refuses where it holds a count.

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo nextest run -p datafusion-pgdump --test unrepresentable every_extreme_is_held_by_arrow_or_recorded
grep -n 'MAX_YEAR: i32' ~/.cargo/registry/src/*/chrono-$(cargo tree -i chrono -e normal --depth 0 | awk '{print substr($2,2)}')/src/naive/date/mod.rs
```

The test passes only while ids 14 and 15 sit either side of the bound.

## RT22 — A physical plan reports every expression it evaluates, and a rule appended last sees the plan that runs

**Claim.** `SessionState::create_physical_plan` hands the plan its
`QueryPlanner` builds to the session's physical optimizer rules in order and
runs what the last returns, a rule a `SessionStateBuilder` appends running
after every default one; every built-in `ExecutionPlan` reports through
`apply_expressions` each expression it evaluates, and a scalar subquery's
plan is a child of `ScalarSubqueryExec`. And a conjunct of a `WHERE` a
`TableProvider` answers `Exact` is moved into its `TableScan`'s `filters` and
left in no `Filter` above it, so no node DataFusion plans evaluates it.

**Proof.** DataFusion 55.1.0: `datafusion/core/src/physical_planner.rs`,
`DefaultPhysicalPlanner::create_physical_plan` then `optimize_physical_plan`,
looping over `session_state.physical_optimizers()`;
`datafusion/core/src/execution/session_state.rs`, `SessionStateBuilder::build`,
pushing `physical_optimizer_rules` after the defaults;
`datafusion/physical-plan/src/execution_plan.rs`, `apply_expressions`, a
required method; `datafusion/physical-plan/src/scalar_subquery.rs`,
`ScalarSubqueryExec::children`; `datafusion/optimizer/src/push_down_filter.rs`,
the `TableScan` arm, which keeps above the scan only the conjuncts answered
`Unsupported` or `Inexact`, and the volatile and subquery-holding ones.
Observed by `the_unrepresentable_function_finds_what_the_null_mode_nulls` and
`the_unrepresentable_function_refuses_where_datafusion_would_evaluate_it`
(`crates/datafusion-pgdump/tests/unrepresentable.rs`), the first planning under the
guard every use a scan answers and the second refusing every other, a scalar
subquery's included.

**Scope limit.** Plans reaching physical planning through the session's own
`create_physical_plan`, which `DataFrame` and SQL use, and built-in nodes; a
caller driving a `PhysicalPlanner` by hand, a rule appended after the guard,
and an embedder's own `ExecutionPlan` reporting fewer expressions than it
evaluates are not claimed.

**Verified against:** DataFusion 55.1.0.

**Relied on by:** [`decisions.md`](decisions.md), "D101" — `pgdump_unrepresentable`
refused at planning by a physical optimizer rule the embedder appends, which
walks every node's expressions and finds the function in none a scan answers.

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo nextest run -p datafusion-pgdump --test unrepresentable unrepresentable_function
```

Both tests pass only while the function is planned where a scan answers it
and refused wherever another node holds it.

## RT23 — zlib-rs's raw inflate stops at every block's end, saying where, takes no byte past a stream's end, and resumes before any static block's symbol

**Claim.** `inflate(Z_BLOCK)` through `libz-rs-sys`, over a raw deflate
stream, returns at the end of every block exactly once, `data_type` then
carrying `128`, `64` where the block was the final one, and in its low six
bits the reader's unused bits; it returns `Z_STREAM_END` holding no unused
bit, so the stream's next byte is the first it did not consume; and a stream
reset, primed with the bits of a byte past a bit offset (`inflatePrime`) and
given the preceding plaintext (`inflateSetDictionary`), decodes on from that
offset as the uninterrupted stream did — at a block's start, or before a
static block's symbol, a static block's three header bits primed ahead of the
byte's remaining ones, ten bits at most in one `inflatePrime`; and a decode
its output stops mid-block hands back, through `inflateGetDictionary`, the
plaintext it wrote, and goes on as the uninterrupted one does.

**Proof.** zlib-rs 0.6.8, `src/inflate.rs`: the `Mode::Type` arm leaves under
`Block`; `decoding_state` is the reader's bits plus `64` for
`IS_LAST_BLOCK` plus `128` in `Mode::Type`; `Mode::TypeDo` after the final
block calls `next_byte_boundary`; the slow path takes input a byte at a time
(`need_bits!`, `pull_byte`) and `inflate_fast` hands back its unused whole
bytes on exit (`return_unused_bytes`), so fewer than eight bits are held at
a block-end stop — a stop inside a `need_bits!` may hold more, as `zlib.h`
allows; `prime` and `set_dictionary` are what `inflatePrime` and
`inflateSetDictionary` call, `prime` taking up to 16 bits while the reader
holds at most 32; a fixed block's codes are its tables'
(`inffixed_tbl`), whoever read its header; and the window is updated from
whatever a call wrote, a stop for want of output included. zlib's own `zlib.h` states the same `data_type`
contract. Observed by `the_index_is_one_whatever_the_buffers`
(`crates/pgdt-gzip-seek/src/forward/tests.rs`), every pallet decoding alone in
`crates/pgdt-gzip-seek/src/pallet/tests.rs`, and
`a_member_s_end_is_found_at_every_place_in_a_supply`
(`crates/pgdt-gzip-seek/src/engine/tests.rs`), whose decode panics where a stream
ends holding a bit; and `a_static_block_is_checkpointed_at_the_spacing` and
`a_static_block_between_dynamic_ones_is_checkpointed_inside_it`
(`crates/pgdt-gzip-seek/src/forward/tests.rs`), every pallet beginning or ending
before a static block's symbol decoding alone to the pass's plaintext.

**Scope limit.** Raw deflate (`windowBits` −15) alone; the gzip and zlib
modes and `Z_TREES` are not claimed — zlib-rs 0.6.8 under `Z_TREES` reads a
stored block's lengths again after its header stop (observed, `invalid stored
block lengths`), so the engine reads a block's type itself. A block
boundary's offset is computed from all six bits, so fewer than eight there is
not relied on.

**Verified against:** zlib-rs 0.6.8, `libz-rs-sys` 0.6.8.

**Relied on by:** [`decisions.md`](decisions.md), "D128" — a checkpoint's
place a function of the file alone, and a pallet resumed from its checkpoint and
window; `crates/pgdt-gzip-seek/src/engine.rs`, which
reads a member's trailer from the byte after its deflate data and a block's
type from the bytes a stop's unused bits came from, and the input after them
where the header runs past them; D118.

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo nextest run -p pgdt-gzip-seek
```

The suite passes only while every buffer size gives one index and every pallet
decodes alone to the forward pass's plaintext.

## RT24 — a file `tempfile::tempfile_in` makes has no name, and is reclaimed when its last descriptor closes

**Claim.** On Linux, `tempfile::tempfile_in(dir)` returns a file that no
name in `dir` reaches once it returns — opened `O_TMPFILE`, or, where the
filesystem refuses that, created under a random name and unlinked before it
returns — so its storage is freed when the process's last descriptor on it
closes, a kill included, and no other process opens it by path; and
`std::env::temp_dir()` is `TMPDIR` where it is set, and `/tmp` otherwise.

**Proof.** tempfile 3.27.0, `src/file/imp/unix.rs`: `create` opens `dir`
with `O_TMPFILE`, falling back on `EOPNOTSUPP`, `EISDIR` or `ENOENT` to
`create_unix`, whose `create_unlinked` opens `O_CREAT | O_EXCL` at mode
`0600` and removes the path; `open(2)`'s `O_TMPFILE` and `unlink(2)` state
the reclamation. Rust 1.98.0, `library/std/src/sys/paths/unix.rs`'s
`temp_dir`. Observed by `a_first_pass_keeps_its_windows_where_it_is_told`
(`crates/pgdt-io/src/source/compressed/deflate/first_pass/tests.rs`), which
finds the directory empty while the pass reads its windows back.

**Scope limit.** The fallback leaves a name between its create and its
unlink, so a kill inside that window can leave a `.tmp` file behind on a
filesystem without `O_TMPFILE`; nothing reads one. The fallback's unlink is
best-effort (`let _ = fs::remove_file(path)`): where it fails, the file is
returned still named — an NFS client renaming an open unlinked file to
`.nfsXXXX` until its last descriptor closes being the kernel's own case.

**Verified against:** tempfile 3.27.0, Rust 1.98.0, Linux 7.2.

**Relied on by:** [`decisions.md`](decisions.md), "D115" — the file a
first pass keeps its windows in where no cache takes them, which orphans
nothing and has no name for the cache's identity checks to cover.

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo nextest run -p pgdt-io --features http,test-support first_pass
rg -n "O_TMPFILE|TMPFILE|fn create_unlinked" "$(cargo metadata --format-version 1 | jq -r '.packages[] | select(.name == "tempfile") | .manifest_path' | xargs dirname)/src/file/imp/unix.rs"
```

The test passes only while the pass's directory stays empty; the
search shows `create` still opening `O_TMPFILE` first and unlinking in its
fallback.

## RT25 — DataFusion has no hidden column: a wildcard expands to every field of a table's one schema

**Claim.** A `TableProvider` states one schema, `TableProvider::schema`,
and `SELECT *` expands to every field of it but the `USING` columns a join
folds and those the query's own `EXCLUDE`/`EXCEPT` names. No column can be
declared that a scan produces and a wildcard leaves out: the nearest thing,
a file source's virtual columns, is appended to the schema queries see.

**Proof.** DataFusion 55.1.0: `datafusion/session/src/table.rs`,
`TableProvider::schema`, the trait's one schema;
`datafusion/expr/src/utils.rs`, `expand_wildcard`, whose skip list is
`exclude_using_columns` and `get_excluded_columns` alone;
`datafusion/datasource/src/table_schema.rs`, `TableSchema::table_schema`,
"the complete schema that will be seen by queries", virtual columns last in
it. Source alone; no run observes it.

**Scope limit.** Unqualified and qualified wildcards over a table, through
SQL or a `DataFrame`. A column an embedder hides by its own projection, a
view over the table, is not claimed: that is a second table, not a hidden
column of the first.

**Verified against:** DataFusion 55.1.0.

**Relied on by:** [`decisions.md`](decisions.md), "D101" — a companion column
carrying the unrepresentable test, rejected because every `SELECT *` would
show it.

**Re-verify:**

```sh
src() { cargo metadata --format-version 1 | jq -r --arg n "$1" '.packages[] | select(.name == $n) | .manifest_path' | xargs dirname; }
grep -n -A19 '^pub fn expand_wildcard' "$(src datafusion-expr)/src/utils.rs"
grep -n 'seen by queries' "$(src datafusion-datasource)/src/table_schema.rs"
rg -n -i 'hidden.?col|metadata.?col|system.?col' "$(src datafusion-expr)/src" "$(src datafusion-sql)/src" "$(src datafusion-session)/src"
```

It holds while `expand_wildcard` skips only the two lists above, the table
schema still names its virtual columns as seen by queries, and the search
finds nothing.

## RT26 — the zlib API's `inflate` writes its plaintext whatever its output buffer held

**Claim.** `inflate` through the zlib API, under each engine `pgdt-gzip-seek`
builds, writes exactly the bytes it reports — `avail_out`'s fall — from
`next_out` on, and each is the stream's plaintext whatever the buffer held
before the call: no byte it reports is taken from one it did not write in
that call, so a buffer never initialized may be handed it and its reported
prefix read.

**Proof.** zlib-rs 0.6.8, `src/inflate.rs`'s `inflate`: the output is a
`Writer` made by `Writer::new_uninit` over `next_out`, a slice of
`MaybeUninit<u8>` whose `filled` count is what `avail_out` reports;
`src/inflate/writer.rs`'s `copy_match_help` takes a match's source from the
buffer behind its `filled` end, a chunked copy's overrun past the match
landing beyond `filled`. Stock zlib's `inffast.c` and zlib-ng's
`inffast_tpl.h`, as `libz-sys` 1.1.30 bundles them, take a match from the
output only back to `beg`, the call's first `next_out`, the window holding
everything before it. Observed by
`a_step_appending_to_spare_capacity_decodes_as_one_into_a_slice`
(`crates/pgdt-gzip-seek/src/engine/tests.rs`) and every reach's decode in
`crates/pgdt-gzip-seek/src/reach/tests.rs` and `crates/pgdt-gzip-seek/src/parallel/tests.rs`,
each writing into a vector's spare capacity, under each of the three
engines' features.

**Scope limit.** Raw inflate under `Z_BLOCK`, as RT23. What a call leaves
past the bytes it reports is not claimed, and nothing reads it.

**Verified against:** zlib-rs 0.6.8, `libz-rs-sys` 0.6.8; `libz-sys` 1.1.30's
bundled zlib and zlib-ng.

**Relied on by:** `crates/pgdt-gzip-seek/src/zlib.rs`'s `Out`, through which a
taken reach's decode (`crates/pgdt-gzip-seek/src/reach.rs`) writes into a buffer
nothing zeroed.

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo nextest run -p pgdt-gzip-seek
python3 scripts/release.py run -- cargo nextest run -p pgdt-gzip-seek --no-default-features --features zlib-ng
python3 scripts/release.py run -- cargo nextest run -p pgdt-gzip-seek --no-default-features --features zlib
src() { cargo metadata --format-version 1 | jq -r --arg n "$1" '.packages[] | select(.name == $n) | .manifest_path' | xargs dirname; }
grep -n 'new_uninit' "$(src zlib-rs)/src/inflate.rs"
grep -n 'beg = ' "$(src libz-sys)/src/zlib/inffast.c" "$(src libz-sys)/src/zlib-ng/inffast_tpl.h"
```

The suites pass only while every reach's decode written into spare capacity
is the file's plaintext; the searches show zlib-rs's output still made
uninitialized and the C engines' match source still bounded by `beg`.

## RT27 — `/proc` names a process's affinity, and sysfs each CPU's core

**Claim.** On Linux, `/proc/self/status`'s `Cpus_allowed_list` is the
process's affinity mask as a CPU list (`0-3,8`), a container's cpuset
included, and each online CPU's
`/sys/devices/system/cpu/cpu<N>/topology/core_cpus_list` lists the hardware
threads sharing its core, `thread_siblings_list` being the same list under
its older name. So the distinct lists among the allowed CPUs are the
physical cores the process may run on, a core counting once however many of
its threads are allowed.

**Proof.** `fs/proc/array.c`'s `task_cpus_allowed` prints
`Cpus_allowed_list:\t%*pbl` of `task->cpus_mask`, the mask
`sched_setaffinity` and a cpuset set. `drivers/base/topology.c` defines both
`core_cpus_list` and `thread_siblings_list` by
`define_siblings_read_func(…, sibling_cpumask)`, one mask under two names,
and adds and removes a CPU's `topology` group at `CPUHP_TOPOLOGY_PREPARE`
(`topology_add_dev`, `topology_remove_dev`), so an offline CPU has none.
`Documentation/ABI/stable/sysfs-devices-system-cpu` gives
`thread_siblings_list` as `core_cpus_list`'s deprecated name. Observed, on
a host of 12 cores of two threads, CPU `n` and `n + 12` sharing one, the
container's `/sys` showing the host's topology:

| run | `Cpus_allowed_list` | `nproc` | cores among them |
|---|---|---|---|
| `--cpuset-cpus=0,5,12` | `0,5,12` | 3 | 2 |
| `--cpuset-cpus=0-11` | `0-11` | 12 | 12 |
| `--cpuset-cpus=0-23` | `0-23` | 24 | 12 |

**Scope limit.** `/proc/self` names the thread-group leader, so a thread
re-pinned alone is not seen; `std`'s `available_parallelism` reads the
calling thread's mask (`RT7`). The mask is `cpus_mask` before the kernel
intersects it with the active CPUs, so an offline CPU in it is listed, and
skipped for having no topology. A CPU quota is not a core count, and is
`RT7`'s, so the caller takes the smaller of the two. Off Linux, or without
`/proc` or `/sys`, nothing is read and the caller keeps `RT7`'s count.

**Verified against:** Linux 7.2.9-arch1-1 (observed) and v7.1 (source);
nerdctl 2.4.1 / containerd v2.4.1.

**Relied on by:** [`decisions.md`](decisions.md), "I/O, memory and
parallelism" — a local gzip first pass's worker default where its rows are
passed by, capped at the physical cores within the affinity
(`crates/pgdt-io/src/cores.rs`).

**Re-verify.** Run each cpuset and count the cores among the CPUs it allows:

```sh
for c in 0,5,12 0-11 0-23; do
  docker run --rm --memory 256m --cpuset-cpus=$c docker.io/library/debian:stable-slim sh -c '
    grep Cpus_allowed_list /proc/self/status; nproc
    grep Cpus_allowed_list /proc/self/status | cut -f2 | tr , "\n" |
      awk -F- "{ for (n = \$1; n <= (NF > 1 ? \$2 : \$1); n++) print n }" |
      while read n; do cat /sys/devices/system/cpu/cpu$n/topology/core_cpus_list; done |
      sort -u | wc -l'
done
python3 scripts/release.py run -- cargo nextest run -p pgdt-io cores
```

On a host of the table's shape each run prints its row; on another, the
last count is the cores its sibling lists give the allowed CPUs.
`crate::cores::tests` holds the reading against a built tree.

## RT28 — a tokio runtime shutting down drops every task before its wait for its blocking threads ends

**Claim.** Dropping a tokio `Runtime`, of either flavour, waits for every
blocking thread it started, with no timeout, and drops every task spawned on
it that has not finished, its future with it, before that wait ends: a
current-thread runtime before the wait starts, a multi-thread one on its
workers, threads of the same pool the wait joins. So a blocking thread
waiting on a channel whose last sender a task holds sees the channel close,
and the shutdown waits only for what it was running.

**Proof.** tokio 1.53.1, `src/runtime/runtime.rs`: `Runtime`'s `Drop` calls
the scheduler's `shutdown` before its fields drop, `blocking_pool` last.
`scheduler/current_thread/mod.rs`'s `shutdown2` calls
`owned.close_and_shutdown_all`; on the multi-thread flavour each worker's
`pre_shutdown` does (`scheduler/multi_thread/worker.rs`), its workers being
threads of the same blocking pool. `runtime/blocking/pool.rs`: `BlockingPool`'s
`Drop` calls `shutdown(None)`, which joins every worker thread. Observed by
`a_runtime_shuts_down_at_once_with_a_pass_left_unretired` and
`a_pass_reads_on_across_two_runtimes`
(`crates/pgdt-io/src/kept/tests.rs`),
on both flavours.

**Scope limit.** A runtime dropped, not one shut down by
`shutdown_timeout` or `shutdown_background`, which bound or skip the wait.

**Verified against:** tokio 1.53.1.

**Relied on by:** [`decisions.md`](decisions.md), "D126" and "D281" — a
local first pass's kept frontier thread and each reader's, whose channel's one
sender a parked task holds (`crates/pgdt-io/src/kept.rs`).

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo nextest run -p pgdt-io --features http,test-support kept
src="$(cargo metadata --format-version 1 | jq -r '.packages[] | select(.name == "tokio") | .manifest_path' | xargs dirname)/src/runtime"
grep -n 'close_and_shutdown_all' "$src/scheduler/current_thread/mod.rs" "$src/scheduler/multi_thread/worker.rs"
grep -n 'self.shutdown(None)' "$src/blocking/pool.rs"
```

The tests pass only while each runtime's drop returns with the kept thread
left unretired; the searches show both flavours still shutting their tasks
down and the pool's drop still waiting with no timeout.

## RT29 — `mremap` grows an anonymous mapping by moving its pages, and `munmap` returns them at once

**Claim.** On Linux, `mremap(old, old_size, new_size, flags)` growing a
private anonymous mapping — in place, or moved by `MREMAP_MAYMOVE` with or
without `MREMAP_FIXED` — keeps every page already written, at the address it
returns, without copying their bytes — it changes the mapping between virtual
addresses and pages — and a
page of the mapping is resident only once written; `munmap` frees the
mapping's pages when it returns, with no delay a later call must reach. So a
line grown that way holds its written pages and no outgrown copy, and none
past its drop.

**Proof.** Documentation: man-pages 6.19, `mremap(2)` ("changes the mapping
between virtual addresses and memory pages. This can be used to implement a
very efficient realloc(3)"), `mmap(2)` (`MAP_ANONYMOUS`, zero-filled on
demand), `munmap(2)`. Observed by `runs/p33.10-line-mapping/` (`probe.sh`,
`log`): a one-worker parse over four consecutive lines of I71's bound peaks at
about one line plus the process's base.

**Scope limit.** Linux alone: macOS has no `mremap` (P34). Resident is counted
in pages, and where transparent huge pages back the mapping, in huge pages;
what keeps them across a growth is RT30's. A strict overcommit
(`vm.overcommit_memory = 2`) charges the mapped length, which the grower keeps
under one step past the bytes written.

**Verified against:** Linux 7.2.9 (x86-64), man-pages 6.19.

**Relied on by:** [`decisions.md`](decisions.md), "D139" — a carried line
past its chunk (`crates/pgdt-dump/src/scan/chunked/line.rs`, `LineMapping`).

**Re-verify:**

```sh
man 2 mremap | col -b | grep -n 'efficient realloc'
cd runs/p33.10-line-mapping && bash probe.sh parse
```

The search shows `mremap(2)` still describing a remap, not a copy; the probe's
peak stays near one line plus the base, as its falsifiers state.

## RT30 — a PMD-aligned anonymous mapping keeps its transparent huge pages across `mremap`

**Claim.** On Linux built with transparent huge pages,
`/sys/kernel/mm/transparent_hugepage/hpage_pmd_size` names the PMD huge page
in bytes. Under THP `enabled = always`, a fault in a private anonymous mapping
at an address whose PMD-aligned huge page lies wholly inside the mapping is
backed by a huge page where one is free. `mremap` moving such a mapping
between two PMD-aligned addresses moves each huge PMD whole rather than
splitting it; with `MREMAP_FIXED` it first unmaps whatever the target held;
and without `MREMAP_MAYMOVE` it fails with `ENOMEM` where it cannot grow in
place, changing nothing. So a mapping kept aligned to the PMD huge page and
grown in whole ones is backed and freed in huge pages, moved or not.

**Proof.** Upstream source, `mm/mremap.c` at Linux's `master` of 2026-11-01:
`move_page_tables` moves a huge PMD by `move_pgt_entry(…, HPAGE_PMD, …)` only
when `get_extent` returns `HPAGE_PMD_SIZE`, which needs both addresses on a
PMD boundary, and calls `split_huge_pmd` otherwise; `mremap_to` calls
`do_munmap` on the target first; `expand_vma` returns `-ENOMEM` without
`MREMAP_MAYMOVE`. Documentation: `Documentation/admin-guide/mm/transhuge.rst`
(`hpage_pmd_size`; the `enabled` policy). Observed by
`runs/p33.12-line-steps/` (`probe.sh`, `log`): a line grown by
`LineMapping` and moved three to eight times is backed by huge pages as fully
as one written into a mapping sized for it, at every length the probe reads.

**Scope limit.** Whether a step is backed by a huge page is the host's: under
`madvise` or `never`, faulted in base pages; under `always`, only where a free
2 MiB block exists, `defrag`'s policy deciding whether the fault compacts for
one (the probe's `buddyinfo-after-growth.txt`: short of a 1 GiB line's 512
blocks, both legs fell back alike, and after `vm.compact_memory` both were
backed whole). A PMD huge page past 2 MiB (a 16 KiB or
64 KiB base-page arm64 kernel) is not stepped in (D139).

**Verified against:** Linux 7.2.9 (x86-64), `mm/mremap.c` at `master`,
2026-11-01.

**Relied on by:** [`decisions.md`](decisions.md), "D139" — a carried line's
steps and alignment (`crates/pgdt-dump/src/scan/chunked/line.rs`, `step`,
`LineMapping::move_to_grow`).

**Re-verify:**

```sh
cat /sys/kernel/mm/transparent_hugepage/hpage_pmd_size
curl -s https://raw.githubusercontent.com/torvalds/linux/master/mm/mremap.c \
  | grep -nE 'extent == HPAGE_PMD_SIZE|split_huge_pmd|do_munmap\(mm, vrm->new_addr|MREMAP_MAYMOVE\)\)'
cd runs/p33.12-line-steps && bash probe.sh growth
```

The searches show a huge PMD still moved whole at a full extent and split
otherwise; the probe's `remap` leg stays as fully backed as `sized`, as its
falsifiers state.

## RT31 — libzstd seeds a decode from a zstd-format dictionary's tables, offsets and content, and an RLE table from none

**Claim.** A zstd-format dictionary (magic `0xEC30A437`) loaded into a
decoding context (`ZSTD_DCtx_loadDictionary`) seeds every frame decoded after
it: its Huffman tree description becomes the literals table a `Treeless`
section reuses, its offsets', match lengths' and literal lengths' FSE
descriptions, in that order, the sequence tables `Repeat_Mode` reuses, its
three repeat offsets the frame's, each held to no more than the content's
length, and its content the history the first block's matches reach into; a
frame stating no dictionary ID is not checked against the dictionary's. A
sequence table a block states as RLE is built with a table log of zero, so a
block repeating it reads its state with no bits, while every FSE description
states an accuracy log of at least five, so no dictionary seeds what a repeat
of an RLE table reads. libzstd's encoder repeats a table it chose as RLE or
predefined only in the sub-blocks `ZSTD_c_targetCBlockSize` cuts a block
into, every one after the first repeating all three; a whole block repeats
only a table it described.

**Proof.** Upstream source, zstd 1.5.7 as `zstd-sys` 2.1.0+zstd.1.5.7 vendors
it: `lib/decompress/zstd_decompress.c`, `ZSTD_loadDEntropy` (the order, and
`rep > dictContentSize` refused) and `ZSTD_decompress_insertDictionary`
(`litEntropy = fseEntropy = 1`, then `ZSTD_refDictContent`), and
`ZSTD_decodeFrameHeader`'s `dictionary_wrong` only where the frame states an
ID; `lib/decompress/zstd_decompress_block.c`, `ZSTD_buildSeqTable_rle`
(`tableLog = 0`) and `ZSTD_initFseState`, which reads `tableLog` bits;
`lib/common/entropy_common.c`, `FSE_readNCount` (`(bitStream & 0xF) +
FSE_MIN_TABLELOG`); `lib/compress/zstd_compress_sequences.c`,
`ZSTD_selectEncodingType`, which sets `FSE_repeat_none` on choosing `set_rle`
or `set_basic`, and `lib/compress/zstd_compress_superblock.c`,
`ZSTD_compressSubBlock_sequences`, writing `set_repeat` for every table once
`writeSeqEntropy` is cleared after the first sub-block. Observed by `crates/pgdt-zstd-seek/tests/resume.rs`: every
boundary of frames written in every table mode resumes to libzstd's whole
decode, `an_rle_table_as_a_one_symbol_distribution_does_not_resume`
refuses the block a dictionary's one-symbol table misreads, and
`libzstd_s_sub_blocks_resume_after_a_repeated_rle_table` finds libzstd's own
sub-blocks repeating an RLE table and resumes before each.

**Scope limit.** Decoding through the streaming API, a dictionary loaded by
copy; a dictionary referenced, a prefix, or one of several selected by ID is
not claimed.

**Verified against:** `zstd-sys` 2.1.0+zstd.1.5.7, through `zstd-safe` 8.0.0.

**Relied on by:** [`decisions.md`](decisions.md), "D283" — a checkpoint
resumed as a dictionary (`crates/pgdt-zstd-seek/src/dictionary.rs`), and the
block repeating an RLE table restated (`crates/pgdt-zstd-seek/src/block.rs`).

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo nextest run -p pgdt-zstd-seek
```

The suite passes only while every boundary resumes and the one-symbol table
still misreads; the second failing means the restatement may be dropped.

## RT32 — `lz4_flex`'s block decoder refuses a malformed block within the slices it is given, and reads a match reaching before its output from the dictionary

**Claim.** `lz4_flex::block::decompress_into_with_dict(input, output, ext_dict)`,
built without `safe-decode`, reads only `input` and `ext_dict` and writes only
`output`, answering an error for a block whose literal or match runs past
either end or whose match offset reaches before `ext_dict`; it answers how
many bytes it wrote, and a match reaching before `output`'s start is copied
from the end of `ext_dict`.

**Proof.** Upstream source, `lz4_flex` 0.14.0: `src/block/decompress.rs`,
`decompress_internal`, whose bounds checks on every literal, match and integer
read, all but the fast loop's match offset marked "could be skipped with
unchecked-decode", stand under no `cfg`, no feature
skipping them since 0.11, whose migration note in the crate's README retires
`checked-decode`, and
`decompress_into_with_dict`, which passes `ext_dict` as the history behind
`output`. Observed by `crates/pgdt-lz4-seek/tests/index.rs`:
`a_linked_block_needs_its_window` holds every pallet's window of a linked frame
to the plaintext before it, and fails a pallet handed zeros instead; the
pallets decoded from their windows are its other tests' (`check_pallets`).

**Scope limit.** The block API alone; `lz4_flex`'s frame reader is not
claimed, and nothing here builds with `safe-decode`, which arrow's IPC reader
in the same binary would then take too.

**Verified against:** `lz4_flex` 0.14.0.

**Relied on by:** [`decisions.md`](decisions.md), "D284" — every lz4 block
`pgdt-lz4-seek` decodes (`crates/pgdt-lz4-seek/src/engine.rs`), a malformed
file being an error and never a read out of bounds.

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo nextest run -p pgdt-lz4-seek
rg -n 'could be skipped with unchecked-decode' "$(cargo metadata --format-version 1 | jq -r '.packages[] | select(.name == "lz4_flex") | .manifest_path' | xargs dirname)/src/block/decompress.rs"
```

The second must still find the checks, and no feature named in its
`Cargo.toml` may remove them.

## RT33 — libzstd's streaming decode, fed a frame a block at a time, writes each block whole before the next and answers zero at the frame's end

**Claim.** `ZSTD_decompressStream`, fed a frame's header and then each block's
header and body whole and nothing past them, decodes the block and writes all
of its plaintext, given room, before it takes another byte; holding back the
frame's last input byte while plaintext of the last block is unwritten,
released once it is written. It answers zero once the frame's last block, and
the content checksum where the header states one, is taken and every byte
written, and compares that checksum there, and a stated content size where
the last block is not empty.

**Proof.** Upstream source, zstd 1.5.7 as `zstd-sys` 2.1.0+zstd.1.5.7 vendors
it: `lib/decompress/zstd_decompress.c`, `ZSTD_decompressStream` — `zdss_read`
and `zdss_load` take `ZSTD_nextSrcSizeToDecompress` bytes, a block's header
then its body, and decode it whole (`ZSTD_decompressContinueStream`), then
`zdss_flush` writes it before `zdss_read` asks again; the result's
`nextSrcSizeHint == 0` arm returns zero once output is flushed and keeps the
hostage byte otherwise; `ZSTD_decompressContinue`'s `ZSTDds_checkChecksum`,
and its `frameContentSize` comparison in `ZSTDds_decompressLastBlock` alone,
which an empty last block ends the frame without reaching. Observed by
`crates/pgdt-zstd-seek/tests/index.rs`, one of whose passes is fed a frame down
to a byte of input and of room at a time, libzstd taking each block whole.

**Scope limit.** A context with `ZSTD_d_stableOutBuffer` off, the default;
skippable and legacy frames are not fed to it. A raw block fed in pieces is
written as each arrives (`ZSTD_nextSrcSizeToDecompressWithInputSize`), and a
stated size beside an empty last block is not compared, which
`pgdt_zstd_seek` compares itself (`Engine::end_frame`).

**Verified against:** `zstd-sys` 2.1.0+zstd.1.5.7, through `zstd-safe` 8.0.0.

**Relied on by:** [`decisions.md`](decisions.md), "D286" — a block's length
held to its walk's, and a frame's end
(`crates/pgdt-zstd-seek/src/engine.rs`, `engine/decoder.rs`); a libzstd that
held a block back would be refused as disagreeing with the walk, never read
wrong.

**Re-verify:**

```sh
python3 scripts/release.py run -- cargo nextest run -p pgdt-zstd-seek
```

## RT34 — libzstd declares a 2 MiB window for a level-3 stream of unknown size, and 128 MiB in long mode

**Claim.** A libzstd stream compressed at level 3 whose size is not pledged,
the first call `ZSTD_e_continue`, declares windowLog 21, a 2 MiB window, in a
frame header stating no content size; with long-distance matching enabled and
no window set, windowLog 27, 128 MiB.

**Proof.** Upstream source, zstd 1.5.7 as `zstd-sys` 2.1.0+zstd.1.5.7 vendors
it: `lib/compress/clevels.h`, `ZSTD_defaultCParameters[0]`'s level-3 row
(`W` 21), the table for an unknown size;
`lib/compress/zstd_compress.c`, `ZSTD_getCParamsFromCCtxParams`, where an
enabled LDM sets `ZSTD_LDM_DEFAULT_WINDOW_LOG`, which `zstd_ldm.h` defines as
`ZSTD_WINDOWLOG_LIMIT_DEFAULT`, 27 (`zstd.h`). Observed by `crates/pgdt-io`'s
`pg_dump_s_zstd_plain_dump_is_one_frame_of_the_shape_the_tests_write`: the
`zstd` crate's level-3 stream and long stream declare those windows, and so do
`pg_dump`'s frames, written over the `postgres:*-trixie` images' libzstd
1.5.7.

**Scope limit.** The writer's libzstd: a user's `pg_dump` linked against
another release may declare another window, which D286 reads from the header
rather than assuming. A level other than 3 declares its own row's.

**Verified against:** `zstd-sys` 2.1.0+zstd.1.5.7; Debian trixie's
`libzstd1` 1.5.7+dfsg-1, observed.

**Relied on by:** [`decisions.md`](decisions.md), "D286" — twelve windows of
`pg_dump`'s default frame being D113's spacing, so its pallets are gzip's, and a
long frame's twelve times 128 MiB; `crates/pgdt-io/src/test_support.rs`,
`zstd_frame`, written as `pg_dump`'s.

**Re-verify:**

```sh
z="$(cargo metadata --format-version 1 | jq -r '.packages[] | select(.name == "zstd-sys") | .manifest_path' | xargs dirname)/zstd/lib"
grep -A5 '"default" - for any srcSize' "$z/compress/clevels.h" | grep 'level  3'
grep -n 'enableLdm == ZSTD_ps_enable) cParams.windowLog' "$z/compress/zstd_compress.c"
grep -n 'define ZSTD_LDM_DEFAULT_WINDOW_LOG' "$z/compress/zstd_ldm.h"
grep -n 'define ZSTD_WINDOWLOG_LIMIT_DEFAULT' "$z/zstd.h"
python3 scripts/release.py run -- cargo nextest run -p pgdt-io pg_dump_s_zstd
```

## RT35 — the seekable format's seek table ends the file, lists every frame before it, and checks each by its plaintext's XXH64

**Claim.** A file in zstd's seekable format ends with a skippable frame of
magic `0x184D2A5E` whose length field counts its entries and its footer; the
footer, the file's last nine bytes, is a little-endian entry count, a
descriptor byte whose bit 7 says each entry carries a checksum and whose bits
2–6 are reserved and zero, and the magic `0x8F92EAB1`. Each entry is a
little-endian compressed length, plaintext length and, where flagged, the low
32 bits of the XXH64, seed zero, of the frame's plaintext; the compressed
lengths' running sum is each next frame's offset from the file's start, and an
entry may list a skippable frame, its plaintext length zero.

**Proof.** Upstream source, zstd 1.5.7 (not in `zstd-sys`, which vendors
`lib/` alone): `contrib/seekable_format/zstd_seekable_compression_format.md`,
version 0.1.0; `contrib/seekable_format/zstdseek_compress.c`,
`ZSTD_seekable_writeSeekTable` (`ZSTD_MAGIC_SKIPPABLE_START | 0xE`) and
`ZSTD_seekable_endFrame` (`XXH64_digest(...) & 0xFFFFFFFFU`, the state reset
at seed 0); `zstdseek_decompress.c`, `ZSTD_seekable_loadSeekTable` (the
reserved bits refused, `cOffset` summed from zero). Observed by
`crates/pgdt-zstd-seek/tests/seekable.rs`: `zeekstd` 0.6.2's files read as
the claim lays them out, and a table rewritten with checksums computed by
`twox-hash`'s XXH64 checks every frame `zeekstd` wrote.

**Scope limit.** The table at the file's end, the format's own placement:
`zeekstd`'s `Format::Head`, a table at a stand-alone file's start, is not
read. `zeekstd` writes no entry checksum, so the checksum half is observed
against our own writer and the C source alone.

**Verified against:** zstd's `v1.5.7` tag; `zeekstd` 0.6.2.

**Relied on by:** [`decisions.md`](decisions.md), "D290" — the index read from
the table (`crates/pgdt-zstd-seek/src/seekable.rs`) and each frame held to its
entry (`crates/pgdt-zstd-seek/src/entries.rs`, `engine/listed.rs`); "D292" — a
fetched file's footer, and its table where the footer states checksums, read
before its first pass, which is held to them (`crates/pgdt-io/src/source/compressed/zstd/seekable.rs`, `fetch_table`).

**Re-verify:**

```sh
u=https://raw.githubusercontent.com/facebook/zstd/v1.5.7/contrib/seekable_format
curl -s "$u/zstd_seekable_compression_format.md" | grep -n -e 0x184D2A5E -e 0x8F92EAB1 -e 'least significant 32 bits'
curl -s "$u/zstdseek_compress.c" | grep -n -e 'XXH64_digest' -e 'MAGIC_SKIPPABLE_START | 0xE'
curl -s "$u/zstdseek_decompress.c" | grep -n -e 'check reserved bits' -e 'cOffset += '
python3 scripts/release.py run -- cargo nextest run -p pgdt-zstd-seek --test seekable
```

## RT36 — libzstd's streaming decode, fed a block whole, decodes it from the caller's bytes, buffering past the window two blocks and their overlength

**Claim.** `ZSTD_decompressStream`, in its default buffered-output mode, holds
one allocation for a frame, sized afresh only where it is too small or has
long been too large: an input buffer of the frame's largest block, and an
output buffer of the window, two blocks and `WILDCOPY_OVERLENGTH` (32 bytes)
twice, or of a stated content size where that is smaller. Fed a block's header and body whole in one call, it decodes each
from the caller's bytes and never writes the input buffer, which only a piece
arriving across calls is copied into.

**Proof.** Upstream source, zstd 1.5.7 as `zstd-sys` 2.1.0+zstd.1.5.7 vendors
it: `lib/decompress/zstd_decompress.c`, `ZSTD_decodingBufferSize_internal`
(`neededRBSize = windowSize + (blockSize * 2) + (WILDCOPY_OVERLENGTH * 2)`,
then `MIN(frameContentSize, neededRBSize)`); `ZSTD_DCtx_isOversizedTooLong`;
`ZSTD_decompressStream`'s `zdss_loadHeader` arm, sizing `inBuff` at
`fParams.blockSizeMax` and `outBuff` beside it in one `ZSTD_customMalloc`;
its `zdss_read` arm, `/* decode directly from src */` where the input holds
the bytes `ZSTD_nextSrcSizeToDecompressWithInputSize` asks, `zdss_load`
copying into `inBuff` only otherwise; `lib/common/zstd_internal.h`,
`WILDCOPY_OVERLENGTH`. Not observed: no test reads what libzstd's buffers
hold.

**Scope limit.** A context with `ZSTD_d_stableOutBuffer` off, the default, fed
whole blocks as RT33's scope says; a caller feeding a block in pieces fills
the input buffer.

**Verified against:** `zstd-sys` 2.1.0+zstd.1.5.7.

**Relied on by:** `crates/pgdt-zstd-seek/src/frame.rs`, `decoder_bytes` —
libzstd's two blocks and their overlength charged, its input buffer not
([`decisions.md`](decisions.md), "D287"; `engine.rs` feeds every block whole).
A libzstd writing that buffer would hold a block past the charge, which no
resident reading resolves, a block being below a peak's resolution: this
proof, re-verified at each `zstd-sys` upgrade, is the only check.

**Re-verify:**

```sh
z="$(cargo metadata --format-version 1 | jq -r '.packages[] | select(.name == "zstd-sys") | .manifest_path' | xargs dirname)/zstd/lib"
grep -n 'neededRBSize = windowSize' "$z/decompress/zstd_decompress.c"
grep -n 'decode directly from src' "$z/decompress/zstd_decompress.c"
grep -n 'neededInBuffSize = MAX(zds->fParams.blockSizeMax' "$z/decompress/zstd_decompress.c"
grep -n 'define WILDCOPY_OVERLENGTH' "$z/common/zstd_internal.h"
```

## RT37 — `File::try_lock` is `flock`'s exclusive lock: the open file's, never waited for, and gone with its last descriptor

**Claim.** On Linux, `std::fs::File::try_lock` asks for `flock(2)`'s exclusive
lock without waiting. The lock is the open file's, not the process's: a second
open of the file is refused it, in the same process as in another, until every
descriptor duplicated from the first is closed, a kill included, or one unlocks
it. It is on the inode, so a file put at a locked one's path is not locked by
that. On a local filesystem it is advisory, stopping no read, write or rename.

**Proof.** Rust 1.98.0, `library/std/src/sys/fs/unix.rs`, `try_lock`:
`flock(fd, LOCK_EX | LOCK_NB)`, `EWOULDBLOCK` answered as `WouldBlock` and
any other errno as `Error`. `flock(2)`: "Locks created by flock() are
associated with an open file description", released "when all such file
descriptors have been closed". Linux v7.1, `fs/locks.c`,
`SYSCALL_DEFINE2(flock, …)`: a filesystem's own `f_op->flock` where it has one.
Observed on tmpfs and overlayfs (`runs/p54.5-smb-lock-probe/result.txt`).

**Scope limit.** A network filesystem answers for itself, none observed here.
**NFS** emulates it by a byte-range lock on the server (`fs/nfs/file.c`,
`nfs_flock`), so an exclusive one wants the file open for writing, and
`local_lock` keeps it from other hosts. **SMB** does too from Linux 5.5, and
there the lock is mandatory, "any IO on a locked file will always fail with
EACCES when done from a separate file descriptor" (`flock(2)`), unless mounted
`nobrl`; a lock another holds is refused as `EACCES`, not `EWOULDBLOCK`
(`fs/smb/client/file.c`, "-EACCES, if there is a lock that prevents us and wait
is false"). `std` says the call under `try_lock` "may change in the future".

**Verified against:** Rust 1.98.0, Linux 7.3.5 (observed), v7.1 (source read).

**Relied on by:** [`decisions.md`](decisions.md), "D317" — one run writing a
cache at a time, a killed one leaving no lock. `crates/pgdt-dump/src/cache/writer.rs`
reads the cache, and a first pass its windows in it, through the file it locks, opens it for writing where it may,
and takes `EACCES` for another's lock, for what SMB and NFS ask.

**Re-verify:**

```sh
docker run --rm docker.io/library/debian:stable-slim perl -e 'use Fcntl ":flock"; open A,"+>","/tmp/c"; open B,"<","/tmp/c"; for (1,2) { print flock(A,LOCK_EX|LOCK_NB)?"held ":"refused " if $_==1; print flock(B,LOCK_EX|LOCK_NB)?"held\n":"refused: $!\n"; close A }'
python3 scripts/release.py run -- cargo nextest run -p pgdt-dump cache::writer && python3 scripts/release.py run -- cargo nextest run -p pgdt --test cache_writer
grep -n "LOCK_EX | libc::LOCK_NB" "$(rustc --print sysroot)/lib/rustlib/src/rust/library/std/src/sys/fs/unix.rs"
```

The first must print `held refused: Resource temporarily unavailable`, then
`held`; the tests hold the second open, the kill and the file since replaced.

---

## RT38 — the kernel kills the highest `oom_score_adj` first, near enough, and a container stating none takes its runtime's

**Claim.** Where a machine runs out of memory the kernel kills the process with
the most points: its resident pages, page tables and swap, plus
`oom_score_adj` thousandths of the memory the kill is over, the machine's or
the cgroup's. So one at 500 outranks any at 0 but one holding half of it more.
The adjustment is inherited across `fork` and `exec`; `docker run
--oom-score-adj` states a container's, and one stating none takes its
runtime's: Docker's is 0, level with a login session, podman's its parent's, and
nerdctl's `containerd`'s, whose unit is at -999 and a container under it at
-998, killed after everything a login session holds.

**Proof.** Linux v7.1, `mm/oom_kill.c`, `oom_badness`: `points =
get_mm_rss_sum(p->mm) + …`, then `adj *= totalpages / 1000; points += adj`,
-1000 alone being exempt. `proc_pid_oom_score_adj(5)`: a child inherits it.
Unasked, Docker's `daemon/oci_linux.go`, `WithOOMScore`, still states the host
configuration's, 0, and podman's `pkg/specgen/generate/oci_linux.go` and
nerdctl's `setOOMScoreAdj` state none.
Observed here: `containerd`'s `OOMScoreAdjust` is -999, a container's
`/proc/self/oom_score_adj` -998, and 500 under the flag; in one cgroup at its
limit, a 40 MiB process at 500 is killed and a 100 MiB one at 0 is not, and with
both at 0 the larger is.

**Scope limit.** A limit's own kill picks inside its cgroup, where every process
of a container carries one score, so there the largest goes. A session's
processes are at 0 here, `systemd`'s user services at 100 and 200, and Chromium
states 300 and up for its renderers (`content_constants.cc`), and one above ours
would be killed first. Another service's containers keep their runtime's score,
and an image build, which no `docker run` starts, is given none.

**Verified against:** Linux 7.3.10-arch1-1 (observed), v7.1 (source read); nerdctl
2.4.4 / containerd v2.4.3; `debian:stable-slim`; Docker v28.5.2 and podman
v5.7.0 (source read).

**Relied on by:** [`decisions.md`](decisions.md), "D329" — every container a
script starts (`scripts/container_runtime.py`, `run_argv`) is killed before the
session.

**Re-verify:**

```sh
systemctl show containerd -p OOMScoreAdjust
docker run --rm docker.io/library/debian:stable-slim cat /proc/self/oom_score_adj
docker run --rm --oom-score-adj 500 docker.io/library/debian:stable-slim cat /proc/self/oom_score_adj
docker run --rm -m 128m --memory-swap 128m --oom-score-adj 0 docker.io/library/debian:stable-slim bash -c '
  hold() { echo $1 > /proc/$BASHPID/oom_score_adj; (head -c $2 /dev/zero; sleep 4) | tail -c $2 > /dev/null; echo "adj $1, $2: exit $?"; }
  hold 500 40M & sleep 1; hold 0 100M & wait'
```

`-999`, `-998`, `500`, then `adj 500, 40M: exit 137` and `adj 0, 100M: exit 0`.

## RT39 — DataFusion's memory pool counts no data source, and DataFusion looks for no memory limit

**Claim.** A session's `MemoryPool` counts only what an operator or a sink
reserves from it: no data source DataFusion ships reserves what its scan reads,
decodes or holds, and nothing reserves it on a source's behalf. And DataFusion
asks neither the machine nor a cgroup how much memory it may use: a session
nobody states a limit for has an unbounded pool.

**Proof.** DataFusion 55.1.0: `datafusion/execution/src/memory_pool/mod.rs`,
`MemoryPool`'s "Memory Management Design", which limits operators whose memory
grows with their input and "does NOT track and limit memory used internally by
other operators such as `DataSourceExec`"; of the `datafusion-datasource*` and
`datafusion-catalog*` crates only `datasource-parquet/src/sink.rs`, a writer,
makes a `MemoryConsumer`; `datafusion/execution/src/runtime_env.rs`,
`RuntimeEnvBuilder::build`, an `UnboundedMemoryPool` where none is given; and no
crate's source names a cgroup, `/proc/meminfo` or a call for the machine's
memory. Source alone; no run observes it.

**Scope limit.** The sources DataFusion ships. An operator above a scan that
holds its batches reserves for them, `BufferExec` and a sort among them, and a
third party's source may reserve for itself. The memory limit alone:
`target_partitions` defaults to `available_parallelism`, which reads the
cgroup's CPU quota (`RT7`).

**Verified against:** DataFusion 55.1.0.

**Relied on by:** [`decisions.md`](decisions.md), "D337" — the provider's scans
draw from a budget of its own, discovered as `pgdt` discovers it, and the pool's
limit is billed against that budget as a grant to something else.

**Re-verify:**

```sh
src() { cargo metadata --format-version 1 | jq -r --arg n "$1" '.packages[] | select(.source and (.name | test($n))) | .manifest_path' | xargs dirname; }
grep -n -A1 'does NOT track' "$(src '^datafusion-execution$')/src/memory_pool/mod.rs"
grep -n 'memory_pool.unwrap_or_else' "$(src '^datafusion-execution$')/src/runtime_env.rs"
rg -l 'MemoryConsumer::new' $(src '^datafusion-(datasource|catalog)')
rg -n -i 'cgroup|meminfo|sysinfo|(total|available)_memory' $(src '^datafusion(-|$)' | sed 's|$|/src|')
```

It holds while the pool's doc still names `DataSourceExec` as untracked, the
default is an `UnboundedMemoryPool`, the third command lists the Parquet sink
alone, and the last finds nothing.
