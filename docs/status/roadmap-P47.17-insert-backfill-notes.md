# P47.17 — the `INSERT` back-fill cell attributed: notes

What the back-fill cell's remedy, `47.18` and `47.3` sat again inherit
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"Slices"). The cell, its four readings and the account so far are
[`history/2026-12-06.md`](history/2026-12-06.md), "`47.3`: the gate stops the
fix" and "Decisions reviewed: the gate stopping the fix".

## What landed

**`--count-pair` and `--count-span` count `backfill-reread`'s `--jobs 1` leg
over `insert_run`** as a row of their own (`measurement/count_pair.py`,
`BACKFILL_ROW`), the figure's script as it is: the builder, a default parse
writing the cache, uncounted ahead of each rep, then the strict parse under the
counter. That parse states the figure's allowance, past the register's 2g
limit, so the row runs in the figure's container (`count_pair_memory`) and
every other row in the register's, as before. `--callgrind-recipe` places a
rise the row resolves, each run stating the allowance its counted run carved
(`count_pair_allowance`): the shape's own here, the container's elsewhere.
`test_count_pair.py` and `recipes/test_callgrind.py` hold both to `_script`.

**`--profile-recipe` reads the count pair's legs as a pair**
(`recipes/profile.py`, `PAIR_PROFILE_ROWS`): the back-fill row, and the
metadata level over `insert_held`, each on the two binaries the last pair or
span left, `perf stat` alternated and a flat recording a leg read by `perf
diff`. `profile_argv` and `profile_builder_argv` carry `backfill-reread`'s
shapes, held to `_script` by `test_profile.py`.

## The readings

`--count-span db7f54c0..4814038a` (`runs/count-span-p47.17-20261206-1706/log`,
its table the tail): 14 of 14 rows resolved, an account over 22 commits, never
a price (D155). Each leg read after it is in that directory: `profile/` the
recipe's pair block (`run.sh`), `probe/` the three hand probes beside it
(`run.sh`, `events.sh`, `misses.sh`), each stating what it reads and what
would falsify it.

- **The back-fill row rose 0.011%**, a fraction of the 4–5% "more work" needed:
  by "How it was read" below, **the same work slower**.
- **The data-level `insert_run` row fell 0.158%**: the scanner every pass
  shares does no more work, as the non-strict walls said.
- **`insert_held`'s metadata row rose 77.1%**: below; nothing in the plan
  expected it.
- The other rows move under 1% either way, and are not read here.

### The back-fill cell

The same instructions on the kept thread, missing L1 data about 4.5 times as
often.

- **It reproduces, on-CPU**: the tree's strict re-read takes 22.4–22.8 s
  against 20.8–21.1 s, task-clock within 0.3% of the wall on both, system time
  0.35–0.40 s on both, instructions equal; cycles 94.4–95.2 G against
  89.2–90.4 G, 2.39–2.41 instructions a cycle against 2.51–2.54 (`profile/`).
