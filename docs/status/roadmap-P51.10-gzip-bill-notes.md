# P51.10 — Gzip's first pass billed what it holds: notes

A gzip first pass, a dump's or an entry's, is billed once, with a parcel and a read for each worker beside it and its
tasks as a number of their own, and a file of one reach is shared as a longer one is. The rules are "D344", "D346" and
"D295" ([`decisions.md`](../design/decisions.md)); the code is `WorkerMemory` and its `TasksAhead`
(`crates/pgdt-io/src/parallelism/worker_memory.rs`), the pass's `Sizing`, and `EntryCharge`
(`crates/pgdt-io/src/source/holdings/dump/charge.rs`). `KD157` is closed.

## What it does not say elsewhere

- **A gathering pass is billed the larger of filing ahead and decoding in step.** A preamble, a blob and a block whose
  statistics are declined are read in step, where every worker but the pass's may run a task, a reader kept from the
  tasks only where parcels are filed. The two bills differ at two workers alone. Without the larger, two jobs and a
  1 GiB container lose their one task over all such text, which
  `a_gzip_file_s_tasks_and_readers_divide_the_count` caught.
- **The tasks are billed beside the readers, not as the dearer of a task and a parcel a thread.** That is cheaper and
  states less than is held: a thread that turns to scanning leaves what it decoded held for the frontier.
- **A parked reader gives back a read alone where a `.gz` archive's rows are only passed**, and its pass is kept, so the
  park of 51.9.2's notes that ended a zstd entry's pass beside a `.gz` one's is gone.

## What moved besides

- **A gathering parse seats fewer under some allowances**: 8 workers for 9 at 2 GiB, 22 for 24 at 4.375. At the metadata
  level it seats more, three for two at 1 GiB.
- **`gzip-resident` and `gzip-first-pass` run in a container of 7 GiB**, `GZPASS_BUDGET` being 5 GiB: 24 gathering
  workers are billed past what 4 left. Their tables are of the old allowance until 51.13's sitting. The mirror's bills are
  a shipped build's, read off its runs.
- **A caller of the library reading a `.gz` directory while mapping holds parcels of 28 MiB**, as over a custom archive.

## The stretches

By arithmetic over the bills (`runs/51.10-gzip-bill/stretch.txt`), the allowances at which three parcels ahead seat
fewer than three readers and one ahead would seat more, at `pg_dump`'s own level:

| Source | Allowances |
|---|---|
| A gzip dump, or a `.gz` entry | **1,020 to 1,059 MiB**, and 1,162 to 1,231 |
| A gzip file of one reach, a custom archive's zlib entry | 796 to 937 MiB |
| A zstd dump; one of a 128 MiB window | 818 to 959 MiB; 2,078 to 2,219 |
| An lz4 dump | 836 to 978 MiB |

**1 GiB is in gzip's first**, by 4 MiB, which the spec has raise the depth again
([STATUS](STATUS.md), "Decisions worth another look"). No other size containers are commonly given is in any.

## Evidence

- `runs/51.10-gzip-bill/README.txt`, by hand and no figure, its predictions written first, against 51.9.2's build. **A
  dump of one wide block, and a directory of short files beside that block, are level at every count read**; the metadata
  level is a seventh faster at 1 GiB, and a gathering parse 7.5% slower at 2 GiB for its worker fewer. Every cache
  compared is the one the build before writes, and no peak passes its bill.
- **A file of one reach is over twice as fast at 4 jobs.** The file read packs 85 times, as no dump does; a common one
  holds a parcel or two and has little to share.
- **A directory of 3,000 short `.gz` files is slower, which was not predicted**: 3% at 4 jobs and 7% at 24, some 13 and
  27 microseconds of processor time an entry, and 47 MiB more of peak at 24, inside its bill. One job is level, and so is
  a custom archive of the same tables, whose passes went ahead before. Unattributed; filed in
  [P52's inbox](../design/roadmap-P52-entries-abreast-inbox.md).
- `runs/51.10-gzip-bill/mutations.py` takes each part out in turn, and a test fails for every one.

## What the next slices inherit

- **51.10.1 adds its piece to `WorkerMemory`**, whose `past_parks` is the one place the pass's terms are summed; the
  harness's mirror is `gzip_charge.py`'s `one_pass_charge`.
- **51.10.2's ceiling is cut to what `affords` answers**, which at 1 GiB is two workers over a gzip dump, one of them a
  reader.
- **51.10.3's `would_hold_bytes` for gzip is `at` the count asked**, its tasks in it, which no multiple of a worker's
  term is.
- `/mnt/ssd/fedora/scratch/pgdump_query/51.10-gzip-bill/one.sql.gz`, made by `one_reach.py`, is the file of one reach.