- **Not where the thread runs.** One thread does the whole re-read in each
  build, the parent's main thread and the tree's kept thread (a held
  `spawn_blocking` thread, `pgdt-io`'s `kept.rs`), on the same two cores of one
  L3 (CPUs 0, 2, 12, 14) and moving between CPUs no more often, 62 changes between
  consecutive samples against 226 (`probe/cpu-*.moves`). **Held to one CPU,
  the excess stays**: 93.96–94.99 G cycles against 89.64–91.60 G
  (`probe/pinned-*`). D281's crossing is not it, nor a migration.
- **Not code layout**: front-end stalls 17.1–17.6 G against 16.0–17.2 G,
  L1 instruction misses 461–462 M against 455–466 M, branch misses equal
  (`probe/events-*`).
- **Data misses**: the tree misses L1 708–833 M times against 127–147 M, and
  the data TLB 0.8–1.4 M against 0.2 M. At Zen 2's twelve-cycle L2 the
  560–690 M extra misses would cost 6.7–8.3 G cycles unoverlapped, against the
  3.5–5.2 G excess: the same order, out-of-order execution hiding part. They
  fall on **every hot function of the scan**, two to nine times the parent's
  each (`probe/misses-*.txt`), `push_copy` the largest, its source unchanged
  across the span: no one structure misses, the thread's data does.
- **Unattributed: what the kept thread's data shares that the main thread's
  does not.** Candidates the code names: its stack, a page-aligned mapping
  where the main thread's starts at a random offset in its page, so hot frames
  and page-aligned heap data share L1 sets; and its allocator heap, a fresh
  thread's. Neither has been read apart. The non-strict serial `insert_run`
  scan runs on a kept thread too and was not slower in the gate, so what
  names it is an L1-miss recording of that scan on both legs beside this one,
  then a build moving one candidate.
- **`47.18` does not touch it**: the factor is per instruction on the thread,
  not per job.

### `insert_held`

Every line of a held unit past its chunk term, two hand-offs between threads.

- **Its metadata parse takes 305.1–306.2 s on the tree against 15.2–15.6 s**,
  221–222 s of it system time, and each of its two threads makes 43.43–43.44 M
  voluntary switches against about 3,000 (`profile/`, `switches-*.last`, each
  `/proc` polled once a second).
- **The account is the code's.** A unit past its chunk term joins a line at a
  time (D173, `ChunkCarry::unit_join`), the read's rest kept as the next read
  (`NextRead::Kept`), so each such line is a read. The tree's serial loop sends
  every read as a job to its kept thread and its scan as another, the draw
  awaited on the runtime between (`ChunkedScanner::read_on`, `forward.rs`);
  `db7f54c0` took a kept read inline on the runtime (`read_drawn`). Two
  switches a thread a line is 21.7 M lines, within the file's 25.1 M lines of
  its 383 held units. The tree's profile spends 69% of its samples at the
  syscall boundary perf cannot name, beside `Kept::send` and the channel's
  `SyncWaker::notify` (`profile-pair-parse-insert_held.txt`).
- **`read_on` is every reader's**, so a held unit costs this wherever a reader
  loops; only the serial metadata parse was read.
- **`47.18` as written halves it at most**: the draw stays awaited between a
  read and its scan, one hand-off a line.
- **No gate figure times a held unit** (`inputs.py`, `INSERT_RUN_INPUTS`), so
  `47.3` sat again would not stop on it. D173's rejection of "a cheaper round
  per line" priced a round on the runtime.
- **Not placed by callgrind**, and none owed: the rise is judged, reworked by
  `47.22`, whose own pair counts the remedy and `47.20`'s figure its wall
  ([`history/2026-12-06.md`](history/2026-12-06.md), "Decisions reviewed:
  `47.17`'s two calls").

## How it was read

Fixed before any count:

- **More work**: the back-fill row resolves a rise of the order the wall's
  excess bears out — 4–5% of the strict `INSERT` scan's work, the dated
  entry's estimate — and the non-strict `insert_run` rows do not rise alike.
  Then `--callgrind-recipe`'s back-fill block places it on the span's two legs.
- **The same work slower**: the row unresolved, or resolved at a fraction of
  that. Then both builds' re-read is profiled.
- **Read every row**, not the back-fill one alone: a rise on the data-level
  `insert_run` row as large would put the cost in the scanner every pass
  shares, not in `reread_run`.

## Negative results

- **`perf stat` counts no switch here**: under `perf_event_paranoid = 2` every
  event excludes the kernel, so `context-switches` and `cpu-migrations` read
  zero; the pair states neither (`PAIR_STAT_EVENTS`), and the switches above
  are `/proc`'s.
- **A flat `perf diff` of two fat-LTO builds compares symbols, not code**:
  inlining differs between them (`split_row` stands alone only in the tree),
  so only a symbol present in both is read across.
- **The migration account is refuted** (above), as is a code-layout one.
